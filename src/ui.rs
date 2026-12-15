use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;

use native_windows_gui as nwg;
use nwg::{Event, EventData};
use winapi::shared::windef::{HWND, RECT};
use winapi::um::commctrl::{
    CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_DODEFAULT, CDRF_NEWFONT, CDRF_NOTIFYITEMDRAW,
    LVGF_GROUPID, LVGF_HEADER, LVGROUP, LVIF_GROUPID, LVIS_FOCUSED, LVIS_SELECTED, LVITEMW,
    LVM_ENABLEGROUPVIEW, LVM_GETITEMSTATE, LVM_GETNEXTITEM, LVM_INSERTGROUP, LVM_REMOVEALLGROUPS,
    LVM_SETITEMSTATE, LVM_SETITEMW, LVNI_SELECTED, NMITEMACTIVATE, NMLVCUSTOMDRAW, NM_CUSTOMDRAW,
    NM_DBLCLK, NM_RCLICK,
};
use winapi::um::shellapi::ShellExecuteW;
use winapi::um::winbase::{GlobalAlloc, GlobalFree, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use winapi::um::wingdi::{CreateSolidBrush, DeleteObject};
use winapi::um::winuser::{
    AppendMenuW, BeginPaint, CloseClipboard, CreatePopupMenu, DestroyMenu, EmptyClipboard,
    EndPaint, FillRect, GetCursorPos, GetFocus, GetSystemMetrics, OpenClipboard, PostMessageW,
    SendMessageW, SetClipboardData, SetForegroundWindow, SetMenuDefaultItem, TrackPopupMenu,
    CF_UNICODETEXT, DLGC_WANTALLKEYS, DLGC_WANTARROWS, DLGC_WANTCHARS, MF_SEPARATOR, MF_STRING,
    NMHDR, PAINTSTRUCT, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNORMAL, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    VK_F5, VK_RETURN, WM_GETDLGCODE, WM_KEYDOWN, WM_NOTIFY, WM_NULL, WM_PAINT,
};

use pdf_tool::insight::DocumentInsight;
use pdf_tool::report::{write_csv_report, write_html_report, VERSION};
use pdf_tool::scan::{folder_display_name, scan_folder, FileReport, ScanReport, ScanUpdate};
use pdf_tool::settings::{self, Settings, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH};
use pdf_tool::util::{format_a4, format_bytes, format_number, format_system_time_short, truncate};

const WINDOW_TITLE: &str = "PDF Tool – Đếm số trang PDF";
const MARGIN: i32 = 20;
const BOTTOM_BUTTONS_WIDTH: i32 = 411;
const LIST_TOP: i32 = 352;
const LIST_BOTTOM_SPACE: i32 = 162;
const RULE_Y: i32 = 80;
const RULE_COLOR: [u8; 3] = [220, 227, 232];

const COL_STT: i32 = 40;
const COL_FOLDER: i32 = 200;
const COL_PAGES: i32 = 64;
const COL_SIZE: i32 = 90;
const COL_MODIFIED: i32 = 112;
const COL_STATUS: i32 = 140;
const COL_PAGESIZE: i32 = 96;
const COL_A4: i32 = 64;

const ROOT_BG: [u8; 3] = [226, 244, 240];
const ROOT_INK: [u8; 3] = [10, 79, 86];
const LEVEL1_BG: [u8; 3] = [255, 243, 222];
const LEVEL1_INK: [u8; 3] = [122, 75, 0];
const LEVEL2_BG: [u8; 3] = [232, 241, 252];
const LEVEL2_INK: [u8; 3] = [28, 79, 134];
const LEVEL3_BG: [u8; 3] = [243, 237, 255];
const LEVEL3_INK: [u8; 3] = [86, 55, 138];
const ERROR_BG: [u8; 3] = [255, 235, 232];
const ERROR_INK: [u8; 3] = [138, 28, 19];

/// High-contrast ink used when the accessibility toggle is on. Backgrounds
/// stay the same so folder levels remain distinguishable by colour.
const HIGH_CONTRAST_INK: [u8; 3] = [17, 17, 17];
const HIGH_CONTRAST_ERROR_INK: [u8; 3] = [122, 20, 0];

/// Background/text colors for one row of the result list.
#[derive(Clone, Copy)]
struct RowStyle {
    depth: usize,
    error: bool,
}

impl RowStyle {
    fn from_file(file: &FileReport) -> Self {
        Self {
            depth: file.folder_depth(),
            error: !file.success(),
        }
    }

    /// Returns `(background, text)` colors for the row.
    fn colors(self, high_contrast: bool) -> ([u8; 3], [u8; 3]) {
        if self.error {
            return if high_contrast {
                (ERROR_BG, HIGH_CONTRAST_ERROR_INK)
            } else {
                (ERROR_BG, ERROR_INK)
            };
        }
        if high_contrast {
            return (
                match self.depth {
                    0 => ROOT_BG,
                    1 => LEVEL1_BG,
                    2 => LEVEL2_BG,
                    _ => LEVEL3_BG,
                },
                HIGH_CONTRAST_INK,
            );
        }

        match self.depth {
            0 => (ROOT_BG, ROOT_INK),
            1 => (LEVEL1_BG, LEVEL1_INK),
            2 => (LEVEL2_BG, LEVEL2_INK),
            _ => (LEVEL3_BG, LEVEL3_INK),
        }
    }
}

fn colorref(color: [u8; 3]) -> u32 {
    color[0] as u32 | ((color[1] as u32) << 8) | ((color[2] as u32) << 16)
}

/* ------------------------------------------------------------------------- */
/* Small Win32 helpers                                                       */
/* ------------------------------------------------------------------------- */

const MENU_OPEN_FILE: usize = 1;
const MENU_OPEN_CONTAINING_FOLDER: usize = 2;
const MENU_COPY_PATH: usize = 3;
const MENU_INSIGHT: usize = 4;

fn to_wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

/// Opens a file or folder with its default Windows application.
fn open_with_default_app(path: &Path) -> Result<(), String> {
    let operation = to_wide(OsStr::new("open"));
    let file = to_wide(path.as_os_str());
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;

    if result > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecute trả về mã {result}"))
    }
}

fn open_row_file(owner: nwg::ControlHandle, path: &Path) {
    if let Err(error) = open_with_default_app(path) {
        nwg::modal_error_message(
            owner,
            "PDF Tool",
            &format!("Không mở được tệp:\n{}\n\n{error}", path.display()),
        );
    }
}

fn copy_to_clipboard(text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * size_of::<u16>();

    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if memory.is_null() {
            return false;
        }

        let target = GlobalLock(memory);
        if target.is_null() {
            GlobalFree(memory);
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), target as *mut u16, wide.len());
        GlobalUnlock(memory);

        if OpenClipboard(std::ptr::null_mut()) == 0 {
            GlobalFree(memory);
            return false;
        }

        let stored = EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT, memory).is_null();
        CloseClipboard();
        if !stored {
            GlobalFree(memory);
        }
        stored
    }
}

/// Opens the currently selected row, if any. Used by the Enter key and
/// shared with double-click behaviour.
fn open_selected_row(owner: nwg::ControlHandle, state: &Rc<RefCell<AppState>>, list_handle: HWND) {
    let index = unsafe {
        SendMessageW(
            list_handle,
            LVM_GETNEXTITEM,
            (-1isize) as usize,
            LVNI_SELECTED,
        )
    };
    if index < 0 {
        return;
    }
    let path = state
        .borrow()
        .row_paths
        .borrow()
        .get(index as usize)
        .cloned();
    if let Some(path) = path {
        open_row_file(owner, &path);
    }
}
/// Shows the context menu for a result row and performs the chosen action.
fn show_row_menu(owner: nwg::ControlHandle, path: &Path) {
    let Some(hwnd) = owner.hwnd() else {
        return;
    };

    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }

        let open = to_wide(OsStr::new("Mở tệp PDF"));
        let folder = to_wide(OsStr::new("Mở thư mục chứa tệp"));
        let copy = to_wide(OsStr::new("Sao chép đường dẫn"));
        AppendMenuW(menu, MF_STRING, MENU_OPEN_FILE, open.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(
            menu,
            MF_STRING,
            MENU_OPEN_CONTAINING_FOLDER,
            folder.as_ptr(),
        );
        AppendMenuW(menu, MF_STRING, MENU_COPY_PATH, copy.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        let insight = to_wide(OsStr::new("Xem thông tin & tóm tắt PDF"));
        AppendMenuW(menu, MF_STRING, MENU_INSIGHT, insight.as_ptr());
        SetMenuDefaultItem(menu, MENU_OPEN_FILE as u32, 0);

        let mut point = zeroed();
        GetCursorPos(&mut point);
        SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            std::ptr::null(),
        ) as usize;
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);

        match command {
            MENU_OPEN_FILE => open_row_file(owner, path),
            MENU_OPEN_CONTAINING_FOLDER => {
                let Some(folder) = path.parent() else {
                    return;
                };
                if let Err(err) = std::process::Command::new("explorer.exe")
                    .arg(folder)
                    .spawn()
                {
                    nwg::modal_error_message(
                        owner,
                        "PDF Tool",
                        &format!("Không mở được thư mục:\n{err}"),
                    );
                }
            }
            MENU_COPY_PATH if !copy_to_clipboard(&path.display().to_string()) => {
                nwg::modal_error_message(
                    owner,
                    "PDF Tool",
                    "Không sao chép được đường dẫn vào bộ nhớ tạm.",
                );
            }
            MENU_INSIGHT => show_insight(owner, path.to_path_buf()),
            _ => {}
        }
    }
}

