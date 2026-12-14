use std::collections::HashSet;
use std::fs;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Local};
use pdf::file::FileOptions;

use crate::util::truncate;

/// Maximum time spent reading the page tree of a single PDF before the file
/// is reported as timed out and the scan moves on.
pub const PER_FILE_TIMEOUT: Duration = Duration::from_secs(30);

/// Upper bound for parallel workers. Keeps CPU/disk usage reasonable on
/// machines with many cores instead of starting one thread per core.
const MAX_WORKERS: usize = 4;

#[derive(Clone, Debug)]
pub struct FileReport {
    pub path: PathBuf,
    pub relative_path: String,
    pub page_count: Option<u32>,
    pub size_bytes: u64,
    pub modified: Option<SystemTime>,
    pub error: Option<String>,
}

impl FileReport {
    pub fn success(&self) -> bool {
        self.error.is_none() && self.page_count.is_some()
    }

    /// Folder containing this file, relative to the scanned root and using
    /// backslashes. `None` means the file sits directly in the scanned folder.
    pub fn relative_folder(&self) -> Option<String> {
        let normalized = self.relative_path.replace('\\', "/");
        let parent = Path::new(&normalized).parent()?;
        let mut parts = Vec::new();

        for component in parent.components() {
            match component {
                std::path::Component::Normal(value) => {
                    parts.push(value.to_string_lossy().into_owned());
                }
                std::path::Component::CurDir => {}
                _ => return None,
            }
        }

        if parts.is_empty() {
            None
        } else {
            Some(parts.join("\\"))
        }
    }

    /// How deeply the file's folder is nested below the scanned root.
    /// Files directly in the root folder have depth 0.
    pub fn folder_depth(&self) -> usize {
        self.relative_folder()
            .map(|folder| folder.split('\\').filter(|part| !part.is_empty()).count())
            .unwrap_or(0)
    }

    pub fn file_name(&self) -> String {
        Path::new(&self.relative_path.replace('\\', "/"))
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.relative_path.clone())
    }
}

#[derive(Clone, Debug)]
pub struct ScanReport {
    pub folder: PathBuf,
    pub folder_name: String,
    pub scanned_at: DateTime<Local>,
    pub recursive: bool,
    pub files: Vec<FileReport>,
    pub warnings: Vec<String>,
    pub cancelled: bool,
}

impl ScanReport {
    pub fn pdf_count(&self) -> usize {
        self.files.len()
    }

    pub fn success_count(&self) -> usize {
        self.files.iter().filter(|file| file.success()).count()
    }

    pub fn error_count(&self) -> usize {
        self.files.iter().filter(|file| !file.success()).count()
    }

    /// Number of distinct folders that contain at least one PDF.
    pub fn folder_count(&self) -> usize {
        self.files
            .iter()
            .map(FileReport::relative_folder)
            .collect::<HashSet<_>>()
            .len()
    }

    pub fn total_pages(&self) -> u64 {
        self.files
            .iter()
            .map(|file| file.page_count.unwrap_or(0) as u64)
            .sum()
    }

    pub fn total_size(&self) -> u64 {
        self.files.iter().map(|file| file.size_bytes).sum()
    }

    pub fn average_pages(&self) -> f64 {
        let counted = self.success_count();
        if counted == 0 {
            0.0
        } else {
            self.total_pages() as f64 / counted as f64
        }
    }
}

#[derive(Clone, Debug)]
pub enum ScanUpdate {
    Discovered {
        total: usize,
    },
    FileScanned {
        done: usize,
        total: usize,
        file: FileReport,
    },
}

/// Scans `folder` for PDF files and counts their pages.
///
/// Progress is reported synchronously through `progress`, which makes this function
/// usable from a background thread without any GUI dependency.
pub fn scan_folder<F>(
    folder: &Path,
    recursive: bool,
    cancel: &AtomicBool,
    mut progress: F,
) -> ScanReport
where
    F: FnMut(ScanUpdate),
{
    let folder = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
    let folder_name = folder_display_name(&folder);
    let scanned_at = Local::now();
    let mut warnings = Vec::new();

    let paths = collect_pdf_files(&folder, recursive, cancel, &mut warnings);
    let total = paths.len();
    progress(ScanUpdate::Discovered { total });

    let files = count_files(&folder, &paths, cancel, &mut progress);
    let cancelled = cancel.load(Ordering::Relaxed);

    ScanReport {
        folder,
        folder_name,
        scanned_at,
        recursive,
        files,
        warnings,
        cancelled,
    }
}

