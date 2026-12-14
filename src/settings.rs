//! Small JSON-backed user settings stored under `%APPDATA%\PDF Tool`.
//!
//! The file format is intentionally tiny (a flat object of strings, booleans
//! and integers) so no extra serialization dependency is needed, and the
//! scanner and report modules stay independent from the GUI.

use std::fmt::Write as FmtWrite;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const DEFAULT_WINDOW_WIDTH: i32 = 1200;
pub const DEFAULT_WINDOW_HEIGHT: i32 = 700;
pub const MIN_WINDOW_WIDTH: i32 = 1120;
pub const MIN_WINDOW_HEIGHT: i32 = 640;
const MAX_WINDOW_SIDE: i32 = 10_000;

const SETTINGS_VERSION: i32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Folder selected in the previous session, if it still exists.
    pub last_folder: Option<PathBuf>,
    /// Whether the "include subfolders" checkbox was checked.
    pub recursive: bool,
    /// Normal (restored) window size in logical pixels, independent of DPI.
    pub window_width: i32,
    pub window_height: i32,
    /// Whether the window was maximized when it was last closed.
    pub maximized: bool,
    /// Whether the exported HTML report is opened in the default browser.
    pub open_report_after_export: bool,
    /// Whether rows use near-black text for maximum readability.
    pub high_contrast: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            last_folder: None,
            recursive: true,
            window_width: DEFAULT_WINDOW_WIDTH,
            window_height: DEFAULT_WINDOW_HEIGHT,
            maximized: false,
            open_report_after_export: true,
            high_contrast: false,
        }
    }
}

/// `%APPDATA%\PDF Tool\settings.json`, with reasonable fallbacks when the
/// environment variables are missing.
pub fn settings_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|value| !value.is_empty())
                .map(|profile| PathBuf::from(profile).join("AppData").join("Roaming"))
        })
        .unwrap_or_else(std::env::temp_dir);

    base.join("PDF Tool").join("settings.json")
}

/// Previous `%APPDATA%\DemPDF\settings.json` location, kept only to migrate
/// settings the first time the renamed application starts.
fn legacy_settings_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|value| !value.is_empty())
                .map(|profile| PathBuf::from(profile).join("AppData").join("Roaming"))
        })
        .unwrap_or_else(std::env::temp_dir);

    base.join("DemPDF").join("settings.json")
}

/// Loads the settings from the default location, falling back to defaults
/// when the file does not exist or cannot be parsed. Settings saved by the
/// previous `DemPDF` name are migrated automatically on first launch.
pub fn load() -> Settings {
    let path = settings_path();
    if path.exists() {
        return load_from(&path);
    }

    let legacy = legacy_settings_path();
    if legacy != path && legacy.exists() {
        let migrated = load_from(&legacy);
        // Best effort: keep running with the old values even if the copy fails.
        let _ = save_to(&path, &migrated);
        return migrated;
    }

    Settings::default()
}

/// Saves the settings to the default location.
pub fn save(settings: &Settings) -> io::Result<()> {
    save_to(&settings_path(), settings)
}

/// Loads settings from `path`. A missing, unreadable or corrupt file yields
/// the defaults so a damaged file never prevents the application from starting.
pub fn load_from(path: &Path) -> Settings {
    let Ok(content) = fs::read_to_string(path) else {
        return Settings::default();
    };

    parse_settings(&content).unwrap_or_default()
}

/// Writes the settings to `path`, creating parent directories as needed.
pub fn save_to(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    fs::write(path, serialize_settings(settings))
}

fn serialize_settings(settings: &Settings) -> String {
    let last_folder = match &settings.last_folder {
        Some(folder) => format!("\"{}\"", escape_json(&folder.to_string_lossy())),
        None => "null".to_string(),
    };
    let (window_width, window_height) =
        sanitize_size(settings.window_width, settings.window_height);

    format!(
        "{{\n  \"version\": {SETTINGS_VERSION},\n  \"last_folder\": {last_folder},\n  \"recursive\": {},\n  \"window_width\": {window_width},\n  \"window_height\": {window_height},\n  \"maximized\": {},\n  \"open_report_after_export\": {},\n  \"high_contrast\": {}\n}}\n",
        settings.recursive,
        settings.maximized,
        settings.open_report_after_export,
        settings.high_contrast
    )
}

fn sanitize_size(width: i32, height: i32) -> (i32, i32) {
    (
        width.clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_SIDE),
        height.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_SIDE),
    )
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
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            ch => out.push(ch),
        }
    }
    out
}