/// Opens the offline "PDF info & summary" dialog. Extraction happens on a
/// background thread and is delivered through a `Notice`, so the dialog
/// never blocks the UI while a large book is being read.
fn show_insight(owner: nwg::ControlHandle, path: PathBuf) {
    use std::sync::mpsc;

    let mut dialog = nwg::Window::default();
    nwg::Window::builder()
        .size((700, 600))
        .position((220, 120))
        .title("Thông tin & tóm tắt PDF")
        .parent(Some(&owner))
        .build(&mut dialog)
        .expect("tạo cửa sổ thông tin");

    let mut dialog_font = nwg::Font::default();
    nwg::Font::builder()
        .family("Segoe UI")
        .size(18)
        .build(&mut dialog_font)
        .expect("font thông tin");

    let mut body = nwg::TextBox::default();
    nwg::TextBox::builder()
        .text("Đang đọc nội dung PDF…")
        .position((12, 12))
        .size((660, 540))
        .readonly(true)
        .font(Some(&dialog_font))
        .parent(&dialog)
        .build(&mut body)
        .expect("hộp nội dung thông tin");

    let mut notice = nwg::Notice::default();
    nwg::Notice::builder()
        .parent(&dialog)
        .build(&mut notice)
        .expect("bộ nhận thông tin");

    let (sender, receiver) = mpsc::channel::<Result<pdf_tool::insight::DocumentInsight, String>>();
    let notice_sender = notice.sender();
    std::thread::spawn(move || {
        let result = pdf_tool::insight::analyze_pdf(&path);
        let _ = sender.send(result);
        notice_sender.notice();
    });

    let closed = Rc::new(Cell::new(false));
    let closed_flag = Rc::clone(&closed);
    let receiver_cell = Rc::new(receiver);
    let body_ref = Rc::new(body);
    let body_for_handler = Rc::clone(&body_ref);
    let handler =
        nwg::full_bind_event_handler(&dialog.handle, move |evt, _data, _handle| match evt {
            // The dialog owns a single Notice, exactly like the main
            // window, so no handle guard is needed.
            Event::OnNotice => {
                if let Ok(result) = receiver_cell.try_recv() {
                    let text = match result {
                        Ok(insight) => format_insight(&insight),
                        Err(err) => format!("Không đọc được nội dung PDF:\n{err}"),
                    };
                    body_for_handler.set_text_unix2dos(&text);
                }
            }
            Event::OnWindowClose => closed_flag.set(true),
            _ => {}
        });

    dialog.set_visible(true);
    // Pump messages manually: NWG's threaded dispatch loop only returns on
    // application quit, which would trap this function after the dialog is
    // closed. Checking `closed` each turn lets the dialog close cleanly.
    use std::mem;
    use winapi::um::winuser::{DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE};
    while !closed.get() {
        unsafe {
            let mut msg: MSG = mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    nwg::unbind_event_handler(&handler);
}

/// Renders the insight card as plain text for the dialog.
fn format_insight(insight: &pdf_tool::insight::DocumentInsight) -> String {
    let mut out = String::new();
    let line = |out: &mut String, label: &str, value: Option<&String>| {
        if let Some(value) = value.filter(|v| !v.is_empty()) {
            out.push_str(&format!("{label}: {value}\n"));
        }
    };
    line(&mut out, "Tiêu đề", insight.title.as_ref());
    line(&mut out, "Tác giả", insight.author.as_ref());
    line(&mut out, "Chủ đề (metadata)", insight.subject.as_ref());
    line(&mut out, "Phần mềm tạo", insight.creator.as_ref());
    line(&mut out, "Phần mềm xuất", insight.producer.as_ref());
    line(&mut out, "Ngày tạo", insight.creation_date.as_ref());
    line(&mut out, "Ngày sửa", insight.mod_date.as_ref());
    if insight.title.is_none() {
        if let Some(title) = &insight.detected_title {
            out.push_str(&format!("Tiêu đề (nhận dạng từ chữ lớn): {title}\n"));
        }
    }
    if !insight.keywords.is_empty() {
        out.push_str(&format!(
            "Từ khóa (metadata): {}\n",
            insight.keywords.join(", ")
        ));
    }
    out.push_str(&format!(
        "\nSố trang: {} · trang có chữ: {} · số từ trích được: {}\n",
        insight.total_pages, insight.pages_with_text, insight.word_count
    ));
    out.push_str(&format!("\nTỆP NÀY NÓI VỀ GÌ?\n{}\n", insight.about));
    if !insight.keywords_from_text.is_empty() {
        let terms: Vec<String> = insight
            .keywords_from_text
            .iter()
            .map(|(word, count)| format!("{word} ({count})"))
            .collect();
        out.push_str(&format!("\nTỪ KHÓA NỔI BẬT\n{}\n", terms.join(", ")));
    }
    if !insight.summary.is_empty() {
        out.push_str("\nTÓM TẮT NỘI DUNG (câu trích tiêu biểu)\n");
        for (index, sentence) in insight.summary.iter().enumerate() {
            out.push_str(&format!("{}. {}\n", index + 1, sentence));
        }
    }
    if !insight.outline.is_empty() {
        out.push_str("\nMỤC LỤC / BOOKMARK\n");
        for title in insight.outline.iter().take(20) {
            out.push_str(&format!("• {title}\n"));
        }
    }
    out
}

/// Selects a single row in the ListView (used before showing its context menu).
unsafe fn select_list_row(list_handle: HWND, index: usize) {
    let mut item: LVITEMW = zeroed();
    item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
    item.state = 0;
    SendMessageW(
        list_handle,
        LVM_SETITEMSTATE,
        (-1isize) as usize,
        &item as *const LVITEMW as isize,
    );

    item.state = LVIS_SELECTED | LVIS_FOCUSED;
    SendMessageW(
        list_handle,
        LVM_SETITEMSTATE,
        index,
        &item as *const LVITEMW as isize,
    );
}

/* ------------------------------------------------------------------------- */
/* ListView folder groups (native collapsible headers)                       */
/* ------------------------------------------------------------------------- */

/// Key identifying one folder group: `None` is the scanned root folder.
fn folder_key(file: &FileReport) -> Option<String> {
    file.relative_folder()
}

/// Level dot shown in the folder column. The dot inherits the row's text
/// colour (set per level by custom draw), so no level words are needed.
fn folder_cell(_file: &FileReport) -> String {
    "●".to_string()
}

/// Header text for a folder group: an icon, the folder name in capitals and
/// its visible totals on one line. No level words — depth shows through the
/// indentation and the connecting line.
fn group_title(folder: &Option<String>, folder_name: &str, files: &[&FileReport]) -> String {
    let name = match folder {
        None => folder_name.to_uppercase(),
        Some(path) => {
            let leaf = path.rsplit('\\').next().unwrap_or(path);
            let depth = path.split('\\').filter(|part| !part.is_empty()).count();
            format!(
                "{}└─▣  {}",
                "   ".repeat(depth.saturating_sub(1)),
                leaf.to_uppercase()
            )
        }
    };
    let root_mark = if folder.is_none() { "▣  " } else { "" };
    format!("{root_mark}{name}  —  {}", group_stats(folder, files))
}

/// `8 trang · 5 tệp · 753 B` summary used in group headers, with an optional
/// breadcrumb when the leaf name alone is ambiguous.
fn group_stats(folder: &Option<String>, files: &[&FileReport]) -> String {
    let pages: u64 = files
        .iter()
        .map(|file| file.page_count.unwrap_or(0) as u64)
        .sum();
    let a4: f64 = files.iter().filter_map(|file| file.a4_pages).sum();
    let size: u64 = files.iter().map(|file| file.size_bytes).sum();
    let full_path = match folder {
        // Skip the breadcrumb when it merely repeats the leaf folder name.
        Some(path) if path.rsplit('\\').next().is_some_and(|leaf| path == leaf) => String::new(),
        Some(path) => format!(" · {}", path.replace('\\', " / ")),
        None => String::new(),
    };
    format!(
        "{} trang · {} tệp · {} A4 · {}{}",
        format_number(pages),
        format_number(files.len() as u64),
        format_a4(a4),
        format_bytes(size),
        full_path,
    )
}

fn enable_group_view(list_handle: HWND) {
    unsafe {
        SendMessageW(list_handle, LVM_ENABLEGROUPVIEW, 1, 0);
    }
}

fn clear_groups(list_handle: HWND) {
    unsafe {
        SendMessageW(list_handle, LVM_REMOVEALLGROUPS, 0, 0);
    }
}

fn insert_folder_group(list_handle: HWND, group_id: i32, title: &str) -> bool {
    // NOTE: collapsing is implemented by the app itself (rows of collapsed
    // folders are simply not inserted; see rebuild_folder_groups) because
    // LVM_SETGROUPINFO state changes are unreliable here. The header always
    // shows the folder totals so a collapsed group still informs at a glance.
    // Group headers therefore do not carry the native collapse chevron.
    let mut title_wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let mut group: LVGROUP = zeroed();
        group.cbSize = size_of::<LVGROUP>() as u32;
        group.mask = LVGF_HEADER | LVGF_GROUPID;
        group.pszHeader = title_wide.as_mut_ptr();
        group.cchHeader = title_wide.len() as i32;
        group.iGroupId = group_id;

        SendMessageW(
            list_handle,
            LVM_INSERTGROUP,
            group_id as usize,
            &group as *const LVGROUP as isize,
        ) != -1
    }
}

fn set_row_group(list_handle: HWND, row: usize, group_id: i32) {
    unsafe {
        let mut item: LVITEMW = zeroed();
        item.mask = LVIF_GROUPID;
        item.iItem = row as i32;
        item.iGroupId = group_id;
        SendMessageW(
            list_handle,
            LVM_SETITEMW,
            0,
            &item as *const LVITEMW as isize,
        );
    }
}

/* ------------------------------------------------------------------------- */
/* Fonts                                                                     */
/* ------------------------------------------------------------------------- */

struct Fonts {
    title: nwg::Font,
    subtitle: nwg::Font,
    section: nwg::Font,
    caption: nwg::Font,
    value: nwg::Font,
}

fn make_font(size: u32, weight: u32) -> Result<nwg::Font, String> {
    let mut font = nwg::Font::default();
    nwg::Font::builder()
        .family("Segoe UI")
        .size(size)
        .weight(weight)
        .build(&mut font)
        .map_err(|err| format!("Không tạo được font: {err}"))?;
    Ok(font)
}

fn build_fonts() -> Result<Fonts, String> {
    Ok(Fonts {
        title: make_font(22, 600)?,
        subtitle: make_font(10, 400)?,
        section: make_font(10, 600)?,
        caption: make_font(9, 600)?,
        value: make_font(22, 700)?,
    })
}

/* ------------------------------------------------------------------------- */
/* UI                                                                        */
/* ------------------------------------------------------------------------- */

struct Ui {
    title: nwg::Label,
    subtitle: nwg::Label,
    /// Physical-pixel rectangle of the header separator, painted in `WM_PAINT`.
    rule_rect: Rc<Cell<(i32, i32, i32, i32)>>,
    folder_label: nwg::Label,
    folder_input: nwg::TextInput,
    choose_button: nwg::Button,
    recursive_check: nwg::CheckBox,
    auto_open_check: nwg::CheckBox,
    scan_button: nwg::Button,
    cancel_button: nwg::Button,
    progress_label: nwg::Label,
    progress: nwg::ProgressBar,
    pages_caption: nwg::Label,
    pages_value: nwg::Label,
    files_caption: nwg::Label,
    files_value: nwg::Label,
    errors_caption: nwg::Label,
    errors_value: nwg::Label,
    size_caption: nwg::Label,
    size_value: nwg::Label,
    a4_caption: nwg::Label,
    a4_value: nwg::Label,
    results_title: nwg::Label,
    results_hint: nwg::Label,
    search_input: nwg::TextInput,
    errors_only_check: nwg::CheckBox,
    contrast_check: nwg::CheckBox,
    collapse_button: nwg::Button,
    compare_button: nwg::Button,
    insight_button: nwg::Button,
    detail_caption: nwg::Label,
    detail_value: nwg::Label,
    detail_path: nwg::Label,
    /// Compact "what is it about" line shown under the path for a single
    /// selected file. Filled asynchronously by the insight worker.
    detail_about: nwg::Label,
    list: nwg::ListView,
    status_label: nwg::Label,
    open_button: nwg::Button,
    html_button: nwg::Button,
    csv_button: nwg::Button,
    notice: nwg::Notice,
    window: nwg::Window,
    /// Application icon (embedded from `assets/app.ico`). Kept alive for
    /// the whole lifetime of the window; dropping it would destroy the icon.
    _icon: Option<nwg::Icon>,
}

/// Restored window size in logical pixels, limited to the primary monitor so
/// a window saved on a larger display cannot open partly off-screen.
fn initial_window_size(settings: &Settings) -> (i32, i32) {
    let scale = nwg::scale_factor().max(1.0);
    let screen_width = (unsafe { GetSystemMetrics(SM_CXSCREEN) } as f64 / scale).round() as i32;
    let screen_height = (unsafe { GetSystemMetrics(SM_CYSCREEN) } as f64 / scale).round() as i32;
    let max_width = (screen_width - 80).max(MIN_WINDOW_WIDTH);
    let max_height = (screen_height - 120).max(MIN_WINDOW_HEIGHT);

    (
        settings.window_width.clamp(MIN_WINDOW_WIDTH, max_width),
        settings.window_height.clamp(MIN_WINDOW_HEIGHT, max_height),
    )
}

fn build_ui(fonts: &Fonts, settings: &Settings) -> Result<Ui, String> {
    let window_title = format!("{WINDOW_TITLE} v{VERSION}");
    let (start_width, start_height) = initial_window_size(settings);
    let mut window = nwg::Window::default();
    nwg::Window::builder()
        .title(&window_title)
        .size((start_width, start_height))
        .center(true)
        .accept_files(true)
        .build(&mut window)
        .map_err(|err| format!("Không tạo được cửa sổ: {err}"))?;

    // The window builder passes its size straight to CreateWindowEx without
    // scaling, unlike every other control. Reapply it through set_size so the
    // window grows with the display scale factor instead of clipping.
    window.set_size(start_width as u32, start_height as u32);

    let mut title = nwg::Label::default();
    nwg::Label::builder()
        .text("PDF Tool")
        .position((MARGIN, 12))
        .size((520, 36))
        .font(Some(&fonts.title))
        .parent(&window)
        .build(&mut title)
        .map_err(|err| format!("Không tạo được tiêu đề: {err}"))?;

    let mut subtitle = nwg::Label::default();
    nwg::Label::builder()
        .text("Đếm số trang PDF trong một thư mục và xuất báo cáo chi tiết.")
        .position((MARGIN + 2, 49))
        .size((760, 20))
        .font(Some(&fonts.subtitle))
        .parent(&window)
        .build(&mut subtitle)
        .map_err(|err| format!("Không tạo được mô tả: {err}"))?;

    let mut folder_label = nwg::Label::default();
    nwg::Label::builder()
        .text("Thư mục cần quét")
        .position((MARGIN, 93))
        .size((300, 18))
        .font(Some(&fonts.section))
        .parent(&window)
        .build(&mut folder_label)
        .map_err(|err| format!("Không tạo được nhãn thư mục: {err}"))?;

    let mut folder_input = nwg::TextInput::default();
    nwg::TextInput::builder()
        .text("")
        .placeholder_text(Some("Chưa chọn thư mục nào"))
        .readonly(true)
        .position((MARGIN, 112))
        .size((840, 30))
        .parent(&window)
        .build(&mut folder_input)
        .map_err(|err| format!("Không tạo được ô đường dẫn: {err}"))?;

    let mut choose_button = nwg::Button::default();
    nwg::Button::builder()
        .text("Chọn thư mục…")
        .position((870, 111))
        .size((200, 32))
        .parent(&window)
        .build(&mut choose_button)
        .map_err(|err| format!("Không tạo được nút chọn thư mục: {err}"))?;

    let check_state = |enabled: bool| {
        if enabled {
            nwg::CheckBoxState::Checked
        } else {
            nwg::CheckBoxState::Unchecked
        }
    };

    let mut recursive_check = nwg::CheckBox::default();
    nwg::CheckBox::builder()
        .text("Bao gồm tất cả thư mục con")
        .check_state(check_state(settings.recursive))
        .position((MARGIN, 155))
        .size((280, 24))
        .parent(&window)
        .build(&mut recursive_check)
        .map_err(|err| format!("Không tạo được tuỳ chọn quét: {err}"))?;

    let mut auto_open_check = nwg::CheckBox::default();
    nwg::CheckBox::builder()
        .text("Tự mở báo cáo HTML sau khi xuất")
        .check_state(check_state(settings.open_report_after_export))
        .position((330, 155))
        .size((390, 24))
        .parent(&window)
        .build(&mut auto_open_check)
        .map_err(|err| format!("Không tạo được tuỳ chọn mở báo cáo: {err}"))?;

    let mut scan_button = nwg::Button::default();
    nwg::Button::builder()
        .text("Bắt đầu đếm")
        .position((818, 151))
        .size((140, 34))
        .parent(&window)
        .build(&mut scan_button)
        .map_err(|err| format!("Không tạo được nút bắt đầu: {err}"))?;

    let mut cancel_button = nwg::Button::default();
    nwg::Button::builder()
        .text("Hủy")
        .position((966, 151))
        .size((90, 34))
        .parent(&window)
        .build(&mut cancel_button)
        .map_err(|err| format!("Không tạo được nút hủy: {err}"))?;
    cancel_button.set_enabled(false);

    let mut progress_label = nwg::Label::default();
    nwg::Label::builder()
        .text("Sẵn sàng. Hãy chọn một thư mục để bắt đầu.")
        .position((MARGIN, 193))
        .size((1000, 18))
        .parent(&window)
        .build(&mut progress_label)
        .map_err(|err| format!("Không tạo được dòng trạng thái quét: {err}"))?;

    let mut progress = nwg::ProgressBar::default();
    nwg::ProgressBar::builder()
        .range(0..1)
        .position((MARGIN, 215))
        .size((1060, 10))
        .parent(&window)
        .build(&mut progress)
        .map_err(|err| format!("Không tạo được thanh tiến trình: {err}"))?;

    let mut pages_caption = nwg::Label::default();
    nwg::Label::builder()
        .text("TỔNG SỐ TRANG")
        .position((MARGIN, 240))
        .size((220, 16))
        .font(Some(&fonts.caption))
        .parent(&window)
        .build(&mut pages_caption)
        .map_err(|err| format!("Không tạo được nhãn tổng số trang: {err}"))?;

    let mut pages_value = nwg::Label::default();
    nwg::Label::builder()
        .text("0")
        .position((MARGIN, 256))
        .size((220, 30))
        .font(Some(&fonts.value))
        .parent(&window)
        .build(&mut pages_value)
        .map_err(|err| format!("Không tạo được giá trị tổng số trang: {err}"))?;

    let mut files_caption = nwg::Label::default();
    nwg::Label::builder()
        .text("SỐ TỆP PDF")
        .position((MARGIN + 264, 240))
        .size((220, 16))
        .font(Some(&fonts.caption))
        .parent(&window)
        .build(&mut files_caption)
        .map_err(|err| format!("Không tạo được nhãn số tệp: {err}"))?;

    let mut files_value = nwg::Label::default();
    nwg::Label::builder()
        .text("0")
        .position((MARGIN + 264, 256))
        .size((220, 30))
        .font(Some(&fonts.value))
        .parent(&window)
        .build(&mut files_value)
        .map_err(|err| format!("Không tạo được giá trị số tệp: {err}"))?;

    let mut errors_caption = nwg::Label::default();
    nwg::Label::builder()
        .text("TỆP LỖI")
        .position((MARGIN + 528, 240))
        .size((220, 16))
        .font(Some(&fonts.caption))
        .parent(&window)
        .build(&mut errors_caption)
        .map_err(|err| format!("Không tạo được nhãn tệp lỗi: {err}"))?;

    let mut errors_value = nwg::Label::default();
    nwg::Label::builder()
        .text("0")
        .position((MARGIN + 528, 256))
        .size((220, 30))
        .font(Some(&fonts.value))
        .parent(&window)
        .build(&mut errors_value)
        .map_err(|err| format!("Không tạo được giá trị tệp lỗi: {err}"))?;

    let mut size_caption = nwg::Label::default();
    nwg::Label::builder()
        .text("TỔNG DUNG LƯỢNG")
        .position((MARGIN + 792, 240))
        .size((268, 16))
        .font(Some(&fonts.caption))
        .parent(&window)
        .build(&mut size_caption)
        .map_err(|err| format!("Không tạo được nhãn dung lượng: {err}"))?;

    let mut size_value = nwg::Label::default();
    nwg::Label::builder()
        .text("0 B")
        .position((MARGIN + 792, 256))
        .size((268, 30))
        .font(Some(&fonts.value))
        .parent(&window)
        .build(&mut size_value)
        .map_err(|err| format!("Không tạo được giá trị dung lượng: {err}"))?;

    let mut a4_caption = nwg::Label::default();
    nwg::Label::builder()
        .text("TRANG A4 QUY ĐỔI")
        .position((MARGIN, 240))
        .size((220, 16))
        .font(Some(&fonts.caption))
        .parent(&window)
        .build(&mut a4_caption)
        .map_err(|err| format!("Không tạo được nhãn trang A4: {err}"))?;

    let mut a4_value = nwg::Label::default();
    nwg::Label::builder()
        .text("0")
        .position((MARGIN, 256))
        .size((220, 30))
        .font(Some(&fonts.value))
        .parent(&window)
        .build(&mut a4_value)
        .map_err(|err| format!("Không tạo được giá trị trang A4: {err}"))?;

    let mut results_title = nwg::Label::default();
    nwg::Label::builder()
        .text("Kết quả chi tiết")
        .position((MARGIN, 292))
        .size((300, 20))
        .font(Some(&fonts.section))
        .parent(&window)
        .build(&mut results_title)
        .map_err(|err| format!("Không tạo được tiêu đề kết quả: {err}"))?;

    let mut results_hint = nwg::Label::default();
    nwg::Label::builder()
        .text("Chưa quét")
        .h_align(nwg::HTextAlign::Right)
        .position((700, 292))
        .size((380, 20))
        .font(Some(&fonts.subtitle))
        .parent(&window)
        .build(&mut results_hint)
        .map_err(|err| format!("Không tạo được dòng tóm tắt kết quả: {err}"))?;

    let mut search_input = nwg::TextInput::default();
    nwg::TextInput::builder()
        .text("")
        .placeholder_text(Some("Tìm theo tên tệp hoặc thư mục…"))
        .position((MARGIN, 318))
        .size((420, 26))
        .parent(&window)
        .build(&mut search_input)
        .map_err(|err| format!("Không tạo được ô tìm kiếm: {err}"))?;

    let mut errors_only_check = nwg::CheckBox::default();
    nwg::CheckBox::builder()
        .text("Chỉ hiện tệp lỗi")
        .check_state(nwg::CheckBoxState::Unchecked)
        .position((450, 319))
        .size((180, 24))
        .parent(&window)
        .build(&mut errors_only_check)
        .map_err(|err| format!("Không tạo được tuỳ chọn lọc lỗi: {err}"))?;

    let mut compare_button = nwg::Button::default();
    nwg::Button::builder()
        .text("So sánh với lần trước…")
        .position((870, 316))
        .size((200, 30))
        .parent(&window)
        .build(&mut compare_button)
        .map_err(|err| format!("Không tạo được nút so sánh: {err}"))?;
    compare_button.set_enabled(false);

    let mut insight_button = nwg::Button::default();
    nwg::Button::builder()
        .text("Thông tin PDF")
        .position((1080, 316))
        .size((120, 30))
        .parent(&window)
        .build(&mut insight_button)
        .map_err(|err| format!("Không tạo được nút thông tin: {err}"))?;
    insight_button.set_enabled(false);

    let mut collapse_button = nwg::Button::default();
    nwg::Button::builder()
        .text("Thu gọn hết")
        .position((660, 316))
        .size((130, 30))
        .parent(&window)
        .build(&mut collapse_button)
        .map_err(|err| format!("Không tạo được nút thu gọn: {err}"))?;
    collapse_button.set_enabled(false);

    let mut contrast_check = nwg::CheckBox::default();
    nwg::CheckBox::builder()
        .text("Chữ tương phản cao")
        .check_state(check_state(settings.high_contrast))
        .position((640, 319))
        .size((220, 24))
        .parent(&window)
        .build(&mut contrast_check)
        .map_err(|err| format!("Không tạo được tuỳ chọn tương phản: {err}"))?;

    let mut list = nwg::ListView::default();
    nwg::ListView::builder()
        .list_style(nwg::ListViewStyle::Detailed)
        .ex_flags(nwg::ListViewExFlags::FULL_ROW_SELECT | nwg::ListViewExFlags::GRID)
        .position((MARGIN, LIST_TOP))
        .size((1060, 288))
        .parent(&window)
        .build(&mut list)
        .map_err(|err| format!("Không tạo được bảng kết quả: {err}"))?;

    list.set_headers_enabled(true);
    insert_columns(&list);
    if let Some(list_handle) = list.handle.hwnd() {
        enable_group_view(list_handle);
    }

    let mut status_label = nwg::Label::default();
    nwg::Label::builder()
        .text("Chọn thư mục, sau đó nhấn “Bắt đầu đếm”.")
        .position((MARGIN, 619))
        .size((640, 20))
        .font(Some(&fonts.subtitle))
        .parent(&window)
        .build(&mut status_label)
        .map_err(|err| format!("Không tạo được dòng trạng thái: {err}"))?;

    let mut open_button = nwg::Button::default();
    nwg::Button::builder()
        .text("Mở thư mục")
        .position((649, 615))
        .size((120, 34))
        .parent(&window)
        .build(&mut open_button)
        .map_err(|err| format!("Không tạo được nút mở thư mục: {err}"))?;
    open_button.set_enabled(false);

    let mut html_button = nwg::Button::default();
    nwg::Button::builder()
        .text("Xuất HTML")
        .position((777, 615))
        .size((165, 34))
        .parent(&window)
        .build(&mut html_button)
        .map_err(|err| format!("Không tạo được nút xuất HTML: {err}"))?;
    html_button.set_enabled(false);

    let mut csv_button = nwg::Button::default();
    nwg::Button::builder()
        .text("Xuất CSV")
        .position((950, 615))
        .size((110, 34))
        .parent(&window)
        .build(&mut csv_button)
        .map_err(|err| format!("Không tạo được nút xuất CSV: {err}"))?;
    csv_button.set_enabled(false);

    let mut notice = nwg::Notice::default();
    nwg::Notice::builder()
        .parent(&window)
        .build(&mut notice)
        .map_err(|err| format!("Không tạo được bộ nhận thông báo: {err}"))?;

    let mut detail_caption = nwg::Label::default();
    nwg::Label::builder()
        .text("CHI TIẾT MỤC ĐANG CHỌN")
        .position((MARGIN, 600))
        .size((320, 16))
        .font(Some(&fonts.caption))
        .parent(&window)
        .build(&mut detail_caption)
        .map_err(|err| format!("Không tạo được nhãn chi tiết: {err}"))?;

    let mut detail_value = nwg::Label::default();
    nwg::Label::builder()
        .text("—")
        .position((MARGIN, 616))
        .size((640, 20))
        .font(Some(&fonts.section))
        .parent(&window)
        .build(&mut detail_value)
        .map_err(|err| format!("Không tạo được dòng chi tiết: {err}"))?;

    let mut detail_path = nwg::Label::default();
    nwg::Label::builder()
        .text("Nhấn vào một hàng (giữ Ctrl để chọn nhiều hàng) để xem chi tiết tại đây.")
        .position((MARGIN, 636))
        .size((640, 16))
        .font(Some(&fonts.subtitle))
        .parent(&window)
        .build(&mut detail_path)
        .map_err(|err| format!("Không tạo được dòng đường dẫn chi tiết: {err}"))?;

    let mut detail_about = nwg::Label::default();
    nwg::Label::builder()
        .text("")
        .position((MARGIN, 656))
        .size((640, 16))
        .font(Some(&fonts.subtitle))
        .parent(&window)
        .build(&mut detail_about)
        .map_err(|err| format!("Không tạo được dòng tóm tắt chi tiết: {err}"))?;

    // Embedded icon for the title bar and the taskbar. Failures are
    // non-fatal: the window simply keeps the default system icon.
    let app_icon = match nwg::Icon::from_bin(include_bytes!("../assets/app.ico")) {
        Ok(icon) => {
            window.set_icon(Some(&icon));
            Some(icon)
        }
        Err(err) => {
            eprintln!("Không tải được biểu tượng ứng dụng: {err}");
            None
        }
    };

    let ui = Ui {
        title,
        subtitle,
        rule_rect: Rc::new(Cell::new((0, 0, 0, 0))),
        folder_label,
        folder_input,
        choose_button,
        recursive_check,
        auto_open_check,
        scan_button,
        cancel_button,
        progress_label,
        progress,
        pages_caption,
        pages_value,
        files_caption,
        files_value,
        errors_caption,
        errors_value,
        size_caption,
        size_value,
        a4_caption,
        a4_value,
        results_title,
        results_hint,
        search_input,
        errors_only_check,
        contrast_check,
        collapse_button,
        compare_button,
        insight_button,
        detail_caption,
        detail_value,
        detail_path,
        detail_about,
        list,
        status_label,
        open_button,
        html_button,
        csv_button,
        notice,
        window,
        _icon: app_icon,
    };

    let (width, height) = ui.window.size();
    layout(&ui, width as i32, height as i32);

    Ok(ui)
}

fn insert_columns(list: &nwg::ListView) {
    let columns = [
        ("STT", COL_STT, nwg::ListViewColumnFlags::RIGHT),
        ("Thư mục", COL_FOLDER, nwg::ListViewColumnFlags::LEFT),
        ("Tệp PDF", 350, nwg::ListViewColumnFlags::LEFT),
        ("Số trang", COL_PAGES, nwg::ListViewColumnFlags::RIGHT),
        ("Dung lượng", COL_SIZE, nwg::ListViewColumnFlags::RIGHT),
        ("Khổ trang", COL_PAGESIZE, nwg::ListViewColumnFlags::LEFT),
        ("A4", COL_A4, nwg::ListViewColumnFlags::RIGHT),
        ("Sửa đổi", COL_MODIFIED, nwg::ListViewColumnFlags::LEFT),
        ("Trạng thái", COL_STATUS, nwg::ListViewColumnFlags::LEFT),
    ];

    for (index, (text, width, fmt)) in columns.iter().enumerate() {
        list.insert_column(nwg::InsertListViewColumn {
            index: Some(index as i32),
            fmt: Some(*fmt),
            width: Some(*width),
            text: Some((*text).to_string()),
        });
    }
}

fn layout(ui: &Ui, width: i32, height: i32) {
    let width = width.max(900);
    let height = height.max(560);
    let full_width = width - MARGIN * 2;
    let list_height = (height - LIST_TOP - LIST_BOTTOM_SPACE).max(120);

    let scale = nwg::scale_factor();
    let scaled_px = |value: i32| (value as f64 * scale).round() as i32;

    ui.title.set_size(full_width as u32, 36);
    ui.subtitle.set_size(full_width as u32, 20);
    ui.folder_label.set_size(320.min(full_width) as u32, 18);
    ui.results_title.set_size(320.min(full_width) as u32, 20);

    // The separator is painted by the window itself (see `WM_PAINT` in
    // `install_window_hooks`). A 1px-tall label would be vertically expanded by
    // NWG's label alignment hook, which showed up as a thick band when the
    // window was maximized.
    let rule_top = scaled_px(RULE_Y);
    ui.rule_rect.set((
        scaled_px(MARGIN),
        rule_top,
        scaled_px(MARGIN + full_width),
        rule_top + scaled_px(1).max(1),
    ));
    ui.window.invalidate();

    let choose_width = 200;
    let input_width = (full_width - choose_width - 8).max(260);
    ui.folder_input.set_size(input_width as u32, 30);
    ui.choose_button.set_position(MARGIN + input_width + 8, 111);
    ui.choose_button.set_size(choose_width as u32, 32);

    let scan_x = width - MARGIN - 90 - 8 - 140;
    ui.scan_button.set_position(scan_x, 151);
    ui.cancel_button.set_position(width - MARGIN - 90, 151);

    ui.progress_label.set_size(full_width as u32, 18);
    ui.progress.set_size(full_width as u32, 10);

    let gap = 14;
    let column_width = ((full_width - gap * 4) / 5).max(120);
    let summary_x = [
        MARGIN,
        MARGIN + column_width + gap,
        MARGIN + (column_width + gap) * 2,
        MARGIN + (column_width + gap) * 3,
        MARGIN + (column_width + gap) * 4,
    ];
    let captions = [
        &ui.pages_caption,
        &ui.files_caption,
        &ui.errors_caption,
        &ui.size_caption,
        &ui.a4_caption,
    ];
    let values = [
        &ui.pages_value,
        &ui.files_value,
        &ui.errors_value,
        &ui.size_value,
        &ui.a4_value,
    ];
    for index in 0..5 {
        captions[index].set_position(summary_x[index], 240);
        captions[index].set_size(column_width as u32, 16);
        values[index].set_position(summary_x[index], 256);
        values[index].set_size(column_width as u32, 30);
    }

    ui.search_input.set_position(MARGIN, 318);
    ui.search_input
        .set_size((full_width - 750).max(220) as u32, 26);
    let filter_x = MARGIN + (full_width - 750).max(220) + 10;
    ui.errors_only_check.set_position(filter_x, 319);
    ui.errors_only_check.set_size(170, 24);
    ui.contrast_check.set_position(filter_x + 180, 319);
    ui.contrast_check.set_size(210, 24);
    ui.collapse_button.set_position(width - MARGIN - 480, 316);
    ui.collapse_button.set_size(130, 30);
    ui.compare_button.set_position(width - MARGIN - 340, 316);
    ui.compare_button.set_size(200, 30);
    ui.insight_button.set_position(width - MARGIN - 130, 316);
    ui.insight_button.set_size(130, 30);

    ui.results_hint.set_position(width - MARGIN - 380, 292);
    ui.results_hint.set_size(380, 20);

    ui.list.set_size(full_width as u32, list_height as u32);
    let fixed_columns = COL_STT
        + COL_FOLDER
        + COL_PAGES
        + COL_SIZE
        + COL_PAGESIZE
        + COL_A4
        + COL_MODIFIED
        + COL_STATUS;
    let file_width = (full_width - fixed_columns - 24).max(140);
    let scaled = |value: i32| scaled_px(value) as isize;
    ui.list.set_column_width(0, scaled(COL_STT));
    ui.list.set_column_width(1, scaled(COL_FOLDER));
    ui.list.set_column_width(2, scaled(file_width));
    ui.list.set_column_width(3, scaled(COL_PAGES));
    ui.list.set_column_width(4, scaled(COL_SIZE));
    ui.list.set_column_width(5, scaled(COL_PAGESIZE));
    ui.list.set_column_width(6, scaled(COL_A4));
    ui.list.set_column_width(7, scaled(COL_MODIFIED));
    ui.list.set_column_width(8, scaled(COL_STATUS));

    let bottom_y = height - 65;
    let buttons_x = width - MARGIN - BOTTOM_BUTTONS_WIDTH;
    ui.status_label.set_position(MARGIN, bottom_y + 4);
    ui.status_label
        .set_size((buttons_x - MARGIN - 12).max(120) as u32, 20);

    // Selection details panel sits right above the bottom bar so the
    // selected file or folder totals are always visible.
    let detail_width = (buttons_x - MARGIN - 12).max(200) as u32;
    ui.detail_caption.set_position(MARGIN, bottom_y - 76);
    ui.detail_caption.set_size(detail_width, 14);
    ui.detail_value.set_position(MARGIN, bottom_y - 62);
    ui.detail_value.set_size(detail_width, 22);
    ui.detail_path.set_position(MARGIN, bottom_y - 40);
    ui.detail_path.set_size(detail_width, 16);
    ui.detail_about.set_position(MARGIN, bottom_y - 22);
    ui.detail_about.set_size(detail_width, 16);

    ui.open_button.set_position(buttons_x, bottom_y);
    ui.html_button.set_position(buttons_x + 128, bottom_y);
    ui.csv_button.set_position(buttons_x + 301, bottom_y);
}

/* ------------------------------------------------------------------------- */
/* Application state and worker messages                                     */
/* ------------------------------------------------------------------------- */

struct AppState {
    folder: Option<PathBuf>,
    scanning: bool,
    scan_id: u64,
    cancel: Option<Arc<AtomicBool>>,
    worker: Option<JoinHandle<()>>,
    sender: Sender<WorkerMessage>,
    row_styles: Rc<RefCell<Vec<RowStyle>>>,
    /// File path of each inserted row, used by double-click and the context menu.
    row_paths: Rc<RefCell<Vec<PathBuf>>>,
    /// File report of each inserted row in display order. Backs the
    /// selection details panel and multi-select totals.
    row_files: Rc<RefCell<Vec<FileReport>>>,
    last_report: Option<ScanReport>,
    /// Report of the previous finished scan, used by the compare button.
    previous_report: Option<ScanReport>,
    /// Column currently used for sorting (`None` = scan order). Column 0
    /// resets to the original order.
    sort_column: Option<usize>,
    sort_ascending: bool,
    filter_text: String,
    errors_only: bool,
    high_contrast: bool,
    /// Shared with the raw custom-draw hook so toggling contrast repaints
    /// immediately without rebuilding the row list.
    contrast_cell: Rc<Cell<bool>>,
    /// Folder keys the user collapsed. Survives filtering and sorting until
    /// the next scan.
    collapsed_groups: std::collections::HashSet<String>,
    /// `(folder key, group id)` of the groups currently shown, used by the
    /// collapse/expand-all button.
    visible_groups: Vec<(String, i32)>,
    /// Whether every visible group is currently collapsed.
    all_collapsed: bool,
    progress_total: usize,
    progress_done: usize,
    live_pages: u64,
    live_a4: f64,
    live_size: u64,
    live_ok: usize,
    live_err: usize,
    /// Last restored (non-maximized) client size in logical pixels.
    normal_width: i32,
    normal_height: i32,
    maximized: bool,
    /// Compact inline insights, keyed by file path. Filled on demand so
    /// revisiting a file is instant.
    insight_cache: std::collections::HashMap<PathBuf, Rc<DocumentInsight>>,
    /// Request generation: bumped on every selection change so late
    /// background results for an older selection are ignored.
    insight_gen: u64,
    /// File the pending insight request belongs to, if any.
    insight_path: Option<PathBuf>,
    /// Job queue of the single background insight worker (spawned lazily).
    insight_tx: Option<Sender<InsightRequest>>,
    /// Finished insight reads, drained on `Event::OnNotice`.
    insight_rx: Option<Rc<RefCell<Receiver<InsightDone>>>>,
}

impl AppState {
    fn new(sender: Sender<WorkerMessage>, settings: &Settings) -> Self {
        let (normal_width, normal_height) = initial_window_size(settings);
        Self {
            folder: None,
            scanning: false,
            scan_id: 0,
            cancel: None,
            worker: None,
            sender,
            row_styles: Rc::new(RefCell::new(Vec::new())),
            row_paths: Rc::new(RefCell::new(Vec::new())),
            row_files: Rc::new(RefCell::new(Vec::new())),
            last_report: None,
            previous_report: None,
            sort_column: None,
            sort_ascending: true,
            filter_text: String::new(),
            errors_only: false,
            high_contrast: settings.high_contrast,
            contrast_cell: Rc::new(Cell::new(settings.high_contrast)),
            collapsed_groups: std::collections::HashSet::new(),
            visible_groups: Vec::new(),
            all_collapsed: false,
            progress_total: 0,
            progress_done: 0,
            live_pages: 0,
            live_a4: 0.0,
            live_size: 0,
            live_ok: 0,
            live_err: 0,
            normal_width,
            normal_height,
            maximized: settings.maximized,
            insight_cache: std::collections::HashMap::new(),
            insight_gen: 0,
            insight_path: None,
            insight_tx: None,
            insight_rx: None,
        }
    }
}

/// A background insight job: `(request generation, file to read)`.
type InsightRequest = (u64, PathBuf);
/// A finished insight read: `(request generation, file, outcome)`.
type InsightDone = (u64, PathBuf, Result<DocumentInsight, String>);

enum WorkerMessage {
    Update { scan_id: u64, update: ScanUpdate },
    Finished { scan_id: u64, report: ScanReport },
    Failed { scan_id: u64, error: String },
}

/* ------------------------------------------------------------------------- */
/* Event handling                                                            */
/* ------------------------------------------------------------------------- */

fn handle_event(
    evt: Event,
    evt_data: EventData,
    handle: nwg::ControlHandle,
    ui: &Ui,
    state: &Rc<RefCell<AppState>>,
    receiver: &Receiver<WorkerMessage>,
) {
    match evt {
        // Regular drag-resizing and restoring a maximized window. The size is
        // remembered so the next session reopens with the same restored size.
        Event::OnResize if handle == ui.window.handle => {
            let (width, height) = ui.window.size();
            {
                let mut state = state.borrow_mut();
                state.normal_width = width as i32;
                state.normal_height = height as i32;
                state.maximized = false;
            }
            layout(ui, width as i32, height as i32);
        }
        // NWG reports maximizing as OnWindowMaximize rather than OnResize, so
        // both must relayout the window or maximizing leaves the controls at
        // their previous, smaller size.
        Event::OnWindowMaximize if handle == ui.window.handle => {
            state.borrow_mut().maximized = true;
            let (width, height) = ui.window.size();
            layout(ui, width as i32, height as i32);
        }
        Event::OnMinMaxInfo if handle == ui.window.handle => {
            if let EventData::OnMinMaxInfo(info) = &evt_data {
                info.set_min_size(MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT);
            }
        }
        Event::OnFileDrop if handle == ui.window.handle => {
            if let EventData::OnFileDrop(dropped) = &evt_data {
                handle_file_drop(ui, state, &dropped.files());
            }
        }
        Event::OnNotice => {
            drain_messages(ui, state, receiver);
            drain_insight(ui, state);
        }
        Event::OnButtonClick => {
            if handle == ui.choose_button.handle {
                choose_folder(ui, state);
            } else if handle == ui.scan_button.handle {
                start_scan(ui, state);
            } else if handle == ui.cancel_button.handle {
                cancel_scan(ui, state);
            } else if handle == ui.html_button.handle {
                export_report(ui, state, ReportKind::Html);
            } else if handle == ui.csv_button.handle {
                export_report(ui, state, ReportKind::Csv);
            } else if handle == ui.open_button.handle {
                open_folder(ui, state);
            } else if handle == ui.collapse_button.handle {
                toggle_collapse_all(ui, state);
            } else if handle == ui.compare_button.handle {
                compare_with_previous(ui, state);
            } else if handle == ui.insight_button.handle {
                open_insight_for_selection(ui, state);
            } else if handle == ui.errors_only_check.handle {
                let checked = ui.errors_only_check.check_state() == nwg::CheckBoxState::Checked;
                state.borrow_mut().errors_only = checked;
                refresh_list(ui, state);
            } else if handle == ui.contrast_check.handle {
                let checked = ui.contrast_check.check_state() == nwg::CheckBoxState::Checked;
                {
                    let mut state = state.borrow_mut();
                    state.high_contrast = checked;
                    state.contrast_cell.set(checked);
                }
                ui.list.invalidate();
            }
        }
        Event::OnTextInput if handle == ui.search_input.handle => {
            state.borrow_mut().filter_text = ui.search_input.text().trim().to_lowercase();
            refresh_list(ui, state);
        }
        Event::OnListViewColumnClick if handle == ui.list.handle => {
            if let EventData::OnListViewItemIndex { column_index, .. } = &evt_data {
                sort_by_column(ui, state, *column_index);
            }
        }
        Event::OnListViewItemChanged if handle == ui.list.handle => {
            update_detail_panel(ui, state);
        }
        Event::OnListViewClick if handle == ui.list.handle => {
            update_detail_panel(ui, state);
        }
        Event::OnWindowClose if handle == ui.window.handle => {
            let state = state.borrow();
            if let Some(cancel) = &state.cancel {
                cancel.store(true, Ordering::Relaxed);
            }

            let settings = Settings {
                last_folder: state.folder.clone(),
                recursive: ui.recursive_check.check_state() == nwg::CheckBoxState::Checked,
                window_width: state.normal_width,
                window_height: state.normal_height,
                maximized: state.maximized,
                open_report_after_export: ui.auto_open_check.check_state()
                    == nwg::CheckBoxState::Checked,
                high_contrast: ui.contrast_check.check_state() == nwg::CheckBoxState::Checked,
            };
            if let Err(err) = settings::save(&settings) {
                eprintln!("Không lưu được thiết lập: {err}");
            }
        }
        _ => {}
    }
}

/// Dropping a folder (or a PDF inside one) selects it and starts scanning.
fn handle_file_drop(ui: &Ui, state: &Rc<RefCell<AppState>>, dropped: &[String]) {
    if state.borrow().scanning {
        ui.status_label
            .set_text("Đang quét – hãy chờ hoàn tất trước khi thả thư mục mới.");
        return;
    }

    let mut folder = None;
    for item in dropped {
        let path = PathBuf::from(item);
        if path.is_dir() {
            folder = Some(path);
            break;
        }
        if path.is_file() {
            if let Some(parent) = path.parent().filter(|parent| parent.is_dir()) {
                folder = Some(parent.to_path_buf());
                break;
            }
        }
    }

    let Some(folder) = folder else {
        ui.status_label
            .set_text("Không tìm thấy thư mục hợp lệ trong nội dung vừa thả.");
        return;
    };

    select_folder(ui, state, folder);
    start_scan(ui, state);
}

/* ------------------------------------------------------------------------- */
/* Folder selection and scanning                                             */
/* ------------------------------------------------------------------------- */

fn choose_folder(ui: &Ui, state: &Rc<RefCell<AppState>>) {
    if state.borrow().scanning {
        return;
    }

    let default_folder = state
        .borrow()
        .folder
        .as_ref()
        .filter(|folder| folder.is_dir())
        .map(|folder| folder.display().to_string());

    let mut builder = nwg::FileDialog::builder()
        .title("Chọn thư mục chứa các tệp PDF")
        .action(nwg::FileDialogAction::OpenDirectory);
    if let Some(folder) = default_folder {
        builder = builder.default_folder(folder);
    }

    let mut dialog = nwg::FileDialog::default();
    if let Err(err) = builder.build(&mut dialog) {
        nwg::modal_error_message(
            ui.window.handle,
            "PDF Tool",
            &format!("Không tạo được hộp thoại chọn thư mục: {err}"),
        );
        return;
    }

    if !dialog.run(Some(ui.window.handle)) {
        return;
    }

    let selected = match dialog.get_selected_item() {
        Ok(path) => PathBuf::from(path),
        Err(err) => {
            nwg::modal_error_message(
                ui.window.handle,
                "PDF Tool",
                &format!("Không đọc được thư mục đã chọn: {err}"),
            );
            return;
        }
    };

    if !selected.is_dir() {
        nwg::modal_error_message(
            ui.window.handle,
            "PDF Tool",
            "Đường dẫn đã chọn không phải là thư mục.",
        );
        return;
    }

    select_folder(ui, state, selected);
}

fn select_folder(ui: &Ui, state: &Rc<RefCell<AppState>>, selected: PathBuf) {
    let display = selected.display().to_string();
    ui.folder_input.set_text(&display);
    ui.window
        .set_text(&format!("PDF Tool – {}", folder_display_name(&selected)));

    clear_rows(ui, state);

    clear_summary(ui);
    ui.results_hint.set_text("Chưa quét");
    ui.progress.set_range(0..1);
    ui.progress.set_pos(0);
    ui.progress.set_state(nwg::ProgressBarState::Normal);
    ui.progress_label.set_text("Sẵn sàng quét thư mục đã chọn.");
    ui.status_label
        .set_text("Nhấn “Bắt đầu đếm” để quét thư mục này.");

    ui.html_button.set_enabled(false);
    ui.csv_button.set_enabled(false);
    ui.open_button.set_enabled(true);

    let mut state = state.borrow_mut();
    state.folder = Some(selected);
    state.last_report = None;
    reset_live_counters(&mut state);
    state.progress_total = 0;
    state.progress_done = 0;
    reset_filter_sort(&mut state);
    drop(state);
    ui.search_input.set_text("");
    ui.errors_only_check
        .set_check_state(nwg::CheckBoxState::Unchecked);
    ui.collapse_button.set_text("Thu gọn hết");
    ui.collapse_button.set_enabled(false);
}

fn start_scan(ui: &Ui, state: &Rc<RefCell<AppState>>) {
    let (folder, already_scanning, sender) = {
        let state = state.borrow();
        (state.folder.clone(), state.scanning, state.sender.clone())
    };

    if already_scanning {
        return;
    }

    let folder = match folder {
        Some(folder) if folder.is_dir() => folder,
        Some(_) => {
            nwg::modal_error_message(
                ui.window.handle,
                "PDF Tool",
                "Thư mục đã chọn không còn tồn tại. Vui lòng chọn lại.",
            );
            return;
        }
        None => {
            nwg::modal_info_message(
                ui.window.handle,
                "PDF Tool",
                "Vui lòng chọn một thư mục chứa tệp PDF trước khi bắt đầu.",
            );
            return;
        }
    };

    let recursive = ui.recursive_check.check_state() == nwg::CheckBoxState::Checked;
    let cancel = Arc::new(AtomicBool::new(false));

    clear_rows(ui, state);
    clear_summary(ui);

    ui.results_hint.set_text("Đang quét…");
    ui.progress.set_range(0..1);
    ui.progress.set_pos(0);
    ui.progress.set_state(nwg::ProgressBarState::Normal);
    ui.progress_label.set_text("Đang tìm các tệp PDF…");
    ui.status_label.set_text("Đang quét thư mục…");
    set_scanning_ui(ui, true);

    let scan_id = {
        let mut state = state.borrow_mut();
        state.scan_id += 1;
        state.scanning = true;
        state.cancel = Some(Arc::clone(&cancel));
        // Keep the last finished scan for the compare button before clearing.
        state.previous_report = state.last_report.clone();
        state.last_report = None;
        state.progress_total = 0;
        state.progress_done = 0;
        reset_live_counters(&mut state);
        reset_filter_sort(&mut state);
        state.scan_id
    };

    let notice = ui.notice.sender();
    let tx_updates = sender.clone();
    let tx_final = sender;
    let folder_for_thread = folder.clone();
    let cancel_for_thread = Arc::clone(&cancel);

    let spawn_result = std::thread::Builder::new()
        .name("pdf-tool-scan".to_string())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                scan_folder(
                    &folder_for_thread,
                    recursive,
                    &cancel_for_thread,
                    |update| {
                        let _ = tx_updates.send(WorkerMessage::Update { scan_id, update });
                        notice.notice();
                    },
                )
            }));

            let message = match result {
                Ok(report) => WorkerMessage::Finished { scan_id, report },
                Err(_) => WorkerMessage::Failed {
                    scan_id,
                    error: "Bộ quét gặp lỗi không mong muốn và đã dừng lại.".to_string(),
                },
            };
            let _ = tx_final.send(message);
            notice.notice();
        });

    match spawn_result {
        Ok(worker) => {
            state.borrow_mut().worker = Some(worker);
        }
        Err(err) => {
            let mut state = state.borrow_mut();
            state.scanning = false;
            state.cancel = None;
            drop(state);
            set_scanning_ui(ui, false);
            ui.progress_label
                .set_text("Không bắt đầu được tiến trình quét.");
            ui.status_label.set_text("Lỗi khi bắt đầu quét.");
            ui.open_button.set_enabled(folder.is_dir());
            nwg::modal_error_message(
                ui.window.handle,
                "PDF Tool",
                &format!("Không tạo được tiến trình quét: {err}"),
            );
        }
    }
}

