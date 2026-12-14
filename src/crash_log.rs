//! Crash log: appends Rust panic reports to
//! `%LOCALAPPDATA%\PDF Tool\crash.log` so unexpected failures can be
//! diagnosed after the fact. Nothing is sent anywhere; the file stays on
//! the user's own machine.

use std::fmt::Write as FmtWrite;
use std::fs::{self, OpenOptions};
use std::io::Write as IoWrite;
use std::path::PathBuf;

/// Where crash reports are appended. Falls back to the temp directory when
/// `%LOCALAPPDATA%` is unavailable.
pub fn crash_log_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("PDF Tool").join("crash.log")
}

/// Installs a panic hook that appends to the crash log and then runs the
/// previous hook (so the default panic message still appears on stderr).
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Err(err) = append_crash_report(info) {
            eprintln!("PDF Tool: không ghi được crash log: {err}");
        }
        previous(info);
    }));
}

/// Formats one crash report entry. Pure function, easy to unit test.
pub fn format_crash_report(
    timestamp: &str,
    version: &str,
    message: &str,
    location: Option<(&str, u32, u32)>,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "=== PDF Tool v{version} panic at {timestamp} ===");
    let _ = writeln!(out, "{message}");
    match location {
        Some((file, line, column)) => {
            let _ = writeln!(out, "at {file}:{line}:{column}");
        }
        None => {
            let _ = writeln!(out, "at <unknown location>");
        }
    }
    out.push('\n');
    out
}

fn append_crash_report(info: &std::panic::PanicHookInfo) -> std::io::Result<()> {
    let message = if let Some(text) = info.payload().downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = info.payload().downcast_ref::<String>() {
        text.clone()
    } else {
        "panic với kiểu dữ liệu không rõ".to_string()
    };

    let location = info
        .location()
        .map(|location| (location.file(), location.line(), location.column()));

    let timestamp = chrono::Local::now().format("%d/%m/%Y %H:%M:%S").to_string();
    let report = format_crash_report(&timestamp, env!("CARGO_PKG_VERSION"), &message, location);

    let path = crash_log_path();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    file.write_all(report.as_bytes())?;
    file.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_report_contains_version_message_and_location() {
        let report = format_crash_report(
            "14/12/2026 23:59:59",
            "0.1.0",
            "điểm kiểm thử",
            Some(("src/main.rs", 10, 5)),
        );
        assert!(report.contains("PDF Tool v0.1.0"));
        assert!(report.contains("14/12/2026 23:59:59"));
        assert!(report.contains("điểm kiểm thử"));
        assert!(report.contains("src/main.rs:10:5"));
    }

    #[test]
    fn crash_report_handles_missing_location() {
        let report = format_crash_report("t", "0.1.0", "m", None);
        assert!(report.contains("<unknown location>"));
    }

    #[test]
    fn crash_log_sits_under_local_app_data() {
        let path = crash_log_path();
        assert_eq!(path.file_name().unwrap(), "crash.log");
        assert_eq!(path.parent().unwrap().file_name().unwrap(), "PDF Tool");
    }
}