fn parse_settings(content: &str) -> Option<Settings> {
    let mut parser = Parser::new(content);
    let mut settings = Settings::default();

    parser.expect(b'{')?;
    parser.skip_whitespace();

    if parser.peek() == Some(b'}') {
        parser.bump();
        return Some(settings);
    }

    loop {
        parser.skip_whitespace();
        let key = parser.parse_string()?;
        parser.skip_whitespace();
        parser.expect(b':')?;
        parser.skip_whitespace();

        match key.as_str() {
            "last_folder" => {
                if parser.peek() == Some(b'"') {
                    let value = parser.parse_string()?;
                    settings.last_folder = (!value.is_empty()).then(|| PathBuf::from(value));
                } else {
                    parser.parse_null()?;
                    settings.last_folder = None;
                }
            }
            "recursive" => settings.recursive = parser.parse_bool()?,
            "window_width" => {
                let value = parser.parse_integer()?;
                settings.window_width = to_dimension(value, MIN_WINDOW_WIDTH);
            }
            "window_height" => {
                let value = parser.parse_integer()?;
                settings.window_height = to_dimension(value, MIN_WINDOW_HEIGHT);
            }
            "maximized" => settings.maximized = parser.parse_bool()?,
            "open_report_after_export" => {
                settings.open_report_after_export = parser.parse_bool()?
            }
            "high_contrast" => settings.high_contrast = parser.parse_bool()?,
            "version" => {
                let _ = parser.parse_integer()?;
            }
            _ => parser.skip_value()?,
        }

        parser.skip_whitespace();
        match parser.peek()? {
            b',' => {
                parser.bump();
            }
            b'}' => {
                parser.bump();
                break;
            }
            _ => return None,
        }
    }

    parser.skip_whitespace();
    if parser.peek().is_some() {
        return None;
    }

    Some(settings)
}

fn to_dimension(value: i64, minimum: i32) -> i32 {
    value.clamp(minimum as i64, MAX_WINDOW_SIDE as i64) as i32
}

