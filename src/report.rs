use std::collections::BTreeMap;
use std::fmt::Write as FmtWrite;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as IoWrite};
use std::path::{Path, PathBuf};

use chrono::Local;

use crate::scan::{FileReport, ScanReport};
use crate::util::{
    format_a4, format_bytes, format_datetime, format_number, format_system_time_short,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn write_html_report(report: &ScanReport) -> io::Result<PathBuf> {
    let content = html_report(report);
    write_report_file(report, "html", content.as_bytes())
}

pub fn write_csv_report(report: &ScanReport) -> io::Result<PathBuf> {
    let content = csv_report(report);
    let mut bytes = Vec::with_capacity(content.len() + 3);
    bytes.extend_from_slice(b"\xEF\xBB\xBF");
    bytes.extend_from_slice(content.as_bytes());
    write_report_file(report, "csv", &bytes)
}

/// Folder that receives reports when the scanned folder cannot be written to
/// (read-only media, protected folders, disconnected network shares...).
pub fn fallback_report_dir() -> PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("Documents").join("PDF Tool")
}

fn write_report_file(report: &ScanReport, extension: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    write_report_file_with_fallback(report, extension, bytes, &fallback_report_dir)
}

fn write_report_file_with_fallback(
    report: &ScanReport,
    extension: &str,
    bytes: &[u8],
    fallback_dir: &dyn Fn() -> PathBuf,
) -> io::Result<PathBuf> {
    let timestamp = Local::now().format("%Y%m%d_%H%M%S").to_string();
    let slug = sanitize_for_filename(&report.folder_name);
    let prefix = format!("bao-cao-pdf-tool_{slug}_{timestamp}");

    match write_unique_report(&report.folder, &prefix, extension, bytes) {
        Ok(path) => Ok(path),
        Err(primary_error) => {
            let fallback = fallback_dir();
            if fallback == report.folder {
                return Err(primary_error);
            }

            let fallback_result = fs::create_dir_all(&fallback)
                .and_then(|_| write_unique_report(&fallback, &prefix, extension, bytes));
            match fallback_result {
                Ok(path) => Ok(path),
                // Report the original problem: it is the one the user can act on.
                Err(_) => Err(primary_error),
            }
        }
    }
}

fn write_unique_report(
    folder: &Path,
    prefix: &str,
    extension: &str,
    bytes: &[u8],
) -> io::Result<PathBuf> {
    for attempt in 1..=999 {
        let filename = if attempt == 1 {
            format!("{prefix}.{extension}")
        } else {
            format!("{prefix}_{attempt}.{extension}")
        };
        let path = folder.join(filename);

        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(err) = file.write_all(bytes).and_then(|_| file.flush()) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(err);
                }
                return Ok(path);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }

    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "Không tìm được tên tệp báo cáo chưa tồn tại trong thư mục đã quét.",
    ))
}

pub fn html_report(report: &ScanReport) -> String {
    let folder_name = escape_html(&report.folder_name);
    let folder_path = escape_html(&report.folder.display().to_string());
    let scanned_at = format_datetime(&report.scanned_at);
    let scan_mode = if report.recursive {
        "Bao gồm tất cả thư mục con"
    } else {
        "Chỉ thư mục được chọn"
    };
    let status_text = if report.cancelled {
        "Đã hủy – kết quả một phần"
    } else {
        "Hoàn tất"
    };
    let status_class = if report.cancelled {
        "status-warn"
    } else {
        "status-ok"
    };

    let folder_tree = render_folder_tree(report);
    let folder_sections = render_folder_sections(report);
    let detail_summary = format!(
        "{} tệp · {} thư mục · {} trang · {} A4",
        format_number(report.pdf_count() as u64),
        format_number(report.folder_count() as u64),
        format_number(report.total_pages()),
        format!("{:.1}", report.total_a4_pages())
    );

    let mut warnings = String::new();
    if !report.warnings.is_empty() {
        warnings.push_str("<section class=\"warnings\"><h2>Cảnh báo trong quá trình quét</h2><ul>");
        for warning in &report.warnings {
            let _ = write!(warnings, "<li>{}</li>", escape_html(warning));
        }
        warnings.push_str("</ul></section>");
    }

    let cards = [
        card(
            "Tổng số trang",
            &format_number(report.total_pages()),
            "accent",
        ),
        card(
            "Trang A4 quy đổi",
            &format!("{:.1}", report.total_a4_pages()),
            "",
        ),
        card("Số tệp PDF", &format_number(report.pdf_count() as u64), ""),
        card(
            "Tệp đếm thành công",
            &format_number(report.success_count() as u64),
            "",
        ),
        card("Tệp lỗi", &format_number(report.error_count() as u64), ""),
        card(
            "Tệp mã hóa",
            &format_number(report.encrypted_count() as u64),
            "",
        ),
        card("Tổng dung lượng", &format_bytes(report.total_size()), ""),
        card("Trang / tệp", &format!("{:.1}", report.average_pages()), ""),
    ]
    .concat();

    let mut html = String::with_capacity(16_384);
    html.push_str("<!DOCTYPE html>\n<html lang=\"vi\">\n<head>\n<meta charset=\"utf-8\">\n");
    html.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    let _ = writeln!(
        html,
        "<meta name=\"generator\" content=\"PDF Tool {VERSION}\">\n<title>Báo cáo đếm trang PDF – {folder_name}</title>"
    );
    html.push_str("<style>");
    html.push_str(CSS);
    html.push_str("</style>\n</head>\n<body>\n<main class=\"page\">\n");

    let _ = writeln!(
        html,
        "<section class=\"hero\">\
            <div class=\"eyebrow\">BÁO CÁO ĐẾM TRANG PDF</div>\
            <h1>{folder_name}</h1>\
            <div class=\"path\">{folder_path}</div>\
            <div class=\"hero-meta\">\
                <span>Quét lúc <strong>{scanned_at}</strong></span>\
                <span>Phạm vi <strong>{scan_mode}</strong></span>\
                <span class=\"{status_class}\">Trạng thái <strong>{status_text}</strong></span>\
            </div>\
        </section>"
    );

    let _ = writeln!(html, "<section class=\"cards\">{cards}</section>");
    html.push_str(&warnings);

    if report.files.is_empty() {
        html.push_str(
            "<section class=\"table-wrap\">\
                <div class=\"section-title\">\
                    <h2>Chi tiết từng tệp PDF</h2><span>0 tệp</span>\
                </div>\
                <div class=\"empty\">Không tìm thấy tệp PDF nào trong phạm vi đã chọn.</div>\
            </section>",
        );
    } else {
        html.push_str(&folder_tree);
        html.push_str(&format!(
            "<section class=\"details-heading\">\
                <div>\
                    <h2>Chi tiết theo thư mục</h2>\
                    <p>Mỗi nhóm là một thư mục. Nhấn vào tiêu đề nhóm để thu gọn hoặc mở rộng. Nhãn và màu cho biết thư mục gốc hay thư mục con cấp mấy.</p>\
                </div>\
                <span>{detail_summary}</span>\
            </section>"
        ));
        html.push_str(&folder_sections);
    }

    let _ = writeln!(
        html,
        "<footer class=\"footnote\">\
            <p><strong>PDF Tool v{VERSION}</strong> · Báo cáo được tạo tự động.</p>\
            <p>Số trang được đọc trực tiếp từ cấu trúc của từng tệp PDF. Với PDF bị mã hóa, hỏng hoặc có cấu trúc bất thường, số trang có thể không đọc được và tệp sẽ được đánh dấu lỗi.</p>\
        </footer>"
    );
    html.push_str("</main>\n</body>\n</html>\n");
    html
}