fn reset_live_counters(state: &mut AppState) {
    state.live_pages = 0;
    state.live_a4 = 0.0;
    state.live_size = 0;
    state.live_ok = 0;
    state.live_err = 0;
}

fn reset_filter_sort(state: &mut AppState) {
    state.sort_column = None;
    state.sort_ascending = true;
    state.filter_text.clear();
    state.errors_only = false;
    state.collapsed_groups.clear();
    state.visible_groups.clear();
    state.all_collapsed = false;
}

fn cancel_scan(ui: &Ui, state: &Rc<RefCell<AppState>>) {
    let cancel = state.borrow().cancel.clone();
    if let Some(cancel) = cancel {
        cancel.store(true, Ordering::Relaxed);
        ui.cancel_button.set_enabled(false);
        ui.progress_label
            .set_text("Đang hủy… vui lòng chờ tệp hiện tại xử lý xong.");
        ui.status_label.set_text("Đang hủy quá trình quét…");
    }
}

fn set_scanning_ui(ui: &Ui, scanning: bool) {
    ui.choose_button.set_enabled(!scanning);
    ui.recursive_check.set_enabled(!scanning);
    ui.auto_open_check.set_enabled(!scanning);
    ui.search_input.set_enabled(!scanning);
    ui.errors_only_check.set_enabled(!scanning);
    ui.contrast_check.set_enabled(!scanning);
    ui.collapse_button.set_enabled(false);
    ui.scan_button.set_enabled(!scanning);
    ui.cancel_button.set_enabled(scanning);
    ui.html_button.set_enabled(false);
    ui.csv_button.set_enabled(false);
    ui.compare_button.set_enabled(false);
    ui.insight_button.set_enabled(false);
    ui.open_button.set_enabled(false);
}