/// Counts the pages of `paths` and reports progress in completion order.
/// Returns the reports in the original (sorted) path order.
fn count_files<F>(
    folder: &Path,
    paths: &[PathBuf],
    cancel: &AtomicBool,
    progress: &mut F,
) -> Vec<FileReport>
where
    F: FnMut(ScanUpdate),
{
    let total = paths.len();
    let workers = thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1)
        .min(MAX_WORKERS)
        .min(total);

    if workers <= 1 {
        let mut files = Vec::with_capacity(total);
        for (index, path) in paths.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let Some(file) = scan_one_file(folder, path, PER_FILE_TIMEOUT, cancel) else {
                break;
            };
            files.push(file.clone());
            progress(ScanUpdate::FileScanned {
                done: index + 1,
                total,
                file,
            });
        }
        return files;
    }

    let mut slots: Vec<Option<FileReport>> = (0..total).map(|_| None).collect();
    let next = AtomicUsize::new(0);
    let (sender, receiver) = mpsc::channel::<(usize, FileReport)>();

    thread::scope(|scope| {
        for _ in 0..workers {
            let sender = sender.clone();
            let next = &next;
            scope.spawn(move || loop {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= total {
                    break;
                }
                if let Some(file) = scan_one_file(folder, &paths[index], PER_FILE_TIMEOUT, cancel) {
                    if sender.send((index, file)).is_err() {
                        break;
                    }
                }
            });
        }
        // Drop the main thread's own sender so the loop below ends as soon as
        // every worker has finished.
        drop(sender);

        let mut done = 0;
        for (index, file) in receiver {
            slots[index] = Some(file.clone());
            done += 1;
            progress(ScanUpdate::FileScanned { done, total, file });
        }
    });

    slots.into_iter().flatten().collect()
}

enum WaitOutcome<T> {
    Done(T),
    Panicked,
    TimedOut,
    Cancelled,
    Unavailable,
}

/// Runs `task` on a short-lived helper thread and waits at most `timeout`
/// for its result, waking up regularly so cancellation stays responsive even
/// when the helper is stuck on a pathological PDF.
///
/// The helper is deliberately detached: a reader that never returns cannot
/// block the rest of the scan or the window from closing.
fn run_with_timeout<T, F>(timeout: Duration, cancel: &AtomicBool, task: F) -> WaitOutcome<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let (sender, receiver) = mpsc::sync_channel(1);
    let spawned = thread::Builder::new()
        .name("pdf-tool-pdf".to_string())
        .spawn(move || {
            let result = panic::catch_unwind(AssertUnwindSafe(task)).ok();
            let _ = sender.send(result);
        });

    if spawned.is_err() {
        return WaitOutcome::Unavailable;
    }

    let deadline = Instant::now() + timeout;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return WaitOutcome::Cancelled;
        }

        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return WaitOutcome::TimedOut;
        }

        match receiver.recv_timeout(remaining.min(Duration::from_millis(100))) {
            Ok(Some(value)) => return WaitOutcome::Done(value),
            Ok(None) => return WaitOutcome::Panicked,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return WaitOutcome::Panicked,
        }
    }
}

pub fn folder_display_name(folder: &Path) -> String {
    folder
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| folder.display().to_string())
}