struct FolderPalette {
    accent: &'static str,
    soft: &'static str,
    ink: &'static str,
}

fn folder_palette(depth: usize) -> FolderPalette {
    match depth {
        0 => FolderPalette {
            accent: "#0d7a70",
            soft: "#e7f5f2",
            ink: "#0a4f56",
        },
        1 => FolderPalette {
            accent: "#b26a00",
            soft: "#fff5e1",
            ink: "#7a4b00",
        },
        2 => FolderPalette {
            accent: "#2f6fb3",
            soft: "#eaf2fd",
            ink: "#1c4f86",
        },
        _ => FolderPalette {
            accent: "#7952b3",
            soft: "#f3edff",
            ink: "#56378a",
        },
    }
}

#[derive(Default)]
struct FolderNode<'a> {
    files: Vec<&'a FileReport>,
    children: BTreeMap<String, FolderNode<'a>>,
}

impl<'a> FolderNode<'a> {
    fn insert(&mut self, file: &'a FileReport) {
        let Some(folder) = file.relative_folder() else {
            self.files.push(file);
            return;
        };

        let mut node = self;
        for part in folder.split('\\').filter(|part| !part.is_empty()) {
            node = node.children.entry(part.to_string()).or_default();
        }
        node.files.push(file);
    }

    fn total_files(&self) -> usize {
        self.files.len()
            + self
                .children
                .values()
                .map(FolderNode::total_files)
                .sum::<usize>()
    }

    fn total_pages(&self) -> u64 {
        self.files
            .iter()
            .map(|file| file.page_count.unwrap_or(0) as u64)
            .sum::<u64>()
            + self
                .children
                .values()
                .map(FolderNode::total_pages)
                .sum::<u64>()
    }
}

fn build_folder_tree(report: &ScanReport) -> FolderNode<'_> {
    let mut root = FolderNode::default();
    for file in &report.files {
        root.insert(file);
    }
    root
}

fn render_folder_tree(report: &ScanReport) -> String {
    if report.files.is_empty() {
        return String::new();
    }

    let tree = build_folder_tree(report);
    let mut out = String::new();
    let _ = write!(
        out,
        "<section class=\"tree-card\">\
            <div class=\"section-title\">\
                <h2>Cấu trúc thư mục</h2>\
                <span>{} thư mục · {} tệp</span>\
            </div>\
            <ul class=\"tree\">",
        format_number(report.folder_count() as u64),
        format_number(report.pdf_count() as u64),
    );
    render_tree_node(&tree, 0, &report.folder_name, &mut out);
    out.push_str("</ul>");
    out.push_str(
        "<div class=\"legend\">\
            <span><i class=\"legend-dot root\"></i>Thư mục gốc</span>\
            <span><i class=\"legend-dot level-1\"></i>Thư mục con cấp 1</span>\
            <span><i class=\"legend-dot level-2\"></i>Thư mục con cấp 2</span>\
            <span><i class=\"legend-dot level-3\"></i>Cấp 3 trở lên</span>\
        </div>\
    </section>",
    );
    out
}

fn render_tree_node(node: &FolderNode<'_>, depth: usize, name: &str, out: &mut String) {
    let palette = folder_palette(depth);
    let tag = if depth == 0 {
        "GỐC".to_string()
    } else {
        format!("CẤP {depth}")
    };

    let _ = write!(
        out,
        "<li class=\"tree-node\" style=\"--accent:{};--soft:{}\">\
            <div class=\"tree-row\">\
                <span class=\"tree-dot\"></span>\
                <span class=\"tree-name\">{}</span>\
                <span class=\"tree-tag\">{}</span>\
                <span class=\"tree-stats\">{} tệp · {} trang</span>\
            </div>",
        palette.accent,
        palette.soft,
        escape_html(name),
        tag,
        format_number(node.total_files() as u64),
        format_number(node.total_pages()),
    );

    if !node.children.is_empty() {
        out.push_str("<ul>");
        for (child_name, child) in &node.children {
            render_tree_node(child, depth + 1, child_name, out);
        }
        out.push_str("</ul>");
    }
    out.push_str("</li>");
}