/* ------------------------------------------------------------------------- */
/* Worker message processing                                                 */
/* ------------------------------------------------------------------------- */

fn drain_messages(ui: &Ui, state: &Rc<RefCell<AppState>>, receiver: &Receiver<WorkerMessage>) {
    // Handle everything that queued up since the last wake-up in one batch so
    // the ListView is redrawn once for many rows instead of once per file.
    let messages: Vec<WorkerMessage> = receiver.try_iter().collect();
    if messages.is_empty() {
        return;
    }

    let has_rows = messages.iter().any(|message| {
        matches!(
            message,
            WorkerMessage::Update {
                update: ScanUpdate::FileScanned { .. },
                ..
            }
        )
    });
    if has_rows {
        ui.list.set_redraw(false);
    }

    for message in messages {
        handle_message(ui, state, message);
    }

    if has_rows {
        ui.list.set_redraw(true);
        ui.list.invalidate();
    }
}

fn handle_message(ui: &Ui, state: &Rc<RefCell<AppState>>, message: WorkerMessage) {
    match message {
        WorkerMessage::Update { scan_id, update } => {
            handle_update(ui, state, scan_id, update);
        }
        WorkerMessage::Finished { scan_id, report } => {
            finish_scan(ui, state, scan_id, report);
        }
        WorkerMessage::Failed { scan_id, error } => {
            fail_scan(ui, state, scan_id, &error);
        }
    }
}

