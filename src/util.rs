use chrono::{DateTime, Local};
use std::time::SystemTime;

/// Formats an integer with Vietnamese-style thousands separators (dots).
pub fn format_number(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);

    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push('.');
        }
        out.push(ch);
    }

    out
}

/// Formats a byte count with a binary unit.
pub fn format_bytes(n: u64) -> String {
    if n < 1024 {
        return format!("{} B", format_number(n));
    }

    let units = ["KB", "MB", "GB", "TB", "PB"];
    let mut value = n as f64;
    for (index, unit) in units.iter().enumerate() {
        value /= 1024.0;
        if value < 1024.0 || index == units.len() - 1 {
            return format!("{value:.1} {unit}");
        }
    }

    format!("{n} B")
}

pub fn format_system_time_short(time: Option<SystemTime>) -> String {
    match time {
        Some(time) => {
            let local: DateTime<Local> = time.into();
            local.format("%d/%m/%Y %H:%M").to_string()
        }
        None => "—".to_string(),
    }
}

pub fn format_datetime(datetime: &DateTime<Local>) -> String {
    datetime.format("%d/%m/%Y %H:%M:%S").to_string()
}

/// Formats an A4-equivalent page count with one decimal, normalizing
/// negative zero (which can appear when summing an empty set).
pub fn format_a4(pages: f64) -> String {
    let pages = if pages == 0.0 { 0.0 } else { pages };
    format!("{pages:.1}")
}

/// Cuts text to at most `max_chars` characters and appends an ellipsis when needed.
pub fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }

    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_grouped_by_three() {
        assert_eq!(format_number(0), "0");
        assert_eq!(format_number(999), "999");
        assert_eq!(format_number(1000), "1.000");
        assert_eq!(format_number(1234567), "1.234.567");
    }

    #[test]
    fn a4_values_never_show_negative_zero() {
        assert_eq!(format_a4(0.0), "0.0");
        assert_eq!(format_a4(-0.0), "0.0");
        assert_eq!(format_a4(2.04), "2.0");
        assert_eq!(format_a4(2.06), "2.1");
        assert_eq!(format_a4(12.0), "12.0");
    }

    #[test]
    fn bytes_use_readable_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1023), "1.023 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MB");
    }

    #[test]
    fn truncate_handles_unicode_and_short_text() {
        assert_eq!(truncate("xin chào", 20), "xin chào");
        assert_eq!(truncate("xin chào", 5), "xin …");
    }
}
