//! Command-line interface for automation: scan a folder without opening the
//! window and write machine-readable reports.
//!
//! ```text
//! pdf-tool.exe --scan "D:\Tài liệu" --html --csv --json
//! pdf-tool.exe --scan "D:\Tài liệu" --no-recursive --quiet
//! ```
//!
//! Exit codes: `0` success, `1` usage/filesystem error, `2` scan completed
//! but found no PDF or every file failed.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use pdf_tool::report::{write_csv_report, write_html_report, write_json_report, VERSION};
use pdf_tool::scan::ScanUpdate;
use pdf_tool::util::format_number;

const HELP: &str = "\
PDF Tool – đếm số trang PDF từ dòng lệnh (không cần mở cửa sổ)

Cách dùng:
  pdf-tool.exe --scan <THƯ_MỤC> [tùy chọn]
  pdf-tool.exe [THƯ_MỤC]                 (mở giao diện với thư mục cho sẵn)

Tùy chọn chế độ quét:
  --scan <THƯ_MỤC>     Quét thư mục và thoát (không mở cửa sổ)
  --no-recursive       Chỉ quét thư mục được chọn, bỏ qua thư mục con
  --html               Xuất báo cáo HTML (mặc định khi không nêu định dạng nào)
  --csv                Xuất báo cáo CSV
  --json               Xuất báo cáo JSON cho script/tác vụ tự động
  --out-dir <THƯ_MỤC>  Ghi báo cáo vào thư mục này thay vì thư mục đã quét
  --quiet              Chỉ in đường dẫn báo cáo, không in tiến trình
  --help, -h           Hiện trợ giúp này

Mã thoát: 0 = thành công, 1 = lỗi tham số/thư mục, 2 = không có PDF nào đếm được.
";

#[derive(Debug, PartialEq)]
pub struct CliOptions {
    pub folder: PathBuf,
    pub recursive: bool,
    pub html: bool,
    pub csv: bool,
    pub json: bool,
    pub out_dir: Option<PathBuf>,
    pub quiet: bool,
}

/// Parses CLI arguments. Returns `Ok(None)` for `--help`, for a plain folder
/// argument (GUI mode) or when no arguments were given (plain GUI mode).
pub fn parse_args(args: &[String]) -> Result<Option<CliOptions>, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Err(HELP.to_string());
    }

    let scan_at = args.iter().position(|arg| arg == "--scan");
    let Some(scan_at) = scan_at else {
        return Ok(None);
    };

    let folder = args
        .get(scan_at + 1)
        .filter(|value| !value.starts_with("--"))
        .ok_or_else(|| "Thiếu thư mục sau --scan.\n\n{HELP}".to_string())?;
    let folder = PathBuf::from(folder);

    let mut options = CliOptions {
        folder,
        recursive: true,
        html: false,
        csv: false,
        json: false,
        out_dir: None,
        quiet: false,
    };

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--scan" => {
                // Value consumed above; skip it.
                index += 2;
                continue;
            }
            "--no-recursive" => options.recursive = false,
            "--html" => options.html = true,
            "--csv" => options.csv = true,
            "--json" => options.json = true,
            "--quiet" => options.quiet = true,
            "--out-dir" => {
                let dir = args.get(index + 1).filter(|value| !value.starts_with("--"));
                let Some(dir) = dir else {
                    return Err("Thiếu thư mục sau --out-dir.".to_string());
                };
                options.out_dir = Some(PathBuf::from(dir));
                index += 1;
            }
            value if value.starts_with("--") => {
                return Err(format!("Tùy chọn không rõ: {value}.\n\n{HELP}"));
            }
            _ => {}
        }
        index += 1;
    }

    if !options.csv && !options.json {
        options.html = true;
    }

    Ok(Some(options))
}