fn render_folder_sections(report: &ScanReport) -> String {
    let mut out = String::new();
    let mut number = 0usize;

    for (folder, files) in folder_groups(report) {
        let depth = folder_depth_of(&folder);
        let palette = folder_palette(depth);
        let level = if depth == 0 {
            "THƯ MỤC GỐC".to_string()
        } else {
            format!("THƯ MỤC CON · CẤP {depth}")
        };
        let title = match &folder {
            Some(path) => path
                .rsplit('\\')
                .next()
                .unwrap_or(path)
                .to_string(),
            None => report.folder_name.clone(),
        };
        let path = match &folder {
            Some(path) => format!("{} / {}", report.folder_name, path.replace('\\', " / ")),
            None => report.folder.display().to_string(),
        };
        let pages: u64 = files
            .iter()
            .map(|file| file.page_count.unwrap_or(0) as u64)
            .sum();
        let a4_pages: f64 = files.iter().filter_map(|file| file.a4_pages).sum();
        let size: u64 = files.iter().map(|file| file.size_bytes).sum();

        let _ = write!(
            out,
            "<details class=\"folder-group\" style=\"--accent:{};--soft:{};--ink:{}\" open>\
                <summary class=\"folder-head\">\
                    <div class=\"folder-heading\">\
                        <span class=\"folder-level\">{level}</span>\
                        <h3>{title}</h3>\
                        <div class=\"folder-path\">{path}</div>\
                    </div>\
                    <div class=\"folder-stats\">{} tệp · {} trang · {} A4 · {}</div>\
                    <span class=\"folder-toggle\" aria-hidden=\"true\"></span>\
                </summary>\
                <table>\
                    <thead><tr>\
                        <th class=\"number\">STT</th>\
                        <th>Tệp PDF</th>\
                        <th class=\"number\">Số trang</th>\
                        <th class=\"number\">Dung lượng</th>\
                        <th>Khổ trang</th>\
                        <th class=\"number\">A4</th>\
                        <th>Sửa đổi</th>\
                        <th>Trạng thái</th>\
                    </tr></thead>\
                    <tbody>",
            palette.accent,
            palette.soft,
            palette.ink,
            format_number(files.len() as u64),
            format_number(pages),
            format_a4(a4_pages),
            escape_html(&format_bytes(size)),
            level = level,
            title = escape_html(&title),
            path = escape_html(&path),
        );

        for file in files {
            number += 1;
            let row_class = if file.success() {
                ""
            } else {
                " class=\"row-error\""
            };
            let pages = file
                .page_count
                .map(|pages| format_number(pages as u64))
                .unwrap_or_else(|| "—".to_string());
            let size = escape_html(&format_bytes(file.size_bytes));
            let modified = escape_html(&format_system_time_short(file.modified));
            let file_name = escape_html(&file.file_name());
            let mut version_line = file
                .pdf_version
                .as_deref()
                .map(|version| format!(" · PDF {version}"))
                .unwrap_or_default();
            if file.encrypted {
                version_line.push_str(" · 🔒 mã hóa");
            }
            if file.rotated_pages > 0 {
                version_line.push_str(&format!(" · xoay {} trang", file.rotated_pages));
            }
            let full_path = escape_html(&format!("{}{}", file.path.display(), version_line));

            let (badge, error_text) = match &file.error {
                Some(error) => (
                    "<span class=\"badge badge-error\">Lỗi</span>".to_string(),
                    format!("<div class=\"err\">{}</div>", escape_html(error)),
                ),
                None => (
                    "<span class=\"badge badge-ok\">OK</span>".to_string(),
                    String::new(),
                ),
            };
            let page_size = escape_html(&file.page_size_label());
            let a4 = escape_html(&file.a4_pages_label());

            let _ = write!(
                out,
                "<tr{row_class}>\
                    <td class=\"number\">{number}</td>\
                    <td class=\"file\"><div class=\"filename\">{file_name}</div><div class=\"fullpath\">{full_path}</div></td>\
                    <td class=\"number\">{pages}</td>\
                    <td class=\"number\">{size}</td>\
                    <td>{page_size}</td>\
                    <td class=\"number\">{a4}</td>\
                    <td class=\"nowrap\">{modified}</td>\
                    <td>{badge}{error_text}</td>\
                </tr>",
            );
        }

        out.push_str("</tbody></table></details>");
    }

    out
}

pub fn csv_report(report: &ScanReport) -> String {
    let mut out = String::with_capacity(8_192);
    let scan_mode = if report.recursive {
        "Bao gồm thư mục con"
    } else {
        "Chỉ thư mục được chọn"
    };
    let scan_status = if report.cancelled {
        "Đã hủy – kết quả một phần"
    } else {
        "Hoàn tất"
    };
    let total_pages = report.total_pages().to_string();
    let total_size = report.total_size().to_string();
    let pdf_count = report.pdf_count().to_string();
    let folder_count = report.folder_count().to_string();
    let success_count = report.success_count().to_string();
    let error_count = report.error_count().to_string();
    let scanned_at = format_datetime(&report.scanned_at);

    out.push_str(&csv_row(["BÁO CÁO ĐẾM TRANG PDF"]));
    out.push_str(&csv_row(["Thư mục", report.folder_name.as_str()]));
    out.push_str(&csv_row([
        "Đường dẫn đầy đủ",
        report.folder.display().to_string().as_str(),
    ]));
    out.push_str(&csv_row(["Thời điểm quét", scanned_at.as_str()]));
    out.push_str(&csv_row(["Phạm vi", scan_mode]));
    out.push_str(&csv_row(["Trạng thái", scan_status]));
    out.push_str(&csv_row(["Tổng số tệp PDF", pdf_count.as_str()]));
    out.push_str(&csv_row(["Số thư mục", folder_count.as_str()]));
    out.push_str(&csv_row(["Tệp đếm thành công", success_count.as_str()]));
    out.push_str(&csv_row(["Tệp lỗi", error_count.as_str()]));
    out.push_str(&csv_row(["Tổng số trang", total_pages.as_str()]));
    out.push_str(&csv_row(["Tổng dung lượng (byte)", total_size.as_str()]));
    out.push_str("\r\n");

    // Per-folder summary first so a spreadsheet reader sees each folder's
    // totals without scrolling through every file.
    write_csv_folder_summary(&mut out, report);
    out.push_str("\r\n");

    // Detailed rows grouped by folder, each with its own header and subtotal.
    write_csv_folder_details(&mut out, report);

    if !report.warnings.is_empty() {
        out.push_str("\r\n");
        out.push_str(&csv_row(["CẢNH BÁO TRONG QUÁ TRÌNH QUÉT"]));
        for warning in &report.warnings {
            out.push_str(&csv_row([warning.as_str()]));
        }
    }

    out
}

/// One entry per folder: level, totals and sizes. Root folder first.
fn write_csv_folder_summary(out: &mut String, report: &ScanReport) {
    out.push_str(&csv_row(["TÓM TẮT THEO THƯ MỤC"]));
    out.push_str(&csv_row([
        "Cấp thư mục",
        "Loại thư mục",
        "Thư mục",
        "Đường dẫn",
        "Số tệp",
        "Số trang",
        "Trang A4 quy đổi",
        "Dung lượng (byte)",
        "Dung lượng",
    ]));

    for (folder, files) in folder_groups(report) {
        let depth = folder_depth_of(&folder);
        let kind = if depth == 0 { "Gốc" } else { "Con" };
        let level = depth.to_string();
        let name = match &folder {
            Some(folder) => folder
                .rsplit('\\')
                .next()
                .unwrap_or(folder)
                .to_string(),
            None => report.folder_name.clone(),
        };
        let path = match &folder {
            Some(folder) => format!("{} / {}", report.folder_name, folder.replace('\\', " / ")),
            None => report.folder.display().to_string(),
        };
        let count = files.len().to_string();
        let pages: u64 = files.iter().map(|file| file.page_count.unwrap_or(0) as u64).sum();
        let pages_text = format_number(pages);
        let a4: f64 = files.iter().filter_map(|file| file.a4_pages).sum();
        let a4_text = format_a4(a4);
        let size: u64 = files.iter().map(|file| file.size_bytes).sum();

        out.push_str(&csv_row([
            level.as_str(),
            kind,
            name.as_str(),
            path.as_str(),
            count.as_str(),
            pages_text.as_str(),
            a4_text.as_str(),
            size.to_string().as_str(),
            format_bytes(size).as_str(),
        ]));
    }
}