fn collect_pdf_files(
    root: &Path,
    recursive: bool,
    cancel: &AtomicBool,
    warnings: &mut Vec<String>,
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut visited_dirs = HashSet::new();

    if let Ok(canonical) = fs::canonicalize(root) {
        visited_dirs.insert(canonical);
    }

    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }

        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(err) => {
                warnings.push(format!(
                    "Không đọc được thư mục “{}”: {}",
                    directory.display(),
                    err
                ));
                continue;
            }
        };

        for entry in entries {
            if cancel.load(Ordering::Relaxed) {
                break;
            }

            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    warnings.push(format!(
                        "Không đọc được một mục trong thư mục “{}”: {}",
                        directory.display(),
                        err
                    ));
                    continue;
                }
            };

            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(err) => {
                    warnings.push(format!(
                        "Không xác định được loại của “{}”: {}",
                        entry.path().display(),
                        err
                    ));
                    continue;
                }
            };

            // Do not follow symlinks. This prevents cycles and duplicate files.
            if file_type.is_symlink() {
                continue;
            }

            let path = entry.path();
            if file_type.is_dir() {
                if !recursive {
                    continue;
                }

                if let Ok(canonical) = fs::canonicalize(&path) {
                    if !visited_dirs.insert(canonical) {
                        warnings.push(format!("Bỏ qua thư mục bị lặp: “{}”", path.display()));
                        continue;
                    }
                }

                pending.push(path);
            } else if file_type.is_file() && has_pdf_extension(&path) {
                paths.push(path);
            }
        }
    }

    paths.sort_by(|a, b| {
        let key = |path: &Path| {
            let relative = path.strip_prefix(root).unwrap_or(path);
            let folder = relative
                .parent()
                .map(|parent| parent.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let name = relative
                .file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            (folder, name, path.to_string_lossy().to_lowercase())
        };

        key(a).cmp(&key(b))
    });
    paths
}

fn has_pdf_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.eq_ignore_ascii_case("pdf"))
        .unwrap_or(false)
}