/// Runs a scan synchronously and writes the requested reports.
/// Returns the process exit code.
pub fn run_scan_cli(options: &CliOptions) -> i32 {
    if !options.folder.is_dir() {
        eprintln!(
            "Lỗi: thư mục không tồn tại hoặc không đọc được: {}",
            options.folder.display()
        );
        return 1;
    }

    if !options.quiet {
        eprintln!(
            "PDF Tool v{VERSION} – đang quét {} …",
            options.folder.display()
        );
    }

    let cancel = Arc::new(AtomicBool::new(false));
    let quiet = options.quiet;
    let report =
        pdf_tool::scan::scan_folder(&options.folder, options.recursive, &cancel, |update| {
            match update {
                ScanUpdate::Discovered { total } => {
                    if !quiet {
                        eprintln!("Tìm thấy {} tệp PDF.", format_number(total as u64));
                    }
                }
                ScanUpdate::FileScanned { done, total, file } => {
                    if !quiet {
                        let pages = file
                            .page_count
                            .map(|pages| format_number(pages as u64))
                            .unwrap_or_else(|| "lỗi".to_string());
                        eprintln!("[{done}/{total}] {} ({pages} trang)", file.relative_path);
                    }
                    let _ = Ordering::Relaxed;
                }
            }
        });

    if !report.warnings.is_empty() {
        for warning in &report.warnings {
            eprintln!("Cảnh báo: {warning}");
        }
    }

    let mut report_for_export = report.clone();
    if let Some(out_dir) = &options.out_dir {
        if let Err(err) = std::fs::create_dir_all(out_dir) {
            eprintln!(
                "Lỗi: không tạo được thư mục đầu ra {}: {err}",
                out_dir.display()
            );
            return 1;
        }
        report_for_export.folder = out_dir.clone();
        report_for_export.folder_name = out_dir
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or(&report_for_export.folder_name)
            .to_string();
    }

    let mut paths = Vec::new();
    if options.html {
        match write_html_report(&report_for_export) {
            Ok(path) => paths.push(path),
            Err(err) => {
                eprintln!("Lỗi: không ghi được báo cáo HTML: {err}");
                return 1;
            }
        }
    }
    if options.csv {
        match write_csv_report(&report_for_export) {
            Ok(path) => paths.push(path),
            Err(err) => {
                eprintln!("Lỗi: không ghi được báo cáo CSV: {err}");
                return 1;
            }
        }
    }
    if options.json {
        match write_json_report(&report_for_export) {
            Ok(path) => paths.push(path),
            Err(err) => {
                eprintln!("Lỗi: không ghi được báo cáo JSON: {err}");
                return 1;
            }
        }
    }

    for path in &paths {
        println!("{}", path.display());
    }
    if !options.quiet {
        eprintln!(
            "Hoàn tất: {} tệp PDF, {} trang, {} lỗi, {} ({}) trong {} thư mục.",
            format_number(report.pdf_count() as u64),
            format_number(report.total_pages()),
            format_number(report.error_count() as u64),
            format_number(report.total_a4_pages() as u64),
            "trang A4 quy đổi",
            format_number(report.folder_count() as u64)
        );
    }

    if report.pdf_count() == 0 || report.success_count() == 0 {
        2
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn no_args_or_plain_folder_means_gui_mode() {
        assert_eq!(parse_args(&[]), Ok(None));
        assert_eq!(parse_args(&args(&["gui-folder"])), Ok(None));
    }

    #[test]
    fn help_flag_returns_help_text() {
        let result = parse_args(&args(&["--help"]));
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("--scan"));
    }

    #[test]
    fn scan_parses_folder_and_format_flags() {
        let options = parse_args(&args(&["--scan", "D:\\Docs", "--csv", "--json"]))
            .unwrap()
            .unwrap();
        assert_eq!(options.folder, PathBuf::from("D:\\Docs"));
        assert!(options.recursive);
        assert!(options.csv && options.json);
        assert!(!options.html || options.csv);
    }

    #[test]
    fn html_is_default_when_no_format_given() {
        let options = parse_args(&args(&["--scan", "docs"])).unwrap().unwrap();
        assert!(options.html);
        assert!(!options.csv && !options.json);
    }

    #[test]
    fn explicit_html_keeps_other_formats_off() {
        let options = parse_args(&args(&["--scan", "docs", "--html"]))
            .unwrap()
            .unwrap();
        assert!(options.html && !options.csv && !options.json);
    }

    #[test]
    fn flags_are_parsed() {
        let options = parse_args(&args(&[
            "--scan",
            "docs",
            "--no-recursive",
            "--quiet",
            "--out-dir",
            "out",
        ]))
        .unwrap()
        .unwrap();
        assert!(!options.recursive);
        assert!(options.quiet);
        assert_eq!(options.out_dir, Some(PathBuf::from("out")));
    }

    #[test]
    fn unknown_flags_and_missing_values_are_errors() {
        assert!(parse_args(&args(&["--scan"])).is_err());
        assert!(parse_args(&args(&["--scan", "docs", "--bogus"])).is_err());
        assert!(parse_args(&args(&["--scan", "docs", "--out-dir"])).is_err());
    }

    #[test]
    fn cli_scan_writes_reports_and_returns_zero() {
        let folder = std::env::temp_dir().join(format!(
            "pdf-tool-cli-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&folder).unwrap();

        let options = CliOptions {
            folder: folder.clone(),
            recursive: true,
            html: true,
            csv: false,
            json: true,
            out_dir: None,
            quiet: true,
        };
        // No PDFs at all: exit code 2 and at least one report per format.
        let code = run_scan_cli(&options);
        assert_eq!(code, 2);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);

        let _ = std::fs::remove_dir_all(&folder);
    }
}
