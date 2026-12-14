//! Scan history: one compact JSON line per finished scan, stored under
//! `%APPDATA%\PDF Tool\history.jsonl`.
//!
//! The GUI appends an entry after every scan and offers a "compare with the
//! previous scan" view. The CLI does not touch history.

use std::fs::{self, OpenOptions};
use std::io::Write as IoWrite;
use std::path::PathBuf;

use crate::scan::ScanReport;
use crate::util::truncate;

/// Where the history lives. Kept next to `settings.json`.
pub fn history_path() -> PathBuf {
    crate::settings::settings_path()
        .parent()
        .map(|dir| dir.join("history.jsonl"))
        .unwrap_or_else(|| std::env::temp_dir().join("pdf-tool-history.jsonl"))
}

/// Maximum number of entries kept. Older entries are dropped on append.
pub const MAX_HISTORY_ENTRIES: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryEntry {
    pub scanned_at: String,
    pub folder: String,
    pub recursive: bool,
    pub cancelled: bool,
    pub pdf_count: usize,
    pub folder_count: usize,
    pub success_count: usize,
    pub error_count: usize,
    pub encrypted_count: usize,
    pub total_pages: u64,
    pub total_a4_pages: f64,
    pub total_size_bytes: u64,
}

impl HistoryEntry {
    pub fn from_report(report: &ScanReport) -> Self {
        Self {
            scanned_at: crate::util::format_datetime(&report.scanned_at),
            folder: report.folder.display().to_string(),
            recursive: report.recursive,
            cancelled: report.cancelled,
            pdf_count: report.pdf_count(),
            folder_count: report.folder_count(),
            success_count: report.success_count(),
            error_count: report.error_count(),
            encrypted_count: report.encrypted_count(),
            total_pages: report.total_pages(),
            total_a4_pages: report.total_a4_pages(),
            total_size_bytes: report.total_size(),
        }
    }
}

/// Per-file differences between two scans of the same folder.
#[derive(Clone, Debug, PartialEq)]
pub struct FileDiff {
    pub relative_path: String,
    pub old_pages: Option<u32>,
    pub new_pages: Option<u32>,
    pub old_size: u64,
    pub new_size: u64,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ScanDiff {
    /// Files present in the new scan but not the old one.
    pub added: Vec<FileDiff>,
    /// Files present in the old scan but not the new one.
    pub removed: Vec<FileDiff>,
    /// Files whose page count or size changed.
    pub changed: Vec<FileDiff>,
}

impl ScanDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }

    pub fn total(&self) -> usize {
        self.added.len() + self.removed.len() + self.changed.len()
    }
}

/// Compares two finished scans file by file, matched by `relative_path`.
pub fn compare_reports(old: &ScanReport, new: &ScanReport) -> ScanDiff {
    let mut diff = ScanDiff::default();

    for new_file in &new.files {
        match old
            .files
            .iter()
            .find(|old_file| old_file.relative_path == new_file.relative_path)
        {
            None => diff.added.push(FileDiff {
                relative_path: new_file.relative_path.clone(),
                old_pages: None,
                new_pages: new_file.page_count,
                old_size: 0,
                new_size: new_file.size_bytes,
            }),
            Some(old_file)
                if old_file.page_count != new_file.page_count
                    || old_file.size_bytes != new_file.size_bytes =>
            {
                diff.changed.push(FileDiff {
                    relative_path: new_file.relative_path.clone(),
                    old_pages: old_file.page_count,
                    new_pages: new_file.page_count,
                    old_size: old_file.size_bytes,
                    new_size: new_file.size_bytes,
                })
            }
            Some(_) => {}
        }
    }

    for old_file in &old.files {
        if !new
            .files
            .iter()
            .any(|new_file| new_file.relative_path == old_file.relative_path)
        {
            diff.removed.push(FileDiff {
                relative_path: old_file.relative_path.clone(),
                old_pages: old_file.page_count,
                new_pages: None,
                old_size: old_file.size_bytes,
                new_size: 0,
            });
        }
    }

    diff.added
        .sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    diff.removed
        .sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    diff.changed
        .sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    diff
}