/// Scans one PDF. Returns `None` only when the scan was cancelled while
/// waiting for the page count.
fn scan_one_file(
    root: &Path,
    path: &Path,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Option<FileReport> {
    let metadata = fs::metadata(path);
    let size_bytes = metadata.as_ref().map(fs::Metadata::len).unwrap_or(0);
    let modified = metadata
        .as_ref()
        .ok()
        .and_then(|metadata| metadata.modified().ok());

    let count_path = path.to_path_buf();
    let outcome = run_with_timeout(timeout, cancel, move || count_pdf_pages(&count_path));

    let (page_count, error) = match outcome {
        WaitOutcome::Done(Ok(pages)) => (Some(pages), None),
        WaitOutcome::Done(Err(err)) => (None, Some(truncate(&err, 400))),
        WaitOutcome::Panicked => (
            None,
            Some("Bộ đọc PDF gặp lỗi không mong muốn khi xử lý tệp này.".to_string()),
        ),
        WaitOutcome::TimedOut => (
            None,
            Some(format!(
                "Quá thời gian đọc PDF ({} giây). Tệp có thể quá lớn hoặc bị hỏng.",
                timeout.as_secs()
            )),
        ),
        WaitOutcome::Cancelled => return None,
        WaitOutcome::Unavailable => (
            None,
            Some("Không tạo được luồng đọc PDF cho tệp này.".to_string()),
        ),
    };

    let relative_path = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .to_string();

    Some(FileReport {
        path: path.to_path_buf(),
        relative_path,
        page_count,
        size_bytes,
        modified,
        error,
    })
}

fn count_pdf_pages(path: &Path) -> Result<u32, String> {
    let document = FileOptions::uncached()
        .open(path)
        .map_err(|err| format!("Không đọc được PDF: {err}"))?;

    let pages = document.num_pages();
    if pages == 0 {
        Err("Không tìm thấy trang nào trong tệp PDF.".to_string())
    } else {
        Ok(pages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;
    use std::sync::atomic::AtomicBool;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TestFolder(PathBuf);

    impl TestFolder {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "pdf-tool-test-{label}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            TestFolder(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestFolder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_pdf(path: &Path, pages: u32) {
        let pages = pages.max(1);
        let kids = (0..pages)
            .map(|index| format!("{} 0 R", index + 3))
            .collect::<Vec<_>>()
            .join(" ");
        let objects = std::iter::once("<< /Type /Catalog /Pages 2 0 R >>".to_string())
            .chain(std::iter::once(format!(
                "<< /Type /Pages /Kids [{kids}] /Count {pages} >>"
            )))
            .chain(
                (0..pages)
                    .map(|_| "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] >>".to_string()),
            )
            .collect::<Vec<_>>();

        let mut output = String::with_capacity(1024 * (pages as usize + 2));
        output.push_str("%PDF-1.4\n");

        let mut offsets = Vec::with_capacity(objects.len());
        for (index, object) in objects.iter().enumerate() {
            offsets.push(output.len());
            writeln!(output, "{} 0 obj", index + 1).unwrap();
            writeln!(output, "{object}").unwrap();
            output.push_str("endobj\n");
        }

        let xref_offset = output.len();
        writeln!(output, "xref\n0 {}", objects.len() + 1).unwrap();
        output.push_str("0000000000 65535 f \n");
        for offset in offsets {
            writeln!(output, "{offset:010} 00000 n ").unwrap();
        }
        writeln!(
            output,
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF",
            objects.len() + 1,
            xref_offset
        )
        .unwrap();

        fs::write(path, output).unwrap();
    }

    fn run_scan(folder: &Path, recursive: bool) -> (ScanReport, Vec<ScanUpdate>) {
        let cancel = AtomicBool::new(false);
        let mut updates = Vec::new();
        let report = scan_folder(folder, recursive, &cancel, |update| updates.push(update));
        (report, updates)
    }

    #[test]
    fn finds_nested_pdfs_and_counts_all_pages() {
        let folder = TestFolder::new("nested");
        let nested = folder.path().join("Tài liệu con");
        fs::create_dir_all(&nested).unwrap();

        write_pdf(&folder.path().join("mot.pdf"), 1);
        write_pdf(&nested.join("ba.PDF"), 3);
        fs::write(folder.path().join("ghi-chu.txt"), "không phải PDF").unwrap();

        let (report, updates) = run_scan(folder.path(), true);

        assert_eq!(report.pdf_count(), 2);
        assert_eq!(report.error_count(), 0);
        assert_eq!(report.total_pages(), 4);
        assert_eq!(report.folder_count(), 2);
        assert!(!report.cancelled);
        assert!(report.warnings.is_empty());

        assert!(matches!(
            updates.first(),
            Some(ScanUpdate::Discovered { total: 2 })
        ));
        assert_eq!(
            updates
                .iter()
                .filter(|update| matches!(update, ScanUpdate::FileScanned { .. }))
                .count(),
            2
        );

        let relative: Vec<_> = report
            .files
            .iter()
            .map(|file| file.relative_path.as_str())
            .collect();
        assert!(relative.iter().any(|path| path.ends_with("mot.pdf")));
        assert!(relative.iter().any(|path| path.ends_with("ba.PDF")));
    }

    #[test]
    fn reports_folder_hierarchy_and_orders_root_files_first() {
        let folder = TestFolder::new("hierarchy");
        let level1 = folder.path().join("A");
        let level2 = level1.join("B");
        fs::create_dir_all(&level2).unwrap();

        write_pdf(&folder.path().join("root.pdf"), 1);
        write_pdf(&level1.join("one.pdf"), 2);
        write_pdf(&level2.join("two.pdf"), 3);

        let (report, _) = run_scan(folder.path(), true);

        assert_eq!(report.pdf_count(), 3);
        assert_eq!(report.folder_count(), 3);
        assert_eq!(report.total_pages(), 6);

        let root = report
            .files
            .iter()
            .find(|file| file.relative_path == "root.pdf")
            .unwrap();
        assert_eq!(root.relative_folder(), None);
        assert_eq!(root.folder_depth(), 0);
        assert_eq!(root.file_name(), "root.pdf");

        let nested = report
            .files
            .iter()
            .find(|file| file.file_name() == "one.pdf")
            .unwrap();
        assert_eq!(nested.relative_folder().as_deref(), Some("A"));
        assert_eq!(nested.folder_depth(), 1);

        let deep = report
            .files
            .iter()
            .find(|file| file.file_name() == "two.pdf")
            .unwrap();
        assert_eq!(deep.relative_folder().as_deref(), Some("A\\B"));
        assert_eq!(deep.folder_depth(), 2);

        let order: Vec<&str> = report
            .files
            .iter()
            .map(|file| file.relative_path.as_str())
            .collect();
        assert_eq!(order, ["root.pdf", "A\\one.pdf", "A\\B\\two.pdf"]);
    }

    #[test]
    fn non_recursive_scan_ignores_subfolders() {
        let folder = TestFolder::new("flat");
        let nested = folder.path().join("con");
        fs::create_dir_all(&nested).unwrap();

        write_pdf(&folder.path().join("goc.pdf"), 2);
        write_pdf(&nested.join("con.pdf"), 5);

        let (report, _) = run_scan(folder.path(), false);

        assert_eq!(report.pdf_count(), 1);
        assert_eq!(report.total_pages(), 2);
    }

    #[test]
    fn broken_pdf_is_reported_without_stopping_the_scan() {
        let folder = TestFolder::new("broken");
        write_pdf(&folder.path().join("tot.pdf"), 4);
        fs::write(folder.path().join("hong.pdf"), b"day khong phai pdf").unwrap();

        let (report, _) = run_scan(folder.path(), false);

        assert_eq!(report.pdf_count(), 2);
        assert_eq!(report.success_count(), 1);
        assert_eq!(report.error_count(), 1);
        assert_eq!(report.total_pages(), 4);
        assert!(report
            .files
            .iter()
            .any(|file| file.error.as_deref().is_some_and(|error| !error.is_empty())));
    }

    #[test]
    fn cancelled_scan_returns_partial_report() {
        let folder = TestFolder::new("cancel");
        write_pdf(&folder.path().join("a.pdf"), 1);
        write_pdf(&folder.path().join("b.pdf"), 1);

        let cancel = AtomicBool::new(true);
        let report = scan_folder(folder.path(), true, &cancel, |_| {});

        assert!(report.cancelled);
        assert!(report.files.is_empty());
    }

    #[test]
    fn parallel_scan_keeps_sorted_order_and_reports_every_file() {
        let folder = TestFolder::new("parallel");
        let nested = folder.path().join("nhom");
        fs::create_dir_all(&nested).unwrap();
        for index in 0..12 {
            write_pdf(&folder.path().join(format!("goc-{index:02}.pdf")), 1);
            write_pdf(&nested.join(format!("con-{index:02}.pdf")), 2);
        }

        let (report, updates) = run_scan(folder.path(), true);

        assert!(!report.cancelled);
        assert_eq!(report.pdf_count(), 24);
        assert_eq!(report.success_count(), 24);
        assert_eq!(
            report.total_size(),
            report.files.iter().map(|file| file.size_bytes).sum::<u64>()
        );
        assert_eq!(report.total_pages(), 12 + 12 * 2);
        assert_eq!(
            report
                .files
                .iter()
                .map(|file| file.relative_path.as_str())
                .collect::<Vec<_>>(),
            (0..12)
                .map(|index| format!("goc-{index:02}.pdf"))
                .chain((0..12).map(|index| format!("nhom\\con-{index:02}.pdf")))
                .collect::<Vec<_>>()
        );

        assert!(matches!(
            updates.first(),
            Some(ScanUpdate::Discovered { total: 24 })
        ));
        let mut done: Vec<usize> = updates
            .iter()
            .filter_map(|update| match update {
                ScanUpdate::FileScanned { done, .. } => Some(*done),
                _ => None,
            })
            .collect();
        done.sort_unstable();
        assert_eq!(done, (1..=24).collect::<Vec<_>>());
    }

    #[test]
    fn timeout_helper_returns_results_and_panics() {
        let cancel = AtomicBool::new(false);

        let outcome = run_with_timeout(Duration::from_secs(5), &cancel, || 42u32);
        assert!(matches!(outcome, WaitOutcome::Done(42)));

        let outcome = run_with_timeout(Duration::from_secs(5), &cancel, || -> u32 {
            panic!("boom");
        });
        assert!(matches!(outcome, WaitOutcome::Panicked));
    }

    #[test]
    fn timeout_helper_reports_slow_tasks_without_waiting_for_them() {
        let cancel = AtomicBool::new(false);
        let start = Instant::now();
        let outcome = run_with_timeout(Duration::from_millis(60), &cancel, || {
            thread::sleep(Duration::from_millis(800));
            7u32
        });

        assert!(matches!(outcome, WaitOutcome::TimedOut));
        assert!(start.elapsed() < Duration::from_millis(600));
    }

    #[test]
    fn timeout_helper_cancels_promptly() {
        let cancel = AtomicBool::new(true);
        let start = Instant::now();
        let outcome = run_with_timeout(Duration::from_secs(30), &cancel, || {
            thread::sleep(Duration::from_millis(500));
            1u32
        });

        assert!(matches!(outcome, WaitOutcome::Cancelled));
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}