fn handle_update(ui: &Ui, state: &Rc<RefCell<AppState>>, scan_id: u64, update: ScanUpdate) {
    if state.borrow().scan_id != scan_id {
        return;
    }

    match update {
        ScanUpdate::Discovered { total } => {
            state.borrow_mut().progress_total = total;
            ui.progress.set_range(0..total.max(1) as u32);
            ui.progress.set_pos(0);

            if total == 0 {
                ui.progress_label
                    .set_text("Không tìm thấy tệp PDF nào trong phạm vi đã chọn.");
                ui.status_label
                    .set_text("Không tìm thấy tệp PDF nào trong thư mục đã chọn.");
            } else {
                ui.progress_label.set_text(&format!(
                    "Tìm thấy {} tệp PDF. Đang đếm…",
                    format_number(total as u64)
                ));
            }
        }
        ScanUpdate::FileScanned { done, total, file } => {
            let (pages, a4_pages, size, ok, err) = {
                let mut state = state.borrow_mut();
                if state.scan_id != scan_id {
                    return;
                }

                if file.success() {
                    state.live_ok += 1;
                    state.live_pages += file.page_count.unwrap_or(0) as u64;
                    state.live_a4 += file.a4_pages.unwrap_or(0.0);
                } else {
                    state.live_err += 1;
                }
                state.live_size += file.size_bytes;
                state.progress_done = done;
                state.progress_total = total;

                (
                    state.live_pages,
                    state.live_a4,
                    state.live_size,
                    state.live_ok + state.live_err,
                    state.live_err,
                )
            };

            ui.progress.set_range(0..total.max(1) as u32);
            ui.progress.set_pos(done as u32);
            ui.progress_label
                .set_text(&format!("Đang đếm: {done}/{total} tệp PDF…"));
            ui.status_label.set_text(&format!(
                "Đang xử lý: {}",
                truncate(&file.relative_path, 96)
            ));

            insert_file_row(ui, state, done, &file);
            set_summary_values(ui, pages, a4_pages, ok, err, size);
        }
    }
}

fn clear_rows(ui: &Ui, state: &Rc<RefCell<AppState>>) {
    let borrowed = state.borrow();
    borrowed.row_styles.borrow_mut().clear();
    borrowed.row_paths.borrow_mut().clear();
    borrowed.row_files.borrow_mut().clear();
    drop(borrowed);

    if let Some(list_handle) = ui.list.handle.hwnd() {
        clear_groups(list_handle);
    }

    ui.list.set_redraw(false);
    ui.list.clear();
    ui.list.set_redraw(true);
    ui.list.invalidate();
    reset_detail_panel(ui, state);
}

/// Text shown in the selection details panel, computed from the currently
/// selected rows. Pure function so the wording stays consistent and testable.
fn detail_summary(selected: &[&FileReport]) -> (String, String) {
    if selected.is_empty() {
        return (
            "—".to_string(),
            "Nhấn vào một hàng (giữ Ctrl để chọn nhiều hàng) để xem chi tiết tại đây.".to_string(),
        );
    }

    if selected.len() == 1 {
        let file = selected[0];
        let pages = file
            .page_count
            .map(|pages| format_number(pages as u64))
            .unwrap_or_else(|| "—".to_string());
        let mut value = format!(
            "{} · {} trang · {} A4 · {}",
            file.file_name(),
            pages,
            file.a4_pages_label(),
            format_bytes(file.size_bytes)
        );
        if file.encrypted {
            value.push_str(" · 🔒 mã hoá");
        }
        if file.rotated_pages > 0 {
            value.push_str(&format!(" · xoay {} trang", file.rotated_pages));
        }
        let mut detail = file.path.display().to_string();
        if let Some(version) = &file.pdf_version {
            detail.push_str(&format!(" · PDF {version}"));
        }
        detail.push_str(&format!(" · khổ {}", file.page_size_label()));
        if let Some(error) = &file.error {
            detail.push_str(&format!(" · Lỗi: {}", truncate(error, 160)));
        }
        return (value, detail);
    }

    let pages: u64 = selected
        .iter()
        .map(|file| file.page_count.unwrap_or(0) as u64)
        .sum();
    let a4: f64 = selected.iter().filter_map(|file| file.a4_pages).sum();
    let size: u64 = selected.iter().map(|file| file.size_bytes).sum();
    let errors = selected.iter().filter(|file| !file.success()).count();
    let names: Vec<String> = selected
        .iter()
        .take(8)
        .map(|file| file.file_name())
        .collect();
    let mut names_text = names.join(", ");
    if selected.len() > 8 {
        names_text.push_str(&format!("… (+{} tệp nữa)", selected.len() - 8));
    }

    let mut value = format!(
        "{} tệp đã chọn · {} trang · {} A4 · {}",
        format_number(selected.len() as u64),
        format_number(pages),
        format_a4(a4),
        format_bytes(size)
    );
    if errors > 0 {
        value.push_str(&format!(" · {} lỗi", format_number(errors as u64)));
    }
    (value, format!("Tệp: {names_text}"))
}