/// Appends one entry to the history file, trimming old entries.
pub fn append_entry(entry: &HistoryEntry) {
    let path = history_path();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }

    let mut entries = load_entries();
    entries.push(entry.clone());
    if entries.len() > MAX_HISTORY_ENTRIES {
        let excess = entries.len() - MAX_HISTORY_ENTRIES;
        entries.drain(..excess);
    }

    if let Ok(mut file) = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)
    {
        for entry in &entries {
            let _ = writeln!(file, "{}", serialize_entry(entry));
        }
    }
}

/// Loads history entries, newest last. Corrupt lines are skipped.
pub fn load_entries() -> Vec<HistoryEntry> {
    let content = fs::read_to_string(history_path()).unwrap_or_default();
    content.lines().filter_map(parse_entry).collect()
}

/// Finds the most recent entry for the same folder scanned with the same
/// recursion setting, excluding `exclude_index` (the just-finished scan).
pub fn previous_for_folder(
    entries: &[HistoryEntry],
    folder: &str,
    recursive: bool,
    exclude_index: Option<usize>,
) -> Option<(usize, HistoryEntry)> {
    entries
        .iter()
        .enumerate()
        .rev()
        .find(|(index, entry)| {
            Some(*index) != exclude_index && entry.folder == folder && entry.recursive == recursive
        })
        .map(|(index, entry)| (index, entry.clone()))
}

/// Renders a human-readable comparison summary for a modal dialog.
pub fn format_diff_summary(diff: &ScanDiff, old_label: &str, new_label: &str) -> String {
    if diff.is_empty() {
        return format!(
            "Không có thay đổi nào giữa hai lần quét.\n\nTrước: {old_label}\nSau: {new_label}"
        );
    }

    let mut out = format!("So sánh hai lần quét:\n\nTrước: {old_label}\nSau: {new_label}\n");
    let mut section = |title: &str, items: &[FileDiff]| {
        if items.is_empty() {
            return;
        }
        out.push_str(&format!("\n{} ({}):\n", title, items.len()));
        for item in items.iter().take(30) {
            out.push_str(&format!(
                "  • {} ({} → {})\n",
                truncate(&item.relative_path, 80),
                item.old_pages
                    .map(|pages| pages.to_string())
                    .unwrap_or_else(|| "—".to_string()),
                item.new_pages
                    .map(|pages| pages.to_string())
                    .unwrap_or_else(|| "—".to_string()),
            ));
        }
        if items.len() > 30 {
            out.push_str(&format!("  … và {} tệp nữa\n", items.len() - 30));
        }
    };

    section("Tệp mới thêm", &diff.added);
    section("Tệp đã mất", &diff.removed);
    section("Tệp đổi số trang/dung lượng", &diff.changed);
    out
}

fn escape_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            ch => out.push(ch),
        }
    }
    out
}

fn unescape_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                if let Ok(code) = u32::from_str_radix(&hex, 16) {
                    if let Some(decoded) = char::from_u32(code) {
                        out.push(decoded);
                        continue;
                    }
                }
                out.push_str("\\u");
                out.push_str(&hex);
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn serialize_entry(entry: &HistoryEntry) -> String {
    format!(
        "{{\"scanned_at\":\"{}\",\"folder\":\"{}\",\"recursive\":{},\"cancelled\":{},\"pdf_count\":{},\"folder_count\":{},\"success_count\":{},\"error_count\":{},\"encrypted_count\":{},\"total_pages\":{},\"total_a4_pages\":{:.2},\"total_size_bytes\":{}}}",
        escape_json(&entry.scanned_at),
        escape_json(&entry.folder),
        entry.recursive,
        entry.cancelled,
        entry.pdf_count,
        entry.folder_count,
        entry.success_count,
        entry.error_count,
        entry.encrypted_count,
        entry.total_pages,
        entry.total_a4_pages,
        entry.total_size_bytes,
    )
}