fn write_csv_folder_details(out: &mut String, report: &ScanReport) {
    out.push_str(&csv_row(["CHI TIẾT THEO THƯ MỤC"]));

    let mut number = 0usize;
    for (folder, files) in folder_groups(report) {
        let depth = folder_depth_of(&folder);
        let level_label = if depth == 0 {
            "THƯ MỤC GỐC".to_string()
        } else {
            format!("THƯ MỤC CON · CẤP {depth}")
        };
        let title = match &folder {
            Some(folder) => folder
                .rsplit('\\')
                .next()
                .map(|leaf| format!("{leaf} ({})", folder.replace('\\', " / ")))
                .unwrap_or_else(|| folder.clone()),
            None => report.folder_name.clone(),
        };
        let pages: u64 = files.iter().map(|file| file.page_count.unwrap_or(0) as u64).sum();
        let a4: f64 = files.iter().filter_map(|file| file.a4_pages).sum();
        let size: u64 = files.iter().map(|file| file.size_bytes).sum();
        let header = format!(
            "{level_label}: {title} — {} tệp · {} trang · {} A4 · {}",
            format_number(files.len() as u64),
            format_number(pages),
            format_a4(a4),
            format_bytes(size)
        );
        out.push_str(&csv_row([header.as_str()]));

        out.push_str(&csv_row([
            "STT",
            "Tên tệp",
            "Đường dẫn tương đối",
            "Đường dẫn đầy đủ",
            "Số trang",
            "Dung lượng (byte)",
            "Dung lượng",
            "Sửa đổi",
            "Trạng thái",
            "Lỗi",
            "Phiên bản PDF",
            "Mã hóa",
            "Khổ trang",
            "Trang A4 quy đổi",
        ]));

        for file in &files {
            number += 1;
            let file_number = number.to_string();
            let pages = file
                .page_count
                .map(|pages| pages.to_string())
                .unwrap_or_default();
            let size_bytes = file.size_bytes.to_string();
            let size_human = format_bytes(file.size_bytes);
            let modified = format_system_time_short(file.modified);
            let status = if file.success() { "OK" } else { "Lỗi" };
            let error = file.error.clone().unwrap_or_default();
            let file_name = file.file_name();
            let full_path = file.path.display().to_string();

            out.push_str(&csv_row([
                file_number.as_str(),
                file_name.as_str(),
                file.relative_path.as_str(),
                full_path.as_str(),
                pages.as_str(),
                size_bytes.as_str(),
                size_human.as_str(),
                modified.as_str(),
                status,
                error.as_str(),
                file.pdf_version.as_deref().unwrap_or(""),
                if file.encrypted { "Có" } else { "Không" },
                file.page_size_label().as_str(),
                file.a4_pages_label().as_str(),
            ]));
        }

        let subtotal = format!(
            "Tổng {}: {} tệp · {} trang · {} A4 · {}",
            match &folder {
                Some(folder) => folder
                    .rsplit('\\')
                    .next()
                    .unwrap_or(folder)
                    .to_string(),
                None => report.folder_name.clone(),
            },
            format_number(files.len() as u64),
            format_number(pages),
            format_a4(a4),
            format_bytes(size)
        );
        out.push_str(&csv_row([subtotal.as_str()]));
        out.push_str("\r\n");
    }
}

/// Folders in display order: the scanned root first, then subfolders
/// alphabetically. Shared by the summary and the detail sections so both
/// agree on grouping.
fn folder_groups(report: &ScanReport) -> Vec<(Option<String>, Vec<&FileReport>)> {
    let mut groups: BTreeMap<Option<String>, Vec<&FileReport>> = BTreeMap::new();
    for file in &report.files {
        groups.entry(file.relative_folder()).or_default().push(file);
    }

    let mut ordered = Vec::with_capacity(groups.len());
    if let Some(root_rows) = groups.remove(&None) {
        ordered.push((None, root_rows));
    }
    ordered.extend(groups.into_iter());
    ordered
}

fn folder_depth_of(folder: &Option<String>) -> usize {
    folder
        .as_deref()
        .map(|path| path.split('\\').filter(|part| !part.is_empty()).count())
        .unwrap_or(0)
}

pub fn write_json_report(report: &ScanReport) -> io::Result<PathBuf> {
    let content = json_report(report);
    write_report_file(report, "json", content.as_bytes())
}