/// Refreshes the selection details panel from the ListView selection.
/// A single selected file also gets the compact "what is it about" line:
/// served from the cache when available, otherwise read in the background.
fn update_detail_panel(ui: &Ui, state: &Rc<RefCell<AppState>>) {
    let files = state.borrow().row_files.borrow().clone();
    let selected: Vec<usize> = ui.list.selected_items();
    let selected_files: Vec<&FileReport> = selected
        .iter()
        .filter_map(|index| files.get(*index))
        .collect();
    let (value, path) = detail_summary(&selected_files);
    ui.detail_value.set_text(&truncate(&value, 160));
    ui.detail_path.set_text(&truncate(&path, 200));

    let single_path: Option<PathBuf> = if selected_files.len() == 1 && selected_files[0].success() {
        Some(selected_files[0].path.clone())
    } else {
        None
    };
    ensure_insight_worker(ui, state);

    let mut borrowed = state.borrow_mut();
    borrowed.insight_gen = borrowed.insight_gen.wrapping_add(1);
    let gen = borrowed.insight_gen;
    borrowed.insight_path = single_path.clone();
    if let Some(path) = single_path {
        if let Some(cached) = borrowed.insight_cache.get(&path) {
            let text = compact_about(&Ok(Rc::clone(cached)));
            drop(borrowed);
            ui.detail_about.set_text(&text);
        } else if let Some(tx) = borrowed.insight_tx.clone() {
            drop(borrowed);
            ui.detail_about.set_text("▸ Đang đọc nội dung…");
            let _ = tx.send((gen, path));
        } else {
            drop(borrowed);
            ui.detail_about.set_text("");
        }
    } else {
        drop(borrowed);
        ui.detail_about.set_text("");
    }
}

/// One-line insight text for the compact panel. Pure so it stays testable.
fn compact_about(result: &Result<Rc<DocumentInsight>, String>) -> String {
    match result {
        Ok(insight) if insight.is_textual() => format!("▸ {}", truncate(&insight.about, 150)),
        Ok(_) => "▸ Không có lớp chữ (bản scan/ảnh)".to_string(),
        Err(_) => "▸ Không đọc được nội dung".to_string(),
    }
}

/// Starts the single background insight worker on first use. It reads one
/// file at a time (newest request first) and wakes the UI per result.
fn ensure_insight_worker(ui: &Ui, state: &Rc<RefCell<AppState>>) {
    if state.borrow().insight_tx.is_some() {
        return;
    }
    let (job_tx, job_rx) = mpsc::channel::<InsightRequest>();
    let (done_tx, done_rx) = mpsc::channel::<InsightDone>();
    let notice = ui.notice.sender();
    std::thread::Builder::new()
        .name("pdf-tool-insight".to_string())
        .spawn(move || {
            while let Ok(mut job) = job_rx.recv() {
                // Skip stale requests; only the newest selection matters.
                while let Ok(newer) = job_rx.try_recv() {
                    job = newer;
                }
                let (gen, path) = job;
                let result = pdf_tool::insight::analyze_pdf_with_limit(&path, 40);
                let _ = done_tx.send((gen, path, result));
                notice.notice();
            }
        })
        .ok();
    let mut borrowed = state.borrow_mut();
    borrowed.insight_tx = Some(job_tx);
    borrowed.insight_rx = Some(Rc::new(RefCell::new(done_rx)));
}

/// Applies finished background insight reads to the compact panel,
/// ignoring results for selections that already moved on.
fn drain_insight(ui: &Ui, state: &Rc<RefCell<AppState>>) {
    let receiver = state.borrow().insight_rx.clone();
    let Some(receiver) = receiver else {
        return;
    };
    let pending: Vec<InsightDone> = receiver.borrow().try_iter().collect();
    for (gen, path, result) in pending {
        // Wrap once on the UI thread: `Rc` must never cross threads.
        let result = result.map(Rc::new);
        let still_current = {
            let mut borrowed = state.borrow_mut();
            if gen != borrowed.insight_gen || borrowed.insight_path.as_ref() != Some(&path) {
                continue;
            }
            if let Ok(insight) = &result {
                borrowed
                    .insight_cache
                    .insert(path.clone(), Rc::clone(insight));
            }
            let files = borrowed.row_files.borrow().clone();
            let selected: Vec<usize> = ui.list.selected_items();
            selected.len() == 1 && files.get(selected[0]).is_some_and(|file| file.path == path)
        };
        if still_current {
            ui.detail_about.set_text(&compact_about(&result));
        }
    }
}

fn reset_detail_panel(ui: &Ui, state: &Rc<RefCell<AppState>>) {
    {
        let mut borrowed = state.borrow_mut();
        borrowed.insight_gen = borrowed.insight_gen.wrapping_add(1);
        borrowed.insight_path = None;
    }
    let (value, path) = detail_summary(&[]);
    ui.detail_value.set_text(&value);
    ui.detail_path.set_text(&path);
    ui.detail_about.set_text("");
}

fn insert_file_row(ui: &Ui, state: &Rc<RefCell<AppState>>, index: usize, file: &FileReport) {
    let pages = file
        .page_count
        .map(|pages| format_number(pages as u64))
        .unwrap_or_else(|| "—".to_string());
    let size = format_bytes(file.size_bytes);
    let modified = format_system_time_short(file.modified);
    let mut status = match &file.error {
        Some(error) => format!("Lỗi – {}", truncate(error, 110)),
        None => "OK".to_string(),
    };
    if file.encrypted {
        status.push_str(" · 🔒");
    }

    let row = [
        index.to_string(),
        folder_cell(file),
        file.file_name(),
        pages,
        size,
        file.page_size_label(),
        file.a4_pages_label(),
        modified,
        status,
    ];

    {
        let state = state.borrow();
        state
            .row_styles
            .borrow_mut()
            .push(RowStyle::from_file(file));
        state.row_paths.borrow_mut().push(file.path.clone());
        state.row_files.borrow_mut().push(file.clone());
    }
    ui.list.insert_items_row(None, &row);
}

/// Rebuilds the ListView from the finished report, applying the current
/// search filter, the errors-only checkbox and the active column sort, then
/// rebuilds the collapsible folder headers.
fn refresh_list(ui: &Ui, state: &Rc<RefCell<AppState>>) {
    let (files, folder_name, sort_column, ascending, filter, errors_only, collapsed) = {
        let state = state.borrow();
        let Some(report) = state.last_report.clone() else {
            return;
        };
        (
            report.files,
            report.folder_name,
            state.sort_column,
            state.sort_ascending,
            state.filter_text.clone(),
            state.errors_only,
            state.collapsed_groups.clone(),
        )
    };

    let mut rows: Vec<(usize, &FileReport)> = files
        .iter()
        .enumerate()
        .filter(|(_, file)| row_matches_filter(file, &filter, errors_only))
        .collect();

    sort_rows(&mut rows, sort_column, ascending);

    ui.list.set_redraw(false);
    rebuild_folder_groups(ui, state, &folder_name, &rows, &collapsed);

    ui.list.set_redraw(true);
    ui.list.invalidate();

    if rows.is_empty() && !files.is_empty() {
        ui.results_hint.set_text(&format!(
            "Đã thu gọn {} tệp trong {} thư mục · nhấn “Mở rộng hết” để xem",
            format_number(files.len() as u64),
            format_number(
                files
                    .iter()
                    .map(FileReport::relative_folder)
                    .collect::<std::collections::HashSet<_>>()
                    .len() as u64
            )
        ));
    } else if rows.len() == files.len() {
        ui.results_hint.set_text(&format!(
            "{} tệp · {} thư mục · {} trang",
            format_number(files.len() as u64),
            format_number(
                files
                    .iter()
                    .map(FileReport::relative_folder)
                    .collect::<std::collections::HashSet<_>>()
                    .len() as u64
            ),
            format_number(
                files
                    .iter()
                    .map(|file| file.page_count.unwrap_or(0) as u64)
                    .sum()
            )
        ));
    } else {
        ui.results_hint.set_text(&format!(
            "Lọc: {}/{} tệp",
            format_number(rows.len() as u64),
            format_number(files.len() as u64)
        ));
    }

    update_detail_panel(ui, state);
}

/// Groups the freshly filtered rows under one header per folder. Root first,
/// then alphabetical. Collapsed folders keep their header (with full folder
/// totals) but their rows are left out of the ListView, so "Thu gọn" works
/// even though native group collapsing is unreliable here. Display indices
/// always match the actually inserted rows.
fn rebuild_folder_groups(
    ui: &Ui,
    state: &Rc<RefCell<AppState>>,
    folder_name: &str,
    rows: &[(usize, &FileReport)],
    collapsed: &std::collections::HashSet<String>,
) {
    use std::collections::BTreeMap;

    let Some(list_handle) = ui.list.handle.hwnd() else {
        return;
    };

    clear_groups(list_handle);
    ui.list.clear();
    {
        let state = state.borrow();
        state.row_styles.borrow_mut().clear();
        state.row_paths.borrow_mut().clear();
        state.row_files.borrow_mut().clear();
    }

    let mut per_folder: BTreeMap<Option<String>, Vec<&FileReport>> = BTreeMap::new();
    for (_, file) in rows {
        per_folder.entry(folder_key(file)).or_default().push(*file);
    }

    let mut ordered: Vec<(Option<String>, Vec<&FileReport>)> = Vec::new();
    if let Some(root_rows) = per_folder.remove(&None) {
        ordered.push((None, root_rows));
    }
    ordered.extend(per_folder);

    let mut visible = Vec::with_capacity(ordered.len());
    let mut display_index = 0usize;
    for (group_index, (folder, folder_rows)) in ordered.iter().enumerate() {
        let group_id = group_index as i32 + 1;
        let key = folder.clone().unwrap_or_default();
        let title = group_title(folder, folder_name, folder_rows);
        if !insert_folder_group(list_handle, group_id, &title) {
            continue;
        }
        visible.push((key.clone(), group_id));

        if collapsed.contains(&key) {
            continue;
        }
        for file in folder_rows {
            insert_file_row(ui, state, display_index + 1, file);
            set_row_group(list_handle, display_index, group_id);
            display_index += 1;
        }
    }

    // Win32 does not paint group headers when the view holds no items at
    // all, so a fully collapsed view would look broken. Show one inert
    // placeholder row instead; it carries no path or style, so double-click,
    // context menu and Enter safely ignore it (all guarded by row_paths).
    if display_index == 0 {
        let row = [
            "—".to_string(),
            String::new(),
            "Đã thu gọn tất cả — nhấn “Mở rộng hết” để xem chi tiết".to_string(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        ];
        ui.list.insert_items_row(None, &row);
    }

    {
        let mut state = state.borrow_mut();
        state.visible_groups = visible;
        state.all_collapsed = !state.visible_groups.is_empty()
            && state
                .visible_groups
                .iter()
                .all(|(key, _)| collapsed.contains(key));
    }

    update_collapse_button(ui, state);
}

fn update_collapse_button(ui: &Ui, state: &Rc<RefCell<AppState>>) {
    let (enabled, all_collapsed) = {
        let state = state.borrow();
        (
            !state.visible_groups.is_empty() && !state.scanning,
            state.all_collapsed,
        )
    };
    ui.collapse_button.set_enabled(enabled);
    ui.collapse_button.set_text(if all_collapsed {
        "Mở rộng hết"
    } else {
        "Thu gọn hết"
    });
}

/// Collapses or expands every visible folder group, depending on the current
/// state, and remembers the choice until the next scan. Implemented by
/// rebuilding the list without (or with) the collapsed rows.
fn toggle_collapse_all(ui: &Ui, state: &Rc<RefCell<AppState>>) {
    let has_groups = !state.borrow().visible_groups.is_empty();
    if has_groups {
        {
            let mut borrowed = state.borrow_mut();
            let collapse = !borrowed.all_collapsed;
            borrowed.all_collapsed = collapse;
            if collapse {
                let keys: Vec<String> = borrowed
                    .visible_groups
                    .iter()
                    .map(|(key, _)| key.clone())
                    .collect();
                for key in keys {
                    borrowed.collapsed_groups.insert(key);
                }
            } else {
                borrowed.collapsed_groups.clear();
            }
        }
        refresh_list(ui, state);
    }
}
/// Whether a file row passes the search box and the errors-only checkbox.
/// The search matches every whitespace-separated word (case-insensitive)
/// against the file name and the relative path.
fn row_matches_filter(file: &FileReport, filter: &str, errors_only: bool) -> bool {
    if errors_only && file.success() {
        return false;
    }
    let filter = filter.to_lowercase();
    let filter = filter.trim();
    if filter.is_empty() {
        return true;
    }
    let haystack = format!(
        "{} {}",
        file.file_name().to_lowercase(),
        file.relative_path.to_lowercase()
    );
    filter
        .split_whitespace()
        .all(|word| haystack.contains(word))
}

/// Sorts already-filtered rows by column, honouring the direction flag.
fn sort_rows(rows: &mut [(usize, &FileReport)], column: Option<usize>, ascending: bool) {
    if let Some(column) = column {
        rows.sort_by_key(|(_, a)| sort_key(a, column));
        if !ascending {
            rows.reverse();
        }
    }
}

// (group, text, number, tiebreaker) so every column sorts deterministically.
fn sort_key(file: &FileReport, column: usize) -> (i32, String, u64, u64) {
    match column {
        1 => (
            0,
            format!(
                "{:04} {}",
                file.folder_depth(),
                file.relative_folder().unwrap_or_default().to_lowercase()
            ),
            0,
            0,
        ),
        2 => (0, file.file_name().to_lowercase(), 0, 0),
        3 => (
            if file.success() { 0 } else { 1 },
            String::new(),
            file.page_count.unwrap_or(0) as u64,
            0,
        ),
        4 => (0, String::new(), file.size_bytes, 0),
        5 => (0, file.page_size_label(), 0, 0),
        6 => (
            0,
            String::new(),
            file.a4_pages
                .map(|pages| (pages * 100.0) as u64)
                .unwrap_or(0),
            0,
        ),
        7 => (
            0,
            format_system_time_short(file.modified),
            file.size_bytes,
            0,
        ),
        8 => (
            if file.success() { 0 } else { 1 },
            file.error.clone().unwrap_or_default().to_lowercase(),
            0,
            0,
        ),
        _ => (0, String::new(), 0, 0),
    }
}

fn sort_by_column(ui: &Ui, state: &Rc<RefCell<AppState>>, column: usize) {
    if column == 0 {
        state.borrow_mut().sort_column = None;
    } else {
        let mut state = state.borrow_mut();
        if state.sort_column == Some(column) {
            state.sort_ascending = !state.sort_ascending;
        } else {
            state.sort_column = Some(column);
            state.sort_ascending = true;
        }
    }
    refresh_list(ui, state);
}

/// Opens the insight dialog for the first selected row (if any).
fn open_insight_for_selection(ui: &Ui, state: &Rc<RefCell<AppState>>) {
    let paths = state.borrow().row_paths.borrow().clone();
    let selected = ui.list.selected_items();
    if let Some(path) = selected.first().and_then(|index| paths.get(*index)) {
        show_insight(ui.window.handle, path.clone());
    } else {
        nwg::modal_info_message(
            ui.window.handle,
            "PDF Tool",
            "Hãy chọn một tệp PDF trong bảng rồi nhấn nút này để xem thông tin và tóm tắt.",
        );
    }
}

fn compare_with_previous(ui: &Ui, state: &Rc<RefCell<AppState>>) {
    let (current, previous) = {
        let state = state.borrow();
        (state.last_report.clone(), state.previous_report.clone())
    };

    let (Some(current), Some(previous)) = (current, previous) else {
        nwg::modal_info_message(
            ui.window.handle,
            "PDF Tool",
            "Chưa có lần quét trước để so sánh. Hãy quét cùng thư mục này thêm một lần nữa.",
        );
        return;
    };

    let diff = pdf_tool::history::compare_reports(&previous, &current);
    let summary = pdf_tool::history::format_diff_summary(
        &diff,
        &format!(
            "{} ({} trang)",
            previous.scanned_at.format("%d/%m/%Y %H:%M"),
            format_number(previous.total_pages())
        ),
        &format!(
            "{} ({} trang)",
            current.scanned_at.format("%d/%m/%Y %H:%M"),
            format_number(current.total_pages())
        ),
    );
    nwg::modal_info_message(
        ui.window.handle,
        "PDF Tool – So sánh hai lần quét",
        &summary,
    );
}

fn paint_rule(hwnd: winapi::shared::windef::HWND, rect: (i32, i32, i32, i32)) {
    unsafe {
        let mut paint: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut paint);

        let (left, top, right, bottom) = rect;
        if right > left && bottom > top {
            let area = RECT {
                left,
                top,
                right,
                bottom,
            };
            let brush = CreateSolidBrush(colorref(RULE_COLOR));
            FillRect(hdc, &area, brush);
            DeleteObject(brush as _);
        }

        EndPaint(hwnd, &paint);
    }
}