fn split_fields(line: &str) -> Vec<String> {
    // Splits top-level `"key": value` pairs of the flat history object.
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut in_string = false;
    let mut escaped = false;
    let mut depth = 0i32;

    for ch in line.chars() {
        if in_string {
            current.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                current.push(ch);
            }
            '{' | '[' => {
                depth += 1;
                current.push(ch);
            }
            '}' | ']' => {
                depth -= 1;
                current.push(ch);
            }
            ',' if depth <= 1 => {
                fields.push(std::mem::take(&mut current));
            }
            _ => current.push(ch),
        }
    }
    if !current.trim().is_empty() {
        fields.push(current);
    }
    fields
}

fn field_value<'a>(field: &'a str) -> Option<(&'a str, &'a str)> {
    let mut in_string = false;
    let mut escaped = false;
    for (index, ch) in field.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            ':' => {
                let key = field[..index].trim().trim_matches('"');
                return Some((key, field[index + 1..].trim()));
            }
            _ => {}
        }
    }
    None
}

fn parse_string(value: &str) -> Option<String> {
    let value = value.trim();
    if !(value.starts_with('"') && value.ends_with('"') && value.len() >= 2) {
        return None;
    }
    Some(unescape_json(&value[1..value.len() - 1]))
}

fn parse_entry(line: &str) -> Option<HistoryEntry> {
    let line = line.trim().trim_matches(|ch| ch == '{' || ch == '}');
    let mut scanned_at = None;
    let mut folder = None;
    let mut recursive = None;
    let mut cancelled = None;
    let mut pdf_count = None;
    let mut folder_count = None;
    let mut success_count = None;
    let mut error_count = None;
    let mut encrypted_count = None;
    let mut total_pages = None;
    let mut total_a4_pages = None;
    let mut total_size_bytes = None;

    for field in split_fields(line) {
        let (key, value) = field_value(&field)?;
        match key {
            "scanned_at" => scanned_at = parse_string(value),
            "folder" => folder = parse_string(value),
            "recursive" => recursive = value.parse().ok(),
            "cancelled" => cancelled = value.parse().ok(),
            "pdf_count" => pdf_count = value.parse().ok(),
            "folder_count" => folder_count = value.parse().ok(),
            "success_count" => success_count = value.parse().ok(),
            "error_count" => error_count = value.parse().ok(),
            "encrypted_count" => encrypted_count = value.parse().ok(),
            "total_pages" => total_pages = value.parse().ok(),
            "total_a4_pages" => total_a4_pages = value.parse().ok(),
            "total_size_bytes" => total_size_bytes = value.parse().ok(),
            _ => {}
        }
    }

    Some(HistoryEntry {
        scanned_at: scanned_at?,
        folder: folder?,
        recursive: recursive?,
        cancelled: cancelled.unwrap_or(false),
        pdf_count: pdf_count?,
        folder_count: folder_count.unwrap_or(0),
        success_count: success_count.unwrap_or(0),
        error_count: error_count.unwrap_or(0),
        encrypted_count: encrypted_count.unwrap_or(0),
        total_pages: total_pages?,
        total_a4_pages: total_a4_pages.unwrap_or(0.0),
        total_size_bytes: total_size_bytes.unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::FileReport;

    fn entry(label: &str) -> HistoryEntry {
        HistoryEntry {
            scanned_at: format!("14/12/2026 10:00:{label}"),
            folder: format!("C:\\Data\\{label}"),
            recursive: true,
            cancelled: false,
            pdf_count: 2,
            folder_count: 1,
            success_count: 2,
            error_count: 0,
            encrypted_count: 0,
            total_pages: 5,
            total_a4_pages: 5.0,
            total_size_bytes: 100,
        }
    }

    fn file(relative: &str, pages: Option<u32>, size: u64) -> FileReport {
        let mut file = FileReport::test_file(relative, relative, pages, None);
        file.size_bytes = size;
        file
    }

    #[test]
    fn entries_round_trip_with_special_characters() {
        let mut original = entry("x");
        original.folder = "D:\\Tài liệu \"báo cáo\"\n xuố\new".to_string();
        original.scanned_at = "14/12/2026 10:00:00".to_string();

        let text = serialize_entry(&original);
        let parsed = parse_entry(&text).unwrap();
        assert_eq!(parsed, original);
    }

    #[test]
    fn corrupt_lines_are_rejected() {
        assert!(parse_entry("").is_none());
        assert!(parse_entry("not json").is_none());
        assert!(parse_entry("{\"folder\": 42}").is_none());
        assert!(parse_entry("{\"scanned_at\": \"t\"}").is_none());
    }

    #[test]
    fn history_path_sits_next_to_settings() {
        let history = history_path();
        assert_eq!(history.file_name().unwrap(), "history.jsonl");
        assert_eq!(history.parent(), crate::settings::settings_path().parent());
    }

    #[test]
    fn compare_detects_added_removed_and_changed_files() {
        let old = crate::scan::ScanReport {
            folder: PathBuf::from("C:\\Data"),
            folder_name: "Data".to_string(),
            scanned_at: chrono::Local::now(),
            recursive: true,
            files: vec![
                file("giu.pdf", Some(2), 100),
                file("doi.pdf", Some(1), 100),
                file("mat.pdf", Some(5), 300),
            ],
            warnings: Vec::new(),
            cancelled: false,
        };
        let new = crate::scan::ScanReport {
            folder: PathBuf::from("C:\\Data"),
            folder_name: "Data".to_string(),
            scanned_at: chrono::Local::now(),
            recursive: true,
            files: vec![
                file("giu.pdf", Some(2), 100),
                file("doi.pdf", Some(4), 150),
                file("moi.pdf", Some(1), 50),
            ],
            warnings: Vec::new(),
            cancelled: false,
        };

        let diff = compare_reports(&old, &new);
        assert_eq!(diff.added.len(), 1);
        assert_eq!(diff.added[0].relative_path, "moi.pdf");
        assert_eq!(diff.removed.len(), 1);
        assert_eq!(diff.removed[0].relative_path, "mat.pdf");
        assert_eq!(diff.changed.len(), 1);
        assert_eq!(diff.changed[0].relative_path, "doi.pdf");
        assert_eq!(diff.changed[0].old_pages, Some(1));
        assert_eq!(diff.changed[0].new_pages, Some(4));
        assert!(!diff.is_empty());

        let empty = compare_reports(&old, &old);
        assert!(empty.is_empty());
    }

    #[test]
    fn previous_for_folder_skips_other_folders_and_current() {
        let entries = vec![entry("A"), entry("B"), entry("A")];
        let found = previous_for_folder(&entries, "C:\\Data\\B", true, None);
        assert_eq!(found.map(|(index, _)| index), Some(1));

        // Excluding the newest A entry finds the older one.
        let found = previous_for_folder(&entries, "C:\\Data\\A", true, Some(2));
        assert_eq!(found.map(|(index, _)| index), Some(0));

        assert!(previous_for_folder(&entries, "C:\\Nowhere", true, None).is_none());
    }

    #[test]
    fn diff_summary_mentions_every_section() {
        let diff = ScanDiff {
            added: vec![FileDiff {
                relative_path: "a.pdf".to_string(),
                old_pages: None,
                new_pages: Some(2),
                old_size: 0,
                new_size: 10,
            }],
            removed: vec![FileDiff {
                relative_path: "b.pdf".to_string(),
                old_pages: Some(3),
                new_pages: None,
                old_size: 10,
                new_size: 0,
            }],
            changed: vec![FileDiff {
                relative_path: "c.pdf".to_string(),
                old_pages: Some(1),
                new_pages: Some(5),
                old_size: 10,
                new_size: 12,
            }],
        };
        let summary = format_diff_summary(&diff, "trước", "sau");
        assert!(summary.contains("Tệp mới thêm"));
        assert!(summary.contains("Tệp đã mất"));
        assert!(summary.contains("Tệp đổi số trang"));
        assert!(summary.contains("a.pdf"));

        let empty = format_diff_summary(&ScanDiff::default(), "x", "y");
        assert!(empty.contains("Không có thay đổi"));
    }
}