/// Machine-readable report for scripts and automation. Field names are stable
/// ASCII keys; human-readable Vietnamese labels live in the HTML/CSV reports.
pub fn json_report(report: &ScanReport) -> String {
    let mut out = String::with_capacity(8_192);
    out.push_str("{\n");
    push_json_field(&mut out, "app", "PDF Tool", true);
    push_json_field(&mut out, "version", VERSION, true);
    push_json_field(
        &mut out,
        "folder",
        &report.folder.display().to_string(),
        true,
    );
    push_json_field(&mut out, "folder_name", &report.folder_name, true);
    push_json_field(
        &mut out,
        "scanned_at",
        &format_datetime(&report.scanned_at),
        true,
    );
    push_json_bool(&mut out, "recursive", report.recursive, true);
    push_json_bool(&mut out, "cancelled", report.cancelled, true);
    push_json_number(&mut out, "pdf_count", report.pdf_count() as u64, true);
    push_json_number(&mut out, "folder_count", report.folder_count() as u64, true);
    push_json_number(
        &mut out,
        "success_count",
        report.success_count() as u64,
        true,
    );
    push_json_number(&mut out, "error_count", report.error_count() as u64, true);
    push_json_number(
        &mut out,
        "encrypted_count",
        report.encrypted_count() as u64,
        true,
    );
    push_json_number(&mut out, "total_pages", report.total_pages(), true);
    push_json_float(&mut out, "total_a4_pages", report.total_a4_pages(), true);
    push_json_number(&mut out, "total_size_bytes", report.total_size(), true);

    out.push_str("  \"warnings\": [");
    for (index, warning) in report.warnings.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        push_json_string(&mut out, warning);
    }
    out.push_str("],\n");

    out.push_str("  \"files\": [");
    for (index, file) in report.files.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("\n    {");
        push_json_field_inline(&mut out, "path", &file.path.display().to_string());
        push_json_field_inline(&mut out, "relative_path", &file.relative_path);
        push_json_field_inline(&mut out, "file_name", &file.file_name());
        push_json_opt_inline(&mut out, "folder", file.relative_folder().as_deref());
        push_json_number_inline(&mut out, "folder_depth", file.folder_depth() as u64);
        push_json_opt_number_inline(&mut out, "pages", file.page_count.map(|pages| pages as u64));
        push_json_opt_float_inline(&mut out, "a4_pages", file.a4_pages);
        push_json_number_inline(&mut out, "size_bytes", file.size_bytes);
        push_json_opt_inline(
            &mut out,
            "modified",
            file.modified
                .map(|time| format_system_time_short(Some(time)))
                .as_deref(),
        );
        push_json_opt_inline(&mut out, "pdf_version", file.pdf_version.as_deref());
        push_json_bool_inline(&mut out, "encrypted", file.encrypted);
        push_json_opt_inline(
            &mut out,
            "page_size",
            Some(file.page_size_label())
                .filter(|label| label != "—")
                .as_deref(),
        );
        push_json_number_inline(&mut out, "rotated_pages", file.rotated_pages as u64);
        push_json_bool_inline(&mut out, "mixed_sizes", file.mixed_sizes);
        push_json_bool_inline(&mut out, "ok", file.success());
        push_json_opt_inline(&mut out, "error", file.error.as_deref());
        // Inline helpers always append ", "; drop the trailing one so the
        // object stays valid JSON.
        out.truncate(out.len().saturating_sub(2));
        out.push_str("}");
    }
    out.push_str("\n  ]\n}\n");
    out
}

fn push_json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

fn push_json_field(out: &mut String, key: &str, value: &str, comma: bool) {
    out.push_str("  \"");
    out.push_str(key);
    out.push_str("\": ");
    push_json_string(out, value);
    if comma {
        out.push(',');
    }
    out.push('\n');
}

fn push_json_number(out: &mut String, key: &str, value: u64, comma: bool) {
    out.push_str("  \"");
    out.push_str(key);
    out.push_str("\": ");
    let _ = write!(out, "{value}");
    if comma {
        out.push(',');
    }
    out.push('\n');
}

fn push_json_float(out: &mut String, key: &str, value: f64, comma: bool) {
    out.push_str("  \"");
    out.push_str(key);
    out.push_str("\": ");
    let _ = write!(out, "{value:.2}");
    if comma {
        out.push(',');
    }
    out.push('\n');
}

fn push_json_bool(out: &mut String, key: &str, value: bool, comma: bool) {
    out.push_str("  \"");
    out.push_str(key);
    out.push_str("\": ");
    out.push_str(if value { "true" } else { "false" });
    if comma {
        out.push(',');
    }
    out.push('\n');
}

fn push_json_field_inline(out: &mut String, key: &str, value: &str) {
    out.push('"');
    out.push_str(key);
    out.push_str("\": ");
    push_json_string(out, value);
    out.push_str(", ");
}

fn push_json_opt_inline(out: &mut String, key: &str, value: Option<&str>) {
    out.push('"');
    out.push_str(key);
    out.push_str("\": ");
    match value {
        Some(value) => push_json_string(out, value),
        None => out.push_str("null"),
    }
    out.push_str(", ");
}

fn push_json_number_inline(out: &mut String, key: &str, value: u64) {
    let _ = write!(out, "\"{key}\": {value}, ");
}

fn push_json_opt_number_inline(out: &mut String, key: &str, value: Option<u64>) {
    out.push('"');
    out.push_str(key);
    out.push_str("\": ");
    match value {
        Some(value) => {
            let _ = write!(out, "{value}");
        }
        None => out.push_str("null"),
    }
    out.push_str(", ");
}

fn push_json_opt_float_inline(out: &mut String, key: &str, value: Option<f64>) {
    out.push('"');
    out.push_str(key);
    out.push_str("\": ");
    match value {
        Some(value) => {
            let _ = write!(out, "{value:.2}");
        }
        None => out.push_str("null"),
    }
    out.push_str(", ");
}

fn push_json_bool_inline(out: &mut String, key: &str, value: bool) {
    out.push('"');
    out.push_str(key);
    out.push_str("\": ");
    out.push_str(if value { "true" } else { "false" });
    out.push_str(", ");
}

fn card(label: &str, value: &str, extra_class: &str) -> String {
    format!(
        "<div class=\"card {extra_class}\">\
            <div class=\"card-label\">{label}</div>\
            <div class=\"card-value\">{value}</div>\
        </div>"
    )
}

fn csv_row<I, S>(fields: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut line = String::new();
    for (index, field) in fields.into_iter().enumerate() {
        if index > 0 {
            line.push(',');
        }
        line.push('"');
        for ch in field.as_ref().chars() {
            match ch {
                '"' => line.push_str("\"\""),
                '\r' | '\n' => line.push(' '),
                _ => line.push(ch),
            }
        }
        line.push('"');
    }
    line.push_str("\r\n");
    line
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn sanitize_for_filename(text: &str) -> String {
    let mut out = String::new();
    let mut length = 0usize;

    for ch in text.chars() {
        if length >= 40 {
            break;
        }

        if ch.is_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
            length += 1;
        } else if ch.is_whitespace() {
            out.push('_');
            length += 1;
        }
    }

    let trimmed = out.trim_matches(|ch| ch == '_' || ch == '-' || ch == '.');
    if trimmed.is_empty() {
        "thu-muc".to_string()
    } else {
        trimmed.to_string()
    }
}