/// Installs the raw window hooks that `native-windows-gui` does not expose:
///
/// - `WM_PAINT`: draws the thin header separator between the title and the
///   controls (kept in sync with the window size by `layout`).
/// - `WM_NOTIFY` / `NM_CUSTOMDRAW`: paints each result row according to its
///   folder depth or error state (NWG only exposes list-wide colors).
/// - `WM_NOTIFY` / `NM_DBLCLK`: opens the double-clicked PDF.
/// - `WM_NOTIFY` / `NM_RCLICK`: shows the row context menu.
fn install_window_hooks(
    ui: &Ui,
    row_styles: Rc<RefCell<Vec<RowStyle>>>,
    row_paths: Rc<RefCell<Vec<PathBuf>>>,
    rule_rect: Rc<Cell<(i32, i32, i32, i32)>>,
    high_contrast: Rc<Cell<bool>>,
) -> Result<nwg::RawEventHandler, String> {
    let list_handle = ui
        .list
        .handle
        .hwnd()
        .ok_or_else(|| "Không lấy được handle của bảng kết quả.".to_string())?;
    let owner = ui.window.handle;

    nwg::bind_raw_event_handler(
        &ui.window.handle,
        0x10001,
        move |hwnd, msg, _wparam, lparam| {
            if msg == WM_PAINT {
                paint_rule(hwnd, rule_rect.get());
                return Some(0);
            }

            if msg != WM_NOTIFY || lparam == 0 {
                return None;
            }

            unsafe {
                let header = &*(lparam as *const NMHDR);
                if header.hwndFrom != list_handle {
                    return None;
                }

                match header.code {
                    NM_CUSTOMDRAW => {
                        let draw = &mut *(lparam as *mut NMLVCUSTOMDRAW);
                        if draw.nmcd.dwDrawStage == CDDS_PREPAINT {
                            return Some(CDRF_NOTIFYITEMDRAW);
                        }

                        if draw.nmcd.dwDrawStage == CDDS_ITEMPREPAINT {
                            let index = draw.nmcd.dwItemSpec;

                            // `uItemState` is unreliable in this themed report
                            // view, so ask the ListView which rows are actually
                            // selected and let Windows paint the normal
                            // highlight for those.
                            let state = SendMessageW(
                                list_handle,
                                LVM_GETITEMSTATE,
                                index,
                                LVIS_SELECTED as isize,
                            );
                            if state as u32 & LVIS_SELECTED != 0 {
                                return Some(CDRF_DODEFAULT);
                            }

                            let styles = row_styles.borrow();
                            let Some(style) = styles.get(index) else {
                                return Some(CDRF_DODEFAULT);
                            };

                            let (background, ink) = style.colors(high_contrast.get());
                            draw.clrText = colorref(ink);
                            draw.clrTextBk = colorref(background);
                            return Some(CDRF_NEWFONT);
                        }
                    }
                    NM_DBLCLK => {
                        let item = &*(lparam as *const NMITEMACTIVATE);
                        if item.iItem >= 0 {
                            let path = row_paths.borrow().get(item.iItem as usize).cloned();
                            if let Some(path) = path {
                                open_row_file(owner, &path);
                                return Some(0);
                            }
                        }
                    }
                    NM_RCLICK => {
                        let item = &*(lparam as *const NMITEMACTIVATE);
                        if item.iItem >= 0 {
                            let path = row_paths.borrow().get(item.iItem as usize).cloned();
                            if let Some(path) = path {
                                select_list_row(list_handle, item.iItem as usize);
                                show_row_menu(owner, &path);
                                return Some(0);
                            }
                        }
                    }
                    _ => {}
                }
            }

            None
        },
    )
    .map_err(|err| format!("Không tạo được bộ vẽ tùy chỉnh cho cửa sổ: {err}"))
}

/// Binds F5 (scan the selected folder again) and Enter (open the selected
/// PDF) on the window and on every control that can hold keyboard focus.
/// NWG has no accelerator table API, so the keys are caught with a small
/// subclass per control. The message loop runs `IsDialogMessage`, which
/// would otherwise swallow a real Enter keypress as dialog navigation, so
/// the result list additionally answers `WM_GETDLGCODE` asking for its keys
/// to be dispatched (Tab is deliberately left out so focus can move away).
fn install_shortcuts(ui: &Rc<Ui>, state: &Rc<RefCell<AppState>>) -> Vec<nwg::RawEventHandler> {
    let handles = [
        ui.window.handle,
        ui.list.handle,
        ui.scan_button.handle,
        ui.cancel_button.handle,
        ui.recursive_check.handle,
        ui.auto_open_check.handle,
        ui.folder_input.handle,
        ui.choose_button.handle,
        ui.open_button.handle,
        ui.html_button.handle,
        ui.csv_button.handle,
        ui.search_input.handle,
        ui.errors_only_check.handle,
        ui.contrast_check.handle,
        ui.collapse_button.handle,
        ui.compare_button.handle,
    ];
    let list_handle = ui.list.handle.hwnd().expect("result list must be bound");
    let owner = ui.window.handle;

    let mut handlers = Vec::new();
    for handle in handles {
        let ui = Rc::clone(ui);
        let state = Rc::clone(state);
        let bound = nwg::bind_raw_event_handler(&handle, 0x10002, move |hwnd, msg, wparam, _| {
            if msg == WM_GETDLGCODE && hwnd == list_handle {
                // Let a real Enter key reach the WM_KEYDOWN handler below
                // instead of being eaten as dialog navigation.
                return Some(DLGC_WANTARROWS | DLGC_WANTCHARS | DLGC_WANTALLKEYS);
            }
            if msg == WM_KEYDOWN && wparam == VK_F5 as usize {
                start_scan(&ui, &state);
                return Some(0);
            }
            if msg == WM_KEYDOWN && wparam == VK_RETURN as usize {
                // Only hijack Enter when the result list itself has focus so
                // buttons keep their default activation behaviour.
                let focused = unsafe { GetFocus() };
                if focused == list_handle {
                    open_selected_row(owner, &state, list_handle);
                    return Some(0);
                }
            }
            None
        });

        match bound {
            Ok(handler) => handlers.push(handler),
            Err(err) => eprintln!("Không gắn được phím tắt F5: {err}"),
        }
    }
    handlers
}

fn finish_scan(ui: &Ui, state: &Rc<RefCell<AppState>>, scan_id: u64, report: ScanReport) {
    let has_previous: bool;
    {
        let mut state = state.borrow_mut();
        if state.scan_id != scan_id || !state.scanning {
            return;
        }
        state.scanning = false;
        state.cancel = None;
        state.last_report = Some(report.clone());
        state.progress_done = report.files.len();
        has_previous = state.previous_report.is_some();
    }

    join_worker(state);
    set_scanning_ui(ui, false);
    ui.scan_button.set_enabled(true);
    ui.choose_button.set_enabled(true);
    ui.recursive_check.set_enabled(true);
    ui.search_input.set_enabled(true);
    ui.errors_only_check.set_enabled(true);
    ui.html_button.set_enabled(true);
    ui.csv_button.set_enabled(true);
    ui.compare_button.set_enabled(has_previous);
    ui.insight_button.set_enabled(true);
    ui.open_button.set_enabled(report.folder.is_dir());

    // Persist history (best effort; a failure never blocks the UI).
    pdf_tool::history::append_entry(&pdf_tool::history::HistoryEntry::from_report(&report));

    let total = state.borrow().progress_total.max(report.files.len());
    ui.progress.set_range(0..total.max(1) as u32);
    ui.progress
        .set_pos(report.files.len().min(u32::MAX as usize) as u32);
    ui.progress.set_state(if report.cancelled {
        nwg::ProgressBarState::Paused
    } else {
        nwg::ProgressBarState::Normal
    });

    show_report(ui, &report);
    // Rebuild rows so an active filter or sort applies to the final result.
    refresh_list(ui, state);

    if report.pdf_count() == 0 {
        ui.progress_label
            .set_text("Không tìm thấy tệp PDF nào trong phạm vi đã chọn.");
    } else if report.cancelled {
        ui.progress_label.set_text(&format!(
            "Đã hủy sau khi quét {}/{} tệp · {} thư mục.",
            report.files.len(),
            total,
            format_number(report.folder_count() as u64)
        ));
    } else {
        ui.progress_label.set_text(&format!(
            "Đã quét xong {} tệp PDF · {} thư mục · {} trang.",
            format_number(report.pdf_count() as u64),
            format_number(report.folder_count() as u64),
            format_number(report.total_pages())
        ));
    }

    let warnings = if report.warnings.is_empty() {
        String::new()
    } else {
        format!(" · {} cảnh báo", report.warnings.len())
    };

    if report.cancelled {
        ui.status_label.set_text(&format!(
            "Đã hủy: {} tệp · {} thư mục · {} trang{warnings}.",
            format_number(report.pdf_count() as u64),
            format_number(report.folder_count() as u64),
            format_number(report.total_pages())
        ));
    } else {
        ui.status_label.set_text(&format!(
            "Hoàn tất: {} tệp PDF · {} thư mục · {} trang{warnings}.",
            format_number(report.pdf_count() as u64),
            format_number(report.folder_count() as u64),
            format_number(report.total_pages())
        ));
    }
}

fn fail_scan(ui: &Ui, state: &Rc<RefCell<AppState>>, scan_id: u64, error: &str) {
    {
        let mut state = state.borrow_mut();
        if state.scan_id != scan_id || !state.scanning {
            return;
        }
        state.scanning = false;
        state.cancel = None;
    }

    join_worker(state);
    set_scanning_ui(ui, false);
    ui.scan_button.set_enabled(true);
    ui.choose_button.set_enabled(true);
    ui.recursive_check.set_enabled(true);
    ui.search_input.set_enabled(true);
    ui.errors_only_check.set_enabled(true);
    ui.compare_button
        .set_enabled(state.borrow().previous_report.is_some());
    ui.open_button.set_enabled(
        state
            .borrow()
            .folder
            .as_ref()
            .is_some_and(|path| path.is_dir()),
    );
    ui.progress.set_state(nwg::ProgressBarState::Error);
    ui.progress_label.set_text("Quá trình quét dừng do lỗi.");
    ui.status_label.set_text(&format!("Lỗi: {error}"));
    nwg::modal_error_message(ui.window.handle, "PDF Tool", error);
}

fn join_worker(state: &Rc<RefCell<AppState>>) {
    let worker = state.borrow_mut().worker.take();
    if let Some(worker) = worker {
        let _ = worker.join();
    }
}

/* ------------------------------------------------------------------------- */
/* Summary labels                                                            */
/* ------------------------------------------------------------------------- */

fn set_summary_values(ui: &Ui, pages: u64, a4_pages: f64, files: usize, errors: usize, size: u64) {
    ui.pages_value.set_text(&format_number(pages));
    ui.a4_value.set_text(&format_a4(a4_pages));
    ui.files_value.set_text(&format_number(files as u64));
    ui.errors_value.set_text(&format_number(errors as u64));
    ui.size_value.set_text(&format_bytes(size));
}

fn clear_summary(ui: &Ui) {
    set_summary_values(ui, 0, 0.0, 0, 0, 0);
}

fn show_report(ui: &Ui, report: &ScanReport) {
    set_summary_values(
        ui,
        report.total_pages(),
        report.total_a4_pages(),
        report.pdf_count(),
        report.error_count(),
        report.total_size(),
    );
    ui.results_hint.set_text(&format!(
        "{} tệp · {} thư mục · {} trang · {} A4",
        format_number(report.pdf_count() as u64),
        format_number(report.folder_count() as u64),
        format_number(report.total_pages()),
        format_a4(report.total_a4_pages())
    ));
}

