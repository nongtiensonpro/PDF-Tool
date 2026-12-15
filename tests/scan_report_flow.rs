//! Integration test exercising the public library API the way the GUI does:
//! scan a folder tree, then write both reports next to the scanned files.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

use pdf_tool::report::{
    csv_report, html_report, json_report, write_csv_report, write_html_report, write_json_report,
};
use pdf_tool::scan::{scan_folder, ScanUpdate};

struct TempFolder(PathBuf);

impl TempFolder {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "pdf-tool-integration-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        TempFolder(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFolder {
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

    let mut output = String::new();
    output.push_str("%PDF-1.4\n");
    let mut offsets = Vec::with_capacity(objects.len());
    for (index, object) in objects.iter().enumerate() {
        offsets.push(output.len());
        writeln!(output, "{} 0 obj\n{object}\nendobj", index + 1).unwrap();
    }
    let xref_offset = output.len();
    writeln!(output, "xref\n0 {}\n0000000000 65535 f ", objects.len() + 1).unwrap();
    for offset in offsets {
        writeln!(output, "{offset:010} 00000 n ").unwrap();
    }
    write!(
        output,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF",
        objects.len() + 1
    )
    .unwrap();

    fs::write(path, output).unwrap();
}

#[test]
fn scan_and_exports_flow_for_a_nested_folder() {
    let folder = TempFolder::new("flow");
    let sub = folder.path().join("Tài liệu con");
    let deep = sub.join("Sâu hơn");
    fs::create_dir_all(&deep).unwrap();

    write_pdf(&folder.path().join("goc.pdf"), 2);
    write_pdf(&sub.join("con.pdf"), 3);
    write_pdf(&deep.join("sau.pdf"), 1);
    fs::write(sub.join("hong.pdf"), b"not a pdf").unwrap();

    let cancel = AtomicBool::new(false);
    let mut discovered = None;
    let mut scanned = Vec::new();
    let report = scan_folder(folder.path(), true, &cancel, |update| match update {
        ScanUpdate::Discovered { total } => discovered = Some(total),
        ScanUpdate::FileScanned { done, file, .. } => scanned.push((done, file.relative_path)),
    });

    assert_eq!(discovered, Some(4));
    assert_eq!(scanned.len(), 4);
    assert_eq!(
        scanned.iter().map(|(done, _)| *done).collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );

    assert_eq!(report.folder, std::path::absolute(folder.path()).unwrap());
    assert_eq!(
        report.folder_name,
        folder.path().file_name().unwrap().to_string_lossy()
    );
    assert!(!report.cancelled);
    assert_eq!(report.pdf_count(), 4);
    assert_eq!(report.success_count(), 3);
    assert_eq!(report.error_count(), 1);
    assert_eq!(report.folder_count(), 3);
    assert_eq!(report.total_pages(), 6);

    let relative: Vec<&str> = report
        .files
        .iter()
        .map(|file| file.relative_path.as_str())
        .collect();
    assert_eq!(
        relative,
        [
            "goc.pdf",
            "Tài liệu con\\con.pdf",
            "Tài liệu con\\hong.pdf",
            "Tài liệu con\\Sâu hơn\\sau.pdf",
        ]
    );

    // HTML report written next to the scanned files.
    let html_path = write_html_report(&report).unwrap();
    assert_eq!(html_path.parent(), Some(folder.path()));
    assert_eq!(html_path.extension().unwrap(), "html");
    let html = fs::read_to_string(&html_path).unwrap();
    assert_eq!(html, html_report(&report));
    assert!(html.contains("Tài liệu con"));
    assert!(html.contains("THƯ MỤC ĐANG QUÉT"));
    assert!(html.contains("THƯ MỤC BÊN TRONG"));
    assert!(html.contains("<details class=\"folder-group\""));
    assert!(html.contains("Nhấn vào tiêu đề nhóm để thu gọn"));

    // CSV report with UTF-8 BOM so Excel opens Vietnamese correctly.
    let csv_path = write_csv_report(&report).unwrap();
    assert_eq!(csv_path.parent(), Some(folder.path()));
    assert_eq!(csv_path.extension().unwrap(), "csv");
    let csv_bytes = fs::read(&csv_path).unwrap();
    assert!(csv_bytes.starts_with(b"\xEF\xBB\xBF"));
    let csv = String::from_utf8(csv_bytes[3..].to_vec()).unwrap();
    assert_eq!(csv, csv_report(&report));
    assert!(csv.contains("\"TÓM TẮT THEO THƯ MỤC\""));
    assert!(csv.contains("\"1\",\"Bên trong\""));
    assert!(csv.contains("Tài liệu con"));
    assert!(csv.contains("\"CHI TIẾT THEO THƯ MỤC\""));
    assert!(csv.contains("THƯ MỤC ĐANG QUÉT:"));
    assert!(csv.contains("THƯ MỤC BÊN TRONG:"));
    assert!(csv.contains("Tổng Tài liệu con:"));
    assert!(csv.contains("hong.pdf"));
    assert!(csv.contains("\"1.4\",\"Không\",\"A4\""));

    // JSON report for automation.
    let json_path = write_json_report(&report).unwrap();
    assert_eq!(json_path.parent(), Some(folder.path()));
    assert_eq!(json_path.extension().unwrap(), "json");
    let json = fs::read_to_string(&json_path).unwrap();
    assert_eq!(json, json_report(&report));
    assert!(json.contains("\"pdf_count\": 4"));
    assert!(json.contains("\"total_pages\": 6"));
    assert!(json.contains("\"relative_path\": \"goc.pdf\""));
    assert!(json.contains("\"a4_pages\": 2.00"));

    // Neither report is mistaken for a PDF on a later scan.
    assert!(report
        .files
        .iter()
        .all(|file| !file.relative_path.ends_with(".html")
            && !file.relative_path.ends_with(".csv")
            && !file.relative_path.ends_with(".json")));
}