const CSS: &str = r#"
:root {
    color-scheme: light;
    --ink: #16202a;
    --muted: #647180;
    --line: #dbe3e8;
    --paper: #ffffff;
    --canvas: #eef2f4;
    --teal: #0d5c63;
    --teal-soft: #e0f2f1;
    --red: #b42318;
    --red-soft: #fff1f0;
}
* { box-sizing: border-box; }
html { background: var(--canvas); }
body {
    margin: 0;
    padding: 28px 18px 40px;
    color: var(--ink);
    font-family: "Segoe UI", system-ui, -apple-system, "Helvetica Neue", Arial, sans-serif;
    font-size: 15px;
    line-height: 1.45;
}
.page { max-width: 1180px; margin: 0 auto; }
.hero {
    background: linear-gradient(135deg, #0e3b4f 0%, #0d5c63 62%, #167d7f 100%);
    color: #fff;
    border-radius: 20px;
    padding: 34px 38px 30px;
    box-shadow: 0 16px 40px rgba(13, 59, 79, .20);
}
.eyebrow { font-size: 12px; letter-spacing: .16em; font-weight: 700; color: #b9e8e3; }
.hero h1 { margin: 10px 0 4px; font-size: clamp(26px, 4vw, 40px); line-height: 1.15; word-break: break-word; }
.hero .path {
    display: inline-block;
    max-width: 100%;
    margin-top: 6px;
    padding: 5px 10px;
    border: 1px solid rgba(255,255,255,.24);
    border-radius: 7px;
    background: rgba(0,0,0,.14);
    font-family: "Cascadia Mono", Consolas, "Courier New", monospace;
    font-size: 13px;
    word-break: break-all;
}
.hero-meta { display: flex; flex-wrap: wrap; gap: 8px 22px; margin-top: 20px; font-size: 13px; color: #d8f2ef; }
.hero-meta strong { color: #fff; }
.hero-meta .status-warn strong { color: #ffe7a3; }
.cards {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(155px, 1fr));
    gap: 12px;
    margin: 18px 0;
}
.card {
    background: var(--paper);
    border: 1px solid var(--line);
    border-radius: 14px;
    padding: 16px 18px;
    box-shadow: 0 4px 12px rgba(22, 32, 42, .04);
}
.card.accent { border-color: #7fc5bf; background: var(--teal-soft); }
.card-label { color: var(--muted); font-size: 12px; font-weight: 700; letter-spacing: .04em; text-transform: uppercase; }
.card-value { margin-top: 5px; font-size: 26px; font-weight: 750; color: var(--teal); font-variant-numeric: tabular-nums; }
.warnings {
    margin: 18px 0;
    padding: 16px 20px;
    border: 1px solid #f0d58a;
    border-radius: 12px;
    background: #fffaeb;
}
.warnings h2 { margin: 0 0 8px; font-size: 15px; }
.warnings ul { margin: 0; padding-left: 22px; }
.warnings li { margin: 4px 0; }
.tree-card {
    background: var(--paper);
    border: 1px solid var(--line);
    border-radius: 16px;
    margin: 18px 0;
    overflow: hidden;
    box-shadow: 0 6px 18px rgba(22, 32, 42, .05);
}
.tree { list-style: none; margin: 8px 18px 6px; padding: 0; }
.tree ul { list-style: none; margin: 2px 0 2px 20px; padding-left: 16px; border-left: 1px dashed #cfdade; }
.tree li { margin: 2px 0; }
.tree-row { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; padding: 6px 9px; border-radius: 8px; }
.tree-row:hover { background: #f7fafb; }
.tree-dot { width: 10px; height: 10px; border-radius: 50%; background: var(--accent); flex: none; }
.tree-name { font-weight: 600; word-break: break-word; }
.tree-tag {
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--accent);
    color: #fff;
    font-size: 10px;
    font-weight: 700;
    letter-spacing: .07em;
}
.tree-stats { margin-left: auto; color: var(--muted); font-size: 12px; white-space: nowrap; }
.legend { display: flex; flex-wrap: wrap; gap: 8px 18px; padding: 10px 20px 16px; color: var(--muted); font-size: 12px; }
.legend span { display: inline-flex; align-items: center; gap: 6px; }
.legend-dot { width: 9px; height: 9px; border-radius: 50%; display: inline-block; }
.legend-dot.root { background: #0d7a70; }
.legend-dot.level-1 { background: #b26a00; }
.legend-dot.level-2 { background: #2f6fb3; }
.legend-dot.level-3 { background: #7952b3; }
.details-heading {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 16px;
    margin: 22px 2px 2px;
}
.details-heading h2 { margin: 0; font-size: 19px; }
.details-heading p { margin: 4px 0 0; color: var(--muted); font-size: 13px; }
.details-heading > span { color: var(--muted); font-size: 13px; white-space: nowrap; }
.folder-group {
    background: var(--paper);
    border: 1px solid var(--line);
    border-left: 6px solid var(--accent);
    border-radius: 15px;
    margin: 14px 0;
    overflow: hidden;
    box-shadow: 0 5px 16px rgba(22, 32, 42, .05);
}
.folder-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 18px;
    padding: 15px 20px 14px;
    background: var(--soft);
    border-bottom: 1px solid var(--line);
    cursor: pointer;
    list-style: none;
}
.folder-head::-webkit-details-marker { display: none; }
.folder-head::marker { content: ""; }
.folder-toggle {
    flex: none;
    align-self: center;
    width: 26px;
    height: 26px;
    border-radius: 50%;
    background: var(--accent);
    color: #fff;
    font-size: 15px;
    font-weight: 700;
    line-height: 26px;
    text-align: center;
}
details.folder-group:not([open]) .folder-toggle::after { content: "+"; }
details.folder-group[open] .folder-toggle::after { content: "–"; }
details.folder-group:not([open]) .folder-head { border-bottom: none; }
.folder-heading { min-width: 0; }
.folder-level {
    display: inline-block;
    padding: 2px 9px;
    border-radius: 999px;
    background: var(--accent);
    color: #fff;
    font-size: 10px;
    font-weight: 700;
    letter-spacing: .08em;
}
.folder-head h3 { margin: 7px 0 3px; color: var(--ink); font-size: 18px; line-height: 1.25; word-break: break-word; }
.folder-path { color: var(--muted); font-family: "Cascadia Mono", Consolas, monospace; font-size: 11.5px; word-break: break-all; }
.folder-stats { color: var(--ink); font-size: 13px; white-space: nowrap; text-align: right; }
.folder-group table { border-collapse: collapse; }
.folder-group thead th { background: rgba(255, 255, 255, .62); }
.filename { font-weight: 600; word-break: break-word; }
.table-wrap {
    background: var(--paper);
    border: 1px solid var(--line);
    border-radius: 16px;
    overflow: hidden;
    box-shadow: 0 6px 18px rgba(22, 32, 42, .05);
}
.section-title { display: flex; align-items: baseline; justify-content: space-between; gap: 12px; padding: 18px 22px; border-bottom: 1px solid var(--line); }
.section-title h2 { margin: 0; font-size: 18px; }
.section-title span { color: var(--muted); font-size: 13px; }
table { width: 100%; border-collapse: collapse; }
thead th {
    background: #f5f8f9;
    color: #45525f;
    font-size: 11px;
    letter-spacing: .06em;
    text-transform: uppercase;
    text-align: left;
    padding: 10px 12px;
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
}
tbody td { padding: 11px 12px; border-bottom: 1px solid #edf1f3; vertical-align: top; }
tbody tr:last-child td { border-bottom: 0; }
tbody tr:nth-child(even) { background: #fbfcfd; }
tr.row-error { background: var(--red-soft) !important; }
.number { text-align: right; white-space: nowrap; font-variant-numeric: tabular-nums; }
.nowrap { white-space: nowrap; }
.file { min-width: 250px; word-break: break-word; }
.fullpath { margin-top: 2px; color: var(--muted); font-family: "Cascadia Mono", Consolas, monospace; font-size: 11px; word-break: break-all; }
.badge { display: inline-block; padding: 1px 7px; border-radius: 999px; font-size: 11px; font-weight: 700; }
.badge-ok { color: #086343; background: #d9f5e8; }
.badge-error { color: var(--red); background: #ffe0dd; }
.err { margin-top: 4px; color: var(--red); font-size: 12px; white-space: pre-wrap; word-break: break-word; }
.empty { padding: 34px 20px !important; text-align: center; color: var(--muted); }
.footnote { margin-top: 18px; color: var(--muted); font-size: 12px; }
.footnote p { margin: 4px 0; }
@media (max-width: 720px) {
    .hero { padding: 26px 22px; border-radius: 14px; }
    .table-wrap { overflow-x: auto; }
    table { min-width: 780px; }
    .section-title { padding: 14px 16px; }
    .tree { margin: 8px 10px 6px; }
    .tree-stats { margin-left: 0; width: 100%; }
    .details-heading { align-items: flex-start; flex-direction: column; gap: 4px; }
    .folder-head { flex-direction: column; gap: 6px; padding: 13px 15px; }
    .folder-stats { text-align: left; white-space: normal; }
}
@media print {
    @page { margin: 10mm; }
    html, body { background: #fff !important; }
    body { padding: 0; font-size: 11px; }
    .page { max-width: none; }
    .hero { break-inside: avoid; border-radius: 10px; padding: 20px 24px; box-shadow: none; print-color-adjust: exact; -webkit-print-color-adjust: exact; }
    .hero h1 { font-size: 26px; }
    .cards { gap: 8px; margin: 10px 0; }
    .card { padding: 10px 12px; box-shadow: none; break-inside: avoid; }
    .card-value { font-size: 19px; }
    .tree-card { box-shadow: none; border-radius: 8px; break-inside: avoid; }
    .folder-group { box-shadow: none; break-inside: avoid; }
    .folder-head { print-color-adjust: exact; -webkit-print-color-adjust: exact; }
    .folder-level, .tree-tag, .tree-dot, .legend-dot { print-color-adjust: exact; -webkit-print-color-adjust: exact; }
    .table-wrap { box-shadow: none; border-radius: 8px; }
    thead { display: table-header-group; }
    tr { break-inside: avoid; }
    tbody td { padding: 7px 8px; }
    .footnote { font-size: 10px; }
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::FileReport;
    use std::time::SystemTime;

    fn sample_report() -> ScanReport {
        ScanReport {
            folder: PathBuf::from(r"C:\Tài liệu\Báo cáo <2026>"),
            folder_name: "Báo cáo <2026>".to_string(),
            scanned_at: Local::now(),
            recursive: true,
            files: vec![
                FileReport::test_file_sized(
                    r"C:\Tài liệu\Báo cáo <2026>\hop-dong.pdf",
                    "hop-dong.pdf",
                    Some(12),
                    2048,
                    None,
                ),
                FileReport::test_file_sized(
                    r"C:\Tài liệu\Báo cáo <2026>\sub\loi.pdf",
                    r"sub\loi.pdf",
                    None,
                    512,
                    Some("Tệp bị hỏng & không đọc được"),
                ),
            ],
            warnings: vec!["Không đọc được thư mục con".to_string()],
            cancelled: false,
        }
    }

    #[test]
    fn html_prominently_contains_folder_and_escapes_content() {
        let report = sample_report();
        let html = html_report(&report);

        assert!(html.contains("BÁO CÁO ĐẾM TRANG PDF"));
        assert!(html.contains("Báo cáo &lt;2026&gt;"));
        assert!(html.contains(r"C:\Tài liệu\Báo cáo &lt;2026&gt;"));
        assert!(html.contains("Tổng số trang"));
        assert!(html.contains(">12<"));
        assert!(html.contains("Tệp bị hỏng &amp; không đọc được"));
        assert!(html.contains("sub\\loi.pdf"));
        assert!(html.contains("Không đọc được thư mục con"));
        assert!(html.contains("Cấu trúc thư mục"));
        assert!(html.contains("THƯ MỤC CON · CẤP 1"));
        assert!(html.contains("Trang A4 quy đổi"));
        assert!(html.contains(">12.0<"));
        assert!(html.contains("Khổ trang"));
        assert!(!html.contains("<2026>"));
    }

    #[test]
    fn html_groups_files_by_folder_level_and_escapes_tree_names() {
        let mut report = sample_report();
        report.files.push(FileReport::test_file_sized(
            r"C:\Tài liệu\Báo cáo <2026>\sub\sâu\ba.pdf",
            r"sub\sâu\ba.pdf",
            Some(3),
            1024,
            None,
        ));

        let html = html_report(&report);

        assert!(html.contains("THƯ MỤC GỐC"));
        assert!(html.contains("THƯ MỤC CON · CẤP 1"));
        assert!(html.contains("THƯ MỤC CON · CẤP 2"));
        assert!(html.contains("CẤP 2"));
        assert!(html.contains("sâu"));
        assert!(html.contains("folder-group"));
        assert!(html.contains("tree-card"));
        assert!(html.contains("--accent:#2f6fb3"));
        assert!(html.contains(">15<"));
    }

    #[test]
    fn csv_starts_with_folder_metadata_and_quotes_fields() {
        let report = sample_report();
        let csv = csv_report(&report);

        assert!(csv.starts_with("\"BÁO CÁO ĐẾM TRANG PDF\"\r\n"));
        assert!(csv.contains("\"Thư mục\",\"Báo cáo <2026>\""));
        assert!(csv.contains("\"Tổng số trang\",\"12\""));

        // Per-folder summary table comes before the details.
        assert!(csv.contains("\"TÓM TẮT THEO THƯ MỤC\""));
        assert!(csv.contains("\"Cấp thư mục\",\"Loại thư mục\",\"Thư mục\",\"Đường dẫn\""));
        assert!(csv.contains("\"0\",\"Gốc\""));
        assert!(csv.contains("\"1\",\"Con\",\"sub\""));

        // Details are grouped: folder header, column header, rows, subtotal.
        assert!(csv.contains("\"CHI TIẾT THEO THƯ MỤC\""));
        assert!(csv.contains("THƯ MỤC GỐC:"));
        assert!(csv.contains("THƯ MỤC CON · CẤP 1:"));
        assert!(csv.contains("\"STT\",\"Tên tệp\",\"Đường dẫn tương đối\""));
        assert!(csv.contains("\"Phiên bản PDF\",\"Mã hóa\",\"Khổ trang\",\"Trang A4 quy đổi\""));
        assert!(csv.contains("\"hop-dong.pdf\",\"hop-dong.pdf\""));
        assert!(csv.contains("\"sub\\loi.pdf\""));
        assert!(csv.contains("\"Tệp bị hỏng & không đọc được\""));
        assert!(csv.contains("Tổng Báo cáo <2026>: 1 tệp · 12 trang"));
        assert!(csv.contains("Tổng sub: 1 tệp · 0 trang"));
        assert!(csv.contains("\"CẢNH BÁO TRONG QUÁ TRÌNH QUÉT\""));
    }

    #[test]
    fn json_report_has_stable_keys_and_metadata() {
        let report = sample_report();
        let json = json_report(&report);

        assert!(json.contains("\"app\": \"PDF Tool\""));
        assert!(json.contains("\"folder_name\": \"Báo cáo <2026>\""));
        assert!(json.contains("\"pdf_count\": 2"));
        assert!(json.contains("\"total_pages\": 12"));
        assert!(json.contains("\"total_a4_pages\": 12.00"));
        assert!(json.contains("\"relative_path\": \"hop-dong.pdf\""));
        assert!(json.contains("\"pages\": 12"));
        assert!(json.contains("\"pdf_version\": \"1.4\""));
        assert!(json.contains("\"page_size\": \"A4\""));
        assert!(json.contains("\"pages\": null"));
        assert!(json.contains("\"error\": \"Tệp bị hỏng & không đọc được\""));
        assert!(json.starts_with('{'));
        assert!(json.trim_end().ends_with('}'));
        assert!(!json.contains(",}"));
        assert!(!json.contains(", ]"));
    }

    #[test]
    fn json_report_parses_with_strict_decoders() {
        // PowerShell 5.1 ConvertFrom-Json rejects trailing commas and
        // single quotes; this guards the automation contract.
        let report = sample_report();
        let json = json_report(&report);
        assert!(!json.contains('\''));
        assert!(!json.contains(",}"));
        assert!(!json.contains(",]"));

        let mut depth = 0i32;
        let mut in_string = false;
        let mut escaped = false;
        for ch in json.chars() {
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
                '{' | '[' => depth += 1,
                '}' | ']' => depth -= 1,
                _ => {}
            }
        }
        assert_eq!(depth, 0);
        assert!(!in_string);
    }

    #[test]
    fn csv_doubles_embedded_quotes_and_removes_newlines() {
        assert_eq!(csv_row(["a\"b"]), "\"a\"\"b\"\r\n");
        assert_eq!(csv_row(["a\nb"]), "\"a b\"\r\n");
    }

    #[test]
    fn report_filenames_are_sanitized_and_unique() {
        let nanos = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder = std::env::temp_dir().join(format!(
            "pdf-tool-report-test-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&folder).unwrap();

        let mut report = sample_report();
        report.folder = folder.clone();
        report.folder_name = "Báo cáo: tháng <12>".to_string();

        let first = write_html_report(&report).unwrap();
        let second = write_html_report(&report).unwrap();
        let csv = write_csv_report(&report).unwrap();

        assert!(first.exists());
        assert!(second.exists());
        assert!(csv.exists());
        assert_ne!(first, second);
        assert!(first
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("bao-cao-pdf-tool_"));
        assert_eq!(first.extension().unwrap(), "html");
        assert_eq!(csv.extension().unwrap(), "csv");

        let csv_bytes = fs::read(&csv).unwrap();
        assert!(csv_bytes.starts_with(b"\xEF\xBB\xBF"));

        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn filename_sanitization_has_a_fallback() {
        assert_eq!(sanitize_for_filename("<>:\"/\\|?*"), "thu-muc");
        assert_eq!(sanitize_for_filename("Báo cáo PDF"), "Báo_cáo_PDF");
    }

    #[test]
    fn report_falls_back_when_scanned_folder_is_not_writable() {
        let nanos = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "pdf-tool-fallback-test-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&base).unwrap();

        // A regular file used as a folder path cannot receive the report.
        let blocker = base.join("read-only.bin");
        fs::write(&blocker, b"x").unwrap();
        let fallback = base.join("du-phong");

        let mut report = sample_report();
        report.folder = blocker.join("khong-ghi-duoc");

        let html = write_report_file_with_fallback(
            &report,
            "html",
            html_report(&report).as_bytes(),
            &|| fallback.clone(),
        )
        .unwrap();
        let csv = write_report_file_with_fallback(
            &report,
            "csv",
            csv_report(&report).as_bytes(),
            &|| fallback.clone(),
        )
        .unwrap();

        assert_eq!(html.parent(), Some(fallback.as_path()));
        assert_eq!(csv.parent(), Some(fallback.as_path()));
        assert!(html.exists());
        assert!(csv.exists());
        assert!(html
            .file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with(".html"));
        assert_eq!(fs::read_to_string(&html).unwrap(), html_report(&report));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn report_keeps_primary_error_when_fallback_also_fails() {
        let nanos = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "pdf-tool-fallback-fail-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&base).unwrap();
        let blocker = base.join("read-only.bin");
        fs::write(&blocker, b"x").unwrap();

        let mut report = sample_report();
        report.folder = blocker.join("khong-ghi-duoc");

        let result = write_report_file_with_fallback(&report, "html", b"<html></html>", &|| {
            blocker.join("du-phong-cung-khong-ghi-duoc")
        });

        let error = result.unwrap_err();
        assert_ne!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(report.folder, blocker.join("khong-ghi-duoc"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn fallback_directory_lives_under_the_user_profile() {
        let fallback = fallback_report_dir();
        assert_eq!(fallback.file_name().unwrap(), "PDF Tool");
        assert!(fallback.is_absolute());
    }
}