/* ------------------------------------------------------------------------- */
/* Report export and folder opening                                          */
/* ------------------------------------------------------------------------- */

enum ReportKind {
    Html,
    Csv,
}

fn export_report(ui: &Ui, state: &Rc<RefCell<AppState>>, kind: ReportKind) {
    let report = state.borrow().last_report.clone();
    let report = match report {
        Some(report) => report,
        None => {
            nwg::modal_info_message(
                ui.window.handle,
                "PDF Tool",
                "Hãy quét một thư mục trước khi xuất báo cáo.",
            );
            return;
        }
    };

    let is_html = matches!(&kind, ReportKind::Html);
    let result = match kind {
        ReportKind::Html => write_html_report(&report),
        ReportKind::Csv => write_csv_report(&report),
    };

    match result {
        Ok(path) => {
            let file_name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            ui.status_label
                .set_text(&format!("Đã xuất báo cáo: {}", truncate(&file_name, 72)));

            // Reports are written next to the scanned files; when that folder
            // is read-only the report falls back to Documents\PDF Tool.
            let fell_back = path.parent() != Some(report.folder.as_path());
            let fallback_note = if fell_back {
                let folder = path
                    .parent()
                    .map(|folder| folder.display().to_string())
                    .unwrap_or_default();
                format!(
                    "\n\nKhông ghi được vào thư mục đã quét nên báo cáo được lưu vào thư mục dự phòng:\n{folder}"
                )
            } else {
                String::new()
            };

            let message = format!(
                "Đã xuất báo cáo thành công:\n\n{}\n\nThư mục được quét:\n{}{fallback_note}",
                path.display(),
                report.folder.display()
            );
            nwg::modal_info_message(ui.window.handle, "PDF Tool", &message);

            if is_html && ui.auto_open_check.check_state() == nwg::CheckBoxState::Checked {
                if let Err(error) = open_with_default_app(&path) {
                    ui.status_label.set_text(&format!(
                        "Đã xuất báo cáo nhưng không mở được HTML: {error}"
                    ));
                }
            }
        }
        Err(err) => {
            let message = format!(
                "Không ghi được tệp báo cáo vào thư mục:\n{}\n\nLỗi: {err}",
                report.folder.display()
            );
            nwg::modal_error_message(ui.window.handle, "PDF Tool", &message);
            ui.status_label.set_text("Không xuất được báo cáo.");
        }
    }
}

fn open_folder(ui: &Ui, state: &Rc<RefCell<AppState>>) {
    let folder = {
        let state = state.borrow();
        state
            .last_report
            .as_ref()
            .map(|report| report.folder.clone())
            .or_else(|| state.folder.clone())
    };

    let folder = match folder {
        Some(folder) if folder.is_dir() => folder,
        _ => {
            nwg::modal_error_message(
                ui.window.handle,
                "PDF Tool",
                "Thư mục không còn tồn tại trên máy.",
            );
            return;
        }
    };

    if let Err(err) = std::process::Command::new("explorer.exe")
        .arg(&folder)
        .spawn()
    {
        nwg::modal_error_message(
            ui.window.handle,
            "PDF Tool",
            &format!("Không mở được thư mục:\n{err}"),
        );
    }
}

/* ------------------------------------------------------------------------- */
/* Entry point                                                               */
/* ------------------------------------------------------------------------- */

pub fn run(initial_folder: Option<PathBuf>) {
    // Make the window crisp on displays scaled above 100%. This must happen
    // before any window or font is created.
    #[allow(deprecated)]
    unsafe {
        nwg::set_dpi_awareness();
    }

    if let Err(err) = nwg::init() {
        eprintln!("Không khởi tạo được giao diện Windows: {err}");
        return;
    }

    let mut base_font = nwg::Font::default();
    if let Err(err) = nwg::Font::builder()
        .family("Segoe UI")
        .size(10)
        .weight(400)
        .build(&mut base_font)
    {
        eprintln!("Không tạo được font giao diện: {err}");
        return;
    }
    let previous_font = nwg::Font::set_global_default(Some(base_font));

    let fonts = match build_fonts() {
        Ok(fonts) => fonts,
        Err(err) => {
            eprintln!("{err}");
            nwg::Font::set_global_default(previous_font);
            return;
        }
    };

    let saved_settings = settings::load();
    let ui = match build_ui(&fonts, &saved_settings) {
        Ok(ui) => ui,
        Err(err) => {
            eprintln!("{err}");
            nwg::Font::set_global_default(previous_font);
            return;
        }
    };

    let (sender, receiver) = mpsc::channel();
    let state = Rc::new(RefCell::new(AppState::new(sender, &saved_settings)));
    let ui = Rc::new(ui);

    // A folder passed on the command line wins over the remembered folder.
    if let Some(folder) = initial_folder {
        if folder.is_dir() {
            select_folder(&ui, &state, folder);
        }
    } else if let Some(folder) = saved_settings
        .last_folder
        .as_ref()
        .filter(|folder| folder.is_dir())
    {
        select_folder(&ui, &state, folder.clone());
    }

    let handler = {
        let ui = Rc::clone(&ui);
        let state = Rc::clone(&state);
        let window_handle = ui.window.handle;
        nwg::full_bind_event_handler(&window_handle, move |evt, evt_data, handle| {
            handle_event(evt, evt_data, handle, &ui, &state, &receiver);
        })
    };

    // Install these last so the raw subclasses run before NWG's event handler.
    let row_styles = Rc::clone(&state.borrow().row_styles);
    let row_paths = Rc::clone(&state.borrow().row_paths);
    let rule_rect = Rc::clone(&ui.rule_rect);
    let contrast_cell = Rc::clone(&state.borrow().contrast_cell);
    let paint_handler =
        match install_window_hooks(&ui, row_styles, row_paths, rule_rect, contrast_cell) {
            Ok(handler) => Some(handler),
            Err(err) => {
                eprintln!("{err}");
                None
            }
        };
    let shortcut_handlers = install_shortcuts(&ui, &state);

    if saved_settings.maximized {
        ui.window.maximize();
    }

    ui.scan_button.set_focus();
    nwg::dispatch_thread_events();
    nwg::unbind_event_handler(&handler);
    if let Some(handler) = &paint_handler {
        let _ = nwg::unbind_raw_event_handler(handler);
    }
    for handler in &shortcut_handlers {
        let _ = nwg::unbind_raw_event_handler(handler);
    }

    drop(shortcut_handlers);
    drop(handler);
    drop(ui);
    // `fonts` is dropped after `ui` at the end of the scope, so the control
    // handles are released before the fonts they reference.
    nwg::Font::set_global_default(previous_font);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(relative_path: &str, error: Option<&str>) -> FileReport {
        FileReport::test_file(
            relative_path,
            relative_path,
            error.is_none().then_some(1),
            error,
        )
    }

    #[test]
    fn folder_cells_show_level_dot() {
        assert_eq!(folder_cell(&file("root.pdf", None)), "●");
        assert_eq!(folder_cell(&file(r"A\one.pdf", None)), "●");
        assert_eq!(folder_cell(&file(r"A\B\two.pdf", None)), "●");
    }

    #[test]
    fn group_titles_summarize_folders() {
        let root = FileReport::test_file("root.pdf", "root.pdf", Some(2), None);
        let nested = FileReport::test_file(r"A\B\deep.pdf", r"A\B\deep.pdf", Some(4), None);

        let root_refs = [&root];
        let title = group_title(&None, "TaiLieu", &root_refs);
        assert!(title.starts_with("▣  TAILIEU"));
        assert!(!title.contains("CẤP"));
        assert!(!title.contains("GỐC"));
        assert!(title.contains("2 trang"));
        assert!(title.contains("1 tệp"));

        let nested_refs = [&nested];
        let title = group_title(&Some("A\\B".to_string()), "BatKy", &nested_refs);
        assert!(title.contains("└─▣  B"));
        assert!(!title.contains("CẤP"));
        assert!(title.contains("A / B"));
        assert!(title.contains("4 trang"));
    }

    #[test]
    fn detail_summary_describes_selection() {
        let empty: Vec<&FileReport> = vec![];
        let (value, hint) = detail_summary(&empty);
        assert_eq!(value, "—");
        assert!(hint.contains("Ctrl"));

        let ok = FileReport::test_file_sized("a.pdf", "a.pdf", Some(3), 100, None);
        let broken = FileReport::test_file_sized("b.pdf", "b.pdf", None, 50, Some("hỏng mất rồi"));
        let one = [&ok];
        let (value, detail) = detail_summary(&one);
        assert!(value.contains("a.pdf"));
        assert!(value.contains("3 trang"));
        assert!(detail.contains("khổ A4"));

        let both = [&ok, &broken];
        let (value, detail) = detail_summary(&both);
        assert!(value.contains("2 tệp đã chọn"));
        assert!(value.contains("3 trang"));
        assert!(value.contains("1 lỗi"));
        assert!(detail.contains("a.pdf"));
        assert!(detail.contains("b.pdf"));
    }

    #[test]
    fn compact_about_stays_on_one_short_line() {
        let textual = Rc::new(DocumentInsight {
            about: "Tài liệu về X. Chủ đề nổi bật: a, b.".to_string(),
            word_count: 42,
            has_text: true,
            ..DocumentInsight::default()
        });
        let line = compact_about(&Ok(textual));
        assert!(line.starts_with("▸ "));
        assert!(line.contains("Tài liệu về X"));

        let long = Rc::new(DocumentInsight {
            about: "y".repeat(400),
            word_count: 400,
            has_text: true,
            ..DocumentInsight::default()
        });
        assert!(compact_about(&Ok(long)).chars().count() <= 160);

        let scanned = Rc::new(DocumentInsight::default());
        assert!(compact_about(&Ok(scanned)).contains("scan"));

        let failed: Result<Rc<DocumentInsight>, String> = Err("hỏng".to_string());
        assert!(compact_about(&failed).contains("Không đọc được"));
    }

    #[test]
    fn row_colors_distinguish_levels_and_errors() {
        let root = RowStyle::from_file(&file("root.pdf", None));
        let level1 = RowStyle::from_file(&file(r"A\one.pdf", None));
        let level2 = RowStyle::from_file(&file(r"A\B\two.pdf", None));
        let deep = RowStyle::from_file(&file(r"A\B\C\three.pdf", None));
        let error = RowStyle::from_file(&file(r"A\B\broken.pdf", Some("hỏng")));

        let colors = [root, level1, level2, deep, error].map(|style| style.colors(false));
        for (index, color) in colors.iter().enumerate() {
            assert!(
                !colors[..index].contains(color),
                "row color {index} is not unique"
            );
        }
        assert_eq!(error.colors(false), (ERROR_BG, ERROR_INK));
    }

    #[test]
    fn high_contrast_uses_near_black_text_on_level_backgrounds() {
        let root = RowStyle::from_file(&file("root.pdf", None));
        let level1 = RowStyle::from_file(&file(r"A\one.pdf", None));
        let error = RowStyle::from_file(&file(r"A\broken.pdf", Some("hỏng")));

        assert_eq!(root.colors(true), (ROOT_BG, HIGH_CONTRAST_INK));
        assert_eq!(level1.colors(true), (LEVEL1_BG, HIGH_CONTRAST_INK));
        assert_eq!(error.colors(true), (ERROR_BG, HIGH_CONTRAST_ERROR_INK));
        // Backgrounds are unchanged so levels stay distinguishable.
        assert_eq!(root.colors(true).0, root.colors(false).0);
    }

    #[test]
    fn filter_matches_words_case_insensitively() {
        let ok = file(r"Tai-lieu\Bao-Cao.PDF", None);
        let broken = file(r"Tai-lieu\hong.pdf", Some("hỏng"));

        assert!(row_matches_filter(&ok, "", false));
        assert!(row_matches_filter(&broken, "", false));
        assert!(!row_matches_filter(&ok, "", true));
        assert!(row_matches_filter(&broken, "", true));

        assert!(row_matches_filter(&ok, "bao-cao", false));
        assert!(row_matches_filter(&ok, "BAO CAO", false));
        assert!(row_matches_filter(&ok, "tai-lieu pdf", false));
        assert!(!row_matches_filter(&ok, "tai-lieu xlsx", false));
        assert!(!row_matches_filter(&broken, "bao-cao", false));
        assert!(row_matches_filter(&broken, "hong pdf", true));
    }

    #[test]
    fn sort_rows_orders_by_column_and_direction() {
        let small = FileReport::test_file_sized("b.pdf", "b.pdf", Some(1), 300, None);
        let big = FileReport::test_file_sized("a.pdf", "a.pdf", Some(9), 100, None);
        let broken = FileReport::test_file_sized("c.pdf", "c.pdf", None, 200, Some("hỏng"));
        let files = [small, big, broken];

        let mut rows: Vec<(usize, &FileReport)> = files.iter().enumerate().collect();
        sort_rows(&mut rows, Some(3), true);
        let names: Vec<&str> = rows
            .iter()
            .map(|(_, file)| file.relative_path.as_str())
            .collect();
        // Errors sink to the bottom, then ascending page counts.
        assert_eq!(names, ["b.pdf", "a.pdf", "c.pdf"]);

        sort_rows(&mut rows, Some(3), false);
        let names: Vec<&str> = rows
            .iter()
            .map(|(_, file)| file.relative_path.as_str())
            .collect();
        assert_eq!(names, ["c.pdf", "a.pdf", "b.pdf"]);

        sort_rows(&mut rows, Some(4), true);
        let names: Vec<&str> = rows
            .iter()
            .map(|(_, file)| file.relative_path.as_str())
            .collect();
        assert_eq!(names, ["a.pdf", "c.pdf", "b.pdf"]);

        // No column keeps the original order.
        let mut rows: Vec<(usize, &FileReport)> = files.iter().enumerate().collect();
        sort_rows(&mut rows, None, true);
        let names: Vec<&str> = rows
            .iter()
            .map(|(_, file)| file.relative_path.as_str())
            .collect();
        assert_eq!(names, ["b.pdf", "a.pdf", "c.pdf"]);
    }
}