struct Parser<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Parser<'a> {
    fn new(content: &'a str) -> Self {
        Self {
            bytes: content.as_bytes(),
            position: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    fn bump(&mut self) {
        self.position += 1;
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.bump();
        }
    }

    fn expect(&mut self, byte: u8) -> Option<()> {
        (self.peek() == Some(byte)).then(|| self.bump())
    }

    fn parse_null(&mut self) -> Option<()> {
        self.literal("null").map(|_| ())
    }

    fn literal(&mut self, word: &str) -> Option<()> {
        if self.bytes[self.position..].starts_with(word.as_bytes()) {
            self.position += word.len();
            Some(())
        } else {
            None
        }
    }

    fn parse_bool(&mut self) -> Option<bool> {
        if self.peek() == Some(b't') {
            self.literal("true").map(|_| true)
        } else {
            self.literal("false").map(|_| false)
        }
    }

    fn parse_integer(&mut self) -> Option<i64> {
        let start = self.position;
        if self.peek() == Some(b'-') {
            self.bump();
        }
        let digits_start = self.position;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.bump();
        }
        if self.position == digits_start {
            return None;
        }
        std::str::from_utf8(&self.bytes[start..self.position])
            .ok()?
            .parse()
            .ok()
    }

    fn parse_string(&mut self) -> Option<String> {
        self.expect(b'"')?;
        let mut out = String::new();

        loop {
            let byte = self.peek()?;
            self.bump();
            match byte {
                b'"' => return Some(out),
                b'\\' => {
                    let escaped = self.peek()?;
                    self.bump();
                    match escaped {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let first = self.parse_hex4()?;
                            let code = if (0xD800..=0xDBFF).contains(&first) {
                                self.expect(b'\\')?;
                                self.expect(b'u')?;
                                let second = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&second) {
                                    return None;
                                }
                                0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)
                            } else {
                                first
                            };
                            out.push(char::from_u32(code)?);
                        }
                        _ => return None,
                    }
                }
                byte if byte < 0x20 => return None,
                byte if byte < 0x80 => out.push(byte as char),
                _ => {
                    // Multi-byte UTF-8 sequence: step back and decode the char.
                    self.position -= 1;
                    let rest = std::str::from_utf8(&self.bytes[self.position..]).ok()?;
                    let ch = rest.chars().next()?;
                    out.push(ch);
                    self.position += ch.len_utf8();
                }
            }
        }
    }

    fn parse_hex4(&mut self) -> Option<u32> {
        if self.position + 4 > self.bytes.len() {
            return None;
        }
        let text = std::str::from_utf8(&self.bytes[self.position..self.position + 4]).ok()?;
        self.position += 4;
        u32::from_str_radix(text, 16).ok()
    }

    /// Skips a JSON value this version does not understand.
    fn skip_value(&mut self) -> Option<()> {
        match self.peek()? {
            b'"' => self.parse_string().map(|_| ()),
            b't' | b'f' => self.parse_bool().map(|_| ()),
            b'n' => self.parse_null(),
            b'-' | b'0'..=b'9' => self.skip_number(),
            b'[' | b'{' => self.skip_nested(),
            _ => None,
        }
    }

    fn skip_number(&mut self) -> Option<()> {
        while matches!(
            self.peek(),
            Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
        ) {
            self.bump();
        }
        Some(())
    }

    fn skip_nested(&mut self) -> Option<()> {
        let open = self.peek()?;
        let close = match open {
            b'[' => b']',
            b'{' => b'}',
            _ => return None,
        };
        let mut depth = 0usize;

        loop {
            self.skip_whitespace();
            let byte = self.peek()?;
            match byte {
                b'"' => {
                    self.parse_string()?;
                }
                b'{' | b'[' => {
                    depth += 1;
                    self.bump();
                }
                b'}' | b']' => {
                    depth = depth.checked_sub(1)?;
                    self.bump();
                    if depth == 0 {
                        return (byte == close).then_some(());
                    }
                }
                _ => self.bump(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_file(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir()
            .join(format!(
                "pdf-tool-settings-test-{label}-{}-{nanos}",
                std::process::id()
            ))
            .join("settings.json")
    }

    #[test]
    fn defaults_are_sensible() {
        let settings = Settings::default();
        assert_eq!(settings.last_folder, None);
        assert!(settings.recursive);
        assert_eq!(settings.window_width, DEFAULT_WINDOW_WIDTH);
        assert_eq!(settings.window_height, DEFAULT_WINDOW_HEIGHT);
        assert!(!settings.maximized);
        assert!(settings.open_report_after_export);
        assert!(!settings.high_contrast);
    }

    #[test]
    fn settings_round_trip_through_file() {
        let path = temp_file("roundtrip");
        let settings = Settings {
            last_folder: Some(PathBuf::from("D:\\Tài liệu\\Báo cáo \"tháng 12\"\ttab")),
            recursive: false,
            window_width: 1400,
            window_height: 820,
            maximized: true,
            open_report_after_export: false,
            high_contrast: true,
        };

        save_to(&path, &settings).unwrap();
        let loaded = load_from(&path);

        assert_eq!(loaded, settings);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn serialized_text_escapes_control_characters_and_quotes() {
        let settings = Settings {
            last_folder: Some(PathBuf::from("a\"b\\c\n\t\u{0001}")),
            ..Settings::default()
        };

        let text = serialize_settings(&settings);
        assert!(text.contains(r#""a\"b\\c\n\t\u0001""#));
        assert_eq!(parse_settings(&text).unwrap(), settings);
    }

    #[test]
    fn missing_or_corrupt_files_fall_back_to_defaults() {
        let missing = temp_file("missing");
        assert_eq!(load_from(&missing), Settings::default());

        let path = temp_file("corrupt");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        for content in [
            "",
            "not json",
            "{\"recursive\": tru",
            "{\"recursive\": true,}",
            "[]",
            "{\"last_folder\": \"unterminated",
            "{\"last_folder\": \"\"} trailing",
        ] {
            fs::write(&path, content).unwrap();
            assert_eq!(load_from(&path), Settings::default(), "content: {content}");
        }
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn unknown_keys_and_partial_files_are_tolerated() {
        let content = r#"{
            "last_folder": "C:\\Tài liệu",
            "future_option": {"nested": [1, 2, {"a": "b"}]},
            "recursive": false,
            "window_width": 1500,
            "ratio": 1.5,
            "maximized": true
        }"#;

        let settings = parse_settings(content).unwrap();
        assert_eq!(settings.last_folder, Some(PathBuf::from(r"C:\Tài liệu")));
        assert!(!settings.recursive);
        assert_eq!(settings.window_width, 1500);
        assert_eq!(settings.window_height, DEFAULT_WINDOW_HEIGHT);
        assert!(settings.maximized);
        assert!(settings.open_report_after_export);
        assert!(!settings.high_contrast);
    }

    #[test]
    fn window_dimensions_are_clamped() {
        let content = r#"{"window_width": 100, "window_height": 999999}"#;
        let settings = parse_settings(content).unwrap();
        assert_eq!(settings.window_width, MIN_WINDOW_WIDTH);
        assert_eq!(settings.window_height, MAX_WINDOW_SIDE);
    }

    #[test]
    fn unicode_surrogate_pairs_are_decoded() {
        let content = r#"{"last_folder": "C:\\Demo \ud83d\udcc4"}"#;
        let settings = parse_settings(content).unwrap();
        assert_eq!(settings.last_folder, Some(PathBuf::from("C:\\Demo 📄")));
    }

    #[test]
    fn default_location_is_under_the_app_data_folder() {
        let path = settings_path();
        assert_eq!(path.file_name().unwrap(), "settings.json");
        assert_eq!(path.parent().unwrap().file_name().unwrap(), "PDF Tool");
    }

    #[test]
    fn legacy_location_is_kept_for_migration() {
        let legacy = legacy_settings_path();
        assert_eq!(legacy.file_name().unwrap(), "settings.json");
        assert_eq!(legacy.parent().unwrap().file_name().unwrap(), "DemPDF");
        assert_ne!(legacy, settings_path());
    }
}
