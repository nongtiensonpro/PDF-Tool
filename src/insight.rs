//! Offline PDF insight: text extraction, document metadata, outline and a
//! small extractive summary.
//!
//! Everything is read locally with the same `pdf` crate the scanner uses,
//! so there are **no network calls and no OCR**. The extractor understands
//! both simple (WinAnsi) and CID / Identity-H fonts by honouring each
//! font's `ToUnicode` CMap. Files without extractable text (scans,
//! image-only PDFs) are reported explicitly instead of guessing.
//!
//! The summary is a lightweight extractive scorer (sentence frequency +
//! lead-position bonus), not a language model: it picks representative
//! sentences and pulls out recurring terms so the "this PDF is about…"
//! card always cites real text from the document.

use std::collections::HashMap;
use std::path::Path;

use pdf::content::Op;
use pdf::file::{File, FileOptions, NoCache, NoLog};
use pdf::font::{Font, FontData, ToUnicodeMap};
use pdf::object::{InfoDict, Resolve, Resources};
use pdf::primitive::{Date, Name};

/// The concrete reader type used throughout: uncached file over a byte buffer.
type PdfFile = File<Vec<u8>, NoCache, NoCache, NoLog>;

/// Upper bound for extracted characters per file: enough for a summary,
/// small enough that a 1500-page book cannot stall the scan.
const MAX_TEXT_CHARS: usize = 200_000;
/// Maximum number of characters kept per page when joining.
const MAX_PAGE_CHARS: usize = 12_000;

/// Everything the reader learned about one PDF.
#[derive(Clone, Debug, Default)]
pub struct DocumentInsight {
    /// Whether any text could be decoded from the content streams.
    pub has_text: bool,
    /// Extracted, cleaned text (possibly truncated at `MAX_TEXT_CHARS`).
    pub text: String,
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Vec<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub creation_date: Option<String>,
    pub mod_date: Option<String>,
    /// Top-level outline / bookmark entries, when the document has them.
    pub outline: Vec<String>,
    /// Extractive summary sentences, most informative first.
    pub summary: Vec<String>,
    /// Most frequent meaningful terms (already lower-cased).
    pub keywords_from_text: Vec<(String, u32)>,
    /// One-line Vietnamese description of what the file is about.
    pub about: String,
    /// Rough word count of the extracted text.
    pub word_count: usize,
    /// Pages that yielded at least some text (out of total pages).
    pub pages_with_text: u32,
    pub total_pages: u32,
    /// Tiêu đề tự nhận dạng từ cỡ chữ lớn nhất trang đầu (khi metadata thiếu).
    pub detected_title: Option<String>,
    /// Đề mục nhận dạng từ cỡ chữ (dự phòng khi PDF không có bookmark).
    pub detected_headings: Vec<String>,
}

impl DocumentInsight {
    /// `true` when the document carries a text layer and the reader could
    /// decode at least a little of it.
    pub fn is_textual(&self) -> bool {
        self.has_text && self.word_count > 0
    }
}

/// Reads a PDF end-to-end and builds the insight card. Best effort: pages
/// that fail to parse simply contribute no text instead of failing the file.
pub fn analyze_pdf(path: &Path) -> Result<DocumentInsight, String> {
    analyze_pdf_with_limit(path, u32::MAX)
}

/// Same as [`analyze_pdf`], but only reads the first `max_pages` content
/// pages. Used for the instant inline summary in the details panel; the
/// full dialog keeps reading the whole document.
pub fn analyze_pdf_with_limit(path: &Path, max_pages: u32) -> Result<DocumentInsight, String> {
    let document = FileOptions::uncached()
        .open(path)
        .map_err(|err| format!("Không mở được PDF: {err}"))?;

    let mut insight = DocumentInsight {
        total_pages: document.num_pages(),
        ..DocumentInsight::default()
    };

    if let Some(info) = &document.trailer.info_dict {
        apply_info(&mut insight, info);
    }

    insight.outline = collect_outline(&document);

    let mut text = String::new();
    let mut spans: Vec<Span> = Vec::new();
    let resolver = document.resolver();
    let last_page = insight.total_pages.min(max_pages);
    for index in 0..last_page {
        if text.len() >= MAX_TEXT_CHARS {
            break;
        }
        let Ok(page) = document.get_page(index) else {
            continue;
        };
        let page_text = extract_page_text(&page, &resolver, index == 0, &mut spans);
        if !page_text.trim().is_empty() {
            insight.pages_with_text += 1;
            if text.len() + page_text.len() > MAX_TEXT_CHARS {
                let remaining = MAX_TEXT_CHARS - text.len();
                text.push_str(&page_text[..remaining.min(page_text.len())]);
            } else {
                text.push_str(&page_text);
            }
            text.push('\n');
        }
    }

    insight.word_count = text.split_whitespace().count();
    insight.has_text = !text.trim().is_empty();
    insight.text = text;

    if insight.is_textual() {
        insight.detected_title = detect_title(&spans);
        insight.detected_headings = detect_headings(&spans);
        if insight.outline.is_empty() {
            insight.outline = insight.detected_headings.clone();
        }
        let (summary, keywords, about) = summarize(&insight);
        insight.summary = summary;
        insight.keywords_from_text = keywords;
        insight.about = about;
    } else {
        insight.about = if insight.total_pages > 0 {
            "Tệp không có lớp chữ (có thể là bản scan / ảnh). Cần OCR ngoài để đọc nội dung."
                .to_string()
        } else {
            "Tệp không có trang nào.".to_string()
        };
    }

    Ok(insight)
}

/// Copies the document information dictionary into the insight.
fn apply_info(insight: &mut DocumentInsight, info: &InfoDict) {
    let decode = |value: &pdf::primitive::PdfString| value.to_string_lossy().trim().to_string();
    insight.title = info.title.as_ref().map(decode).filter(|s| !s.is_empty());
    insight.author = info.author.as_ref().map(decode).filter(|s| !s.is_empty());
    insight.subject = info.subject.as_ref().map(decode).filter(|s| !s.is_empty());
    insight.creator = info.creator.as_ref().map(decode).filter(|s| !s.is_empty());
    insight.producer = info.producer.as_ref().map(decode).filter(|s| !s.is_empty());
    if let Some(keywords) = info.keywords.as_ref().map(decode) {
        insight.keywords = keywords
            .split([',', ';'])
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect();
    }
    insight.creation_date = info.creation_date.as_ref().map(format_date);
    insight.mod_date = info.mod_date.as_ref().map(format_date);
}

fn format_date(date: &Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
}

/// Collects top-level outline titles (bookmarks) if present.
fn collect_outline(document: &PdfFile) -> Vec<String> {
    let mut titles = Vec::new();
    let Some(outlines) = &document.get_root().outlines else {
        return titles;
    };
    let resolver = document.resolver();
    let mut node = outlines.first;
    while let Some(item_ref) = node {
        let Ok(item) = resolver.get(item_ref) else {
            break;
        };
        if let Some(title) = item
            .title
            .as_ref()
            .map(|t| t.to_string_lossy().trim().to_string())
        {
            if !title.is_empty() {
                titles.push(title);
            }
        }
        node = item.next;
        if titles.len() >= 40 {
            break;
        }
    }
    titles
}

/// One run of text drawn with the same font size. Sizes drive heading and
/// title detection without any layout engine.
#[derive(Clone, Debug)]
struct Span {
    text: String,
    size: f32,
    first_page: bool,
}

impl Span {
    fn chars(&self) -> usize {
        self.text.chars().count()
    }
}

/// Decodes the text-showing operators of one page into readable text,
/// recording one span per drawn chunk for heading detection.
fn extract_page_text(
    page: &pdf::object::Page,
    document: &impl Resolve,
    first_page: bool,
    spans: &mut Vec<Span>,
) -> String {
    let Some(content) = page.contents.as_ref() else {
        return String::new();
    };
    let Ok(ops) = content.operations(document) else {
        return String::new();
    };

    // Map font resource names to their ToUnicode tables once per page.
    let mut font_maps: HashMap<Name, Option<ToUnicodeMap>> = HashMap::new();
    let mut two_byte_fonts: std::collections::HashSet<Name> = std::collections::HashSet::new();
    if let Ok(resources) = page.resources() {
        load_font_maps(resources, document, &mut font_maps, &mut two_byte_fonts);
    }

    let mut current_font: Option<Name> = None;
    let mut current_size: f32 = 0.0;
    let mut page_text = String::new();
    // Emits one span per drawn chunk so heading detection sees font sizes.
    let emit = |decoded: &str, size: f32, page_text: &mut String, spans: &mut Vec<Span>| {
        if decoded.is_empty() {
            return;
        }
        page_text.push_str(decoded);
        if size > 0.0 {
            spans.push(Span {
                text: decoded.to_string(),
                size,
                first_page,
            });
        }
    };
    for op in ops {
        match op {
            Op::TextFont { name, size } => {
                current_font = Some(name);
                current_size = size;
            }
            Op::TextDraw { text } => {
                let decoded = decode_bytes(
                    text.as_bytes(),
                    current_font.as_ref(),
                    &font_maps,
                    &two_byte_fonts,
                );
                emit(&decoded, current_size, &mut page_text, spans);
            }
            Op::TextDrawAdjusted { array } => {
                for item in array {
                    match item {
                        pdf::content::TextDrawAdjusted::Text(text) => {
                            let decoded = decode_bytes(
                                text.as_bytes(),
                                current_font.as_ref(),
                                &font_maps,
                                &two_byte_fonts,
                            );
                            emit(&decoded, current_size, &mut page_text, spans);
                        }
                        // Negative kerning in a TJ array is how TeX and most
                        // word processors encode a word space.
                        pdf::content::TextDrawAdjusted::Spacing(amount) => {
                            if amount < -100.0 {
                                push_space(&mut page_text);
                            }
                        }
                    }
                }
            }
            // A vertical move or a new text object starts a new line.
            Op::MoveTextPosition { translation } => {
                if translation.y.abs() > 0.5 {
                    push_space(&mut page_text);
                }
            }
            Op::TextNewline | Op::SetTextMatrix { .. } | Op::BeginText => {
                push_space(&mut page_text);
            }
            _ => {}
        }
        if page_text.len() >= MAX_PAGE_CHARS {
            break;
        }
    }
    clean_text(&page_text)
}

/// Body size = the most common font size by character count.
fn body_size(spans: &[Span]) -> Option<f32> {
    let mut counts: HashMap<u32, usize> = HashMap::new();
    for span in spans {
        if span.size > 0.0 {
            *counts.entry(span.size.to_bits()).or_insert(0) += span.chars();
        }
    }
    counts
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(bits, _)| f32::from_bits(bits))
}

/// Largest first-page span in a sane title band: the document's visual
/// title. Huge stamps (arXiv headers, watermarks) are excluded by capping
/// the band, and body copy is excluded by requiring title-like casing.
fn detect_title(spans: &[Span]) -> Option<String> {
    let body = body_size(spans).unwrap_or(10.0);
    let mut candidates: Vec<&Span> = spans
        .iter()
        .filter(|span| span.first_page)
        .filter(|span| {
            let len = span.chars();
            (8..=200).contains(&len) && span.size >= body && span.size <= body * 4.0
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by(|a, b| {
        b.size
            .partial_cmp(&a.size)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    candidates
        .iter()
        .filter(|span| is_title_case(&clean_text(&span.text)))
        .take(5)
        .map(|span| clean_text(&span.text))
        .max_by_key(|title| title.chars().count())
}

/// `true` when most words start with an uppercase letter (or digit),
/// the usual shape of a real title as opposed to a sentence.
fn is_title_case(text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() < 2 {
        return false;
    }
    let titled = words
        .iter()
        .filter(|word| {
            word.chars()
                .next()
                .is_some_and(|c| c.is_uppercase() || c.is_numeric())
        })
        .count();
    titled * 2 >= words.len()
}

/// Distinct large spans in reading order: section headings.
fn detect_headings(spans: &[Span]) -> Vec<String> {
    let Some(body) = body_size(spans) else {
        return Vec::new();
    };
    let mut headings = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for span in spans {
        let cleaned = clean_text(&span.text);
        let len = cleaned.chars().count();
        if !(3..=150).contains(&len)
            || span
                .size
                .partial_cmp(&(body * 1.25))
                .is_none_or(|order| order == std::cmp::Ordering::Less)
        {
            continue;
        }
        let key = cleaned.to_lowercase();
        if seen.insert(key) {
            headings.push(cleaned);
        }
        if headings.len() >= 20 {
            break;
        }
    }
    headings
}

/// Appends a single space unless the buffer already ends in whitespace.
fn push_space(out: &mut String) {
    if !out.is_empty() && !out.ends_with(' ') && !out.ends_with('\n') {
        out.push(' ');
    }
}

/// Builds ToUnicode lookup tables and the set of 2-byte (CID) fonts for a
/// page's resource dictionary.
fn load_font_maps(
    resources: &Resources,
    document: &impl Resolve,
    font_maps: &mut HashMap<Name, Option<ToUnicodeMap>>,
    two_byte_fonts: &mut std::collections::HashSet<Name>,
) {
    for (name, lazy_font) in &resources.fonts {
        let Ok(font) = lazy_font.load(document) else {
            continue;
        };
        font_maps.insert(name.clone(), build_unicode_map(&font, document));
        if matches!(
            font.data,
            FontData::Type0(_) | FontData::CIDFontType0(_) | FontData::CIDFontType2(_)
        ) {
            two_byte_fonts.insert(name.clone());
        }
    }
}

/// Returns the font's ToUnicode map, checking the Type0 descendant too.
fn build_unicode_map(font: &Font, document: &impl Resolve) -> Option<ToUnicodeMap> {
    if let Some(Ok(map)) = font.to_unicode(document) {
        return Some(map);
    }
    if let FontData::Type0(type0) = &font.data {
        for descendant in &type0.descendant_fonts {
            let child: &Font = descendant;
            if let Some(Ok(map)) = child.to_unicode(document) {
                return Some(map);
            }
        }
    }
    None
}

/// Decodes a text-showing byte string using the current font's encoding.
fn decode_bytes(
    bytes: &[u8],
    font: Option<&Name>,
    font_maps: &HashMap<Name, Option<ToUnicodeMap>>,
    two_byte_fonts: &std::collections::HashSet<Name>,
) -> String {
    let map = font
        .and_then(|name| font_maps.get(name))
        .and_then(|m| m.as_ref());
    let is_cid = font.is_some_and(|name| two_byte_fonts.contains(name));

    // CID / Identity-H: two bytes per glyph index. Heuristic fallback: a
    // ToUnicode map with mostly zero high-bytes also means 2-byte encoding.
    let looks_two_byte = map.is_some()
        && bytes.len() >= 2
        && bytes.len().is_multiple_of(2)
        && bytes.iter().step_by(2).filter(|&&b| b == 0).count() * 4 >= bytes.len();
    if is_cid || looks_two_byte {
        let mut out = String::new();
        let mut i = 0;
        while i + 1 < bytes.len() {
            let code = u16::from_be_bytes([bytes[i], bytes[i + 1]]);
            if let Some(map) = map {
                if let Some(text) = map.get(code) {
                    out.push_str(text);
                }
            } else if code != 0 {
                // No ToUnicode: best-effort direct code point.
                if let Some(ch) = char::from_u32(code as u32) {
                    out.push(ch);
                }
            }
            i += 2;
        }
        return out;
    }

    // Simple 8-bit encoding: WinAnsi-ish with a ToUnicode override.
    let mut out = String::new();
    for &byte in bytes {
        let code = byte as u16;
        if let Some(map) = map {
            if let Some(text) = map.get(code) {
                out.push_str(text);
                continue;
            }
        }
        // WinAnsiEncoding fallback for the Latin range; control bytes → space.
        match byte {
            0x20..=0x7e => out.push(byte as char),
            0xa0..=0xff => out.push(byte as char),
            b'\n' | b'\r' | b'\t' => out.push(' '),
            _ => out.push(' '),
        }
    }
    out
}

/// Collapses whitespace and strips control characters from extracted text.
fn clean_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_space = false;
    for ch in raw.chars() {
        if ch.is_control() && ch != '\n' && ch != '\t' {
            continue;
        }
        if ch.is_whitespace() {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(ch);
            last_space = false;
        }
    }
    out.trim().to_string()
}

/* ------------------------------------------------------------------------- */
/* Extractive summary                                                        */
/* ------------------------------------------------------------------------- */

/// Splits text into sentences and scores them by term frequency plus a
/// lead-position bonus, then diversifies with maximal marginal relevance so
/// the three picks do not all say the same thing.
fn summarize(insight: &DocumentInsight) -> (Vec<String>, Vec<(String, u32)>, String) {
    let mut keywords = top_phrases(&insight.text, 4);
    keywords.extend(top_terms(&insight.text, 6));
    keywords.truncate(10);
    let sentences = split_sentences(&insight.text);
    let mut summary = Vec::new();

    if sentences.is_empty() {
        let about = describe(insight, &keywords);
        return (summary, keywords, about);
    }

    let mut scored: Vec<(f32, usize)> = Vec::new();
    for (index, sentence) in sentences.iter().enumerate() {
        scored.push((
            sentence_score(sentence, &keywords, index, sentences.len()),
            index,
        ));
    }
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

    // MMR: greedily take high-relevance sentences that add new words.
    let mut picked: Vec<usize> = Vec::new();
    let candidates: Vec<usize> = scored.iter().take(40).map(|(_, i)| *i).collect();
    for _ in 0..3 {
        let mut best: Option<(f32, usize)> = None;
        for candidate in &candidates {
            if picked.contains(candidate) {
                continue;
            }
            let redundancy = picked
                .iter()
                .map(|chosen| sentence_overlap(sentences[*chosen], sentences[*candidate]))
                .fold(0.0f32, f32::max);
            let gain = 0.7 * relevance_of(*candidate, &scored) - 3.0 * redundancy;
            if best.is_none_or(|(best_gain, _)| gain > best_gain) {
                best = Some((gain, *candidate));
            }
        }
        match best {
            Some((_, index)) => picked.push(index),
            None => break,
        }
    }
    // Deterministic fallback: top relevance order when MMR picks nothing.
    if picked.is_empty() {
        picked = scored.iter().take(3).map(|(_, i)| *i).collect();
    }
    picked.sort_unstable();
    for index in picked {
        summary.push(sentences[index].trim().to_string());
    }

    let about = describe(insight, &keywords);
    (summary, keywords, about)
}

/// Relevance score of a sentence index from the precomputed ranking.
fn relevance_of(index: usize, scored: &[(f32, usize)]) -> f32 {
    scored
        .iter()
        .find(|(_, i)| *i == index)
        .map(|(score, _)| *score)
        .unwrap_or(0.0)
}

/// Jaccard overlap of the two sentences' content words (0 = disjoint).
fn sentence_overlap(first: &str, second: &str) -> f32 {
    let words = |sentence: &str| -> std::collections::HashSet<String> {
        sentence
            .to_lowercase()
            .split_whitespace()
            .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
            .filter(|w| w.len() >= 3 && !w.chars().all(|c| c.is_ascii_digit()))
            .collect()
    };
    let left = words(first);
    let right = words(second);
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let shared = left.intersection(&right).count() as f32;
    let union = left.union(&right).count() as f32;
    shared / union.max(1.0)
}

/// Frequent adjacent word pairs ("machine learning") rank above single words.
fn top_phrases(text: &str, limit: usize) -> Vec<(String, u32)> {
    let tokens: Vec<String> = text
        .split_whitespace()
        .map(|raw| {
            raw.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|word| word.len() >= 3 && !is_stop_word(word))
        .collect();
    let mut freq: HashMap<String, u32> = HashMap::new();
    for pair in tokens.windows(2) {
        if pair[0] == pair[1] {
            continue;
        }
        *freq.entry(format!("{} {}", pair[0], pair[1])).or_insert(0) += 1;
    }
    let mut phrases: Vec<(String, u32)> =
        freq.into_iter().filter(|(_, count)| *count >= 2).collect();
    phrases.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    phrases.truncate(limit);
    phrases
}

/// One-line "this PDF is about …" built from the document's own terms.
/// Prefers the metadata title, then the visually detected title, so the
/// line reads like a human summary instead of a keyword dump.
fn describe(insight: &DocumentInsight, keywords: &[(String, u32)]) -> String {
    let words: Vec<&str> = keywords.iter().take(5).map(|(w, _)| w.as_str()).collect();
    let topic = if words.is_empty() {
        "nội dung chữ".to_string()
    } else {
        words.join(", ")
    };
    if let Some(title) = &insight.title {
        return format!("Tài liệu về “{title}”. Chủ đề nổi bật: {topic}.");
    }
    if let Some(title) = &insight.detected_title {
        return format!("Tài liệu “{title}” nói về: {topic}.");
    }
    let lead = split_sentences(&insight.text)
        .first()
        .map(|s| s.trim())
        .unwrap_or("");
    if lead.len() > 12 {
        format!(
            "Chủ đề nổi bật: {topic}. Mở đầu: “{}”",
            truncate_chars(lead, 160)
        )
    } else {
        format!("Chủ đề nổi bật: {topic}.")
    }
}

/// Ranks terms by frequency after dropping stop words and very short tokens.
fn top_terms(text: &str, limit: usize) -> Vec<(String, u32)> {
    let mut freq: HashMap<String, u32> = HashMap::new();
    for raw in text.split_whitespace() {
        let word = raw
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        if word.len() < 3 || word.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if is_stop_word(&word) {
            continue;
        }
        *freq.entry(word).or_insert(0) += 1;
    }
    let mut terms: Vec<(String, u32)> = freq.into_iter().collect();
    terms.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    terms.truncate(limit);
    terms
}

/// A sentence's score: keyword hits plus a small bonus for early sentences.
fn sentence_score(sentence: &str, keywords: &[(String, u32)], index: usize, total: usize) -> f32 {
    let lower = sentence.to_lowercase();
    let mut score = 0.0;
    for (term, weight) in keywords {
        if lower.contains(term) {
            score += *weight as f32;
        }
    }
    // Prefer medium-length sentences and the opening of the document.
    let len = sentence.len();
    if (40..=400).contains(&len) {
        score += 5.0;
    }
    if index < 3 {
        score += 8.0 - index as f32 * 2.0;
    } else if (index as f32) / (total.max(1) as f32) < 0.15 {
        score += 2.0;
    }
    score
}

/// Very small sentence splitter (period / question / exclamation + space).
fn split_sentences(text: &str) -> Vec<&str> {
    let mut sentences = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if (ch == '.' || ch == '!' || ch == '?' || ch == '\n')
            && (i + 1 == bytes.len() || (bytes[i + 1] as char).is_whitespace())
        {
            let piece = text[start..i].trim();
            if piece.split_whitespace().count() >= 4 {
                sentences.push(piece);
            }
            start = i + 1;
        }
        i += 1;
    }
    let tail = text[start..].trim();
    if tail.split_whitespace().count() >= 4 {
        sentences.push(tail);
    }
    sentences
}

fn is_stop_word(word: &str) -> bool {
    const STOP: &[&str] = &[
        "the",
        "and",
        "for",
        "are",
        "with",
        "this",
        "that",
        "from",
        "have",
        "has",
        "was",
        "were",
        "will",
        "can",
        "not",
        "but",
        "all",
        "each",
        "their",
        "there",
        "which",
        "when",
        "where",
        "what",
        "your",
        "our",
        "its",
        "his",
        "her",
        "they",
        "them",
        "these",
        "those",
        "been",
        "being",
        "more",
        "most",
        "other",
        "some",
        "such",
        "only",
        "than",
        "then",
        "into",
        "over",
        "also",
        "very",
        "just",
        "about",
        "between",
        "through",
        "during",
        "before",
        "after",
        "above",
        "below",
        "under",
        "again",
        "further",
        "once",
        "here",
        "out",
        "off",
        "too",
        "same",
        "own",
        "does",
        "did",
        "doing",
        "while",
        "against",
        "because",
        "until",
        "upon",
        "per",
        "via",
        "và",
        "của",
        "là",
        "cho",
        "với",
        "các",
        "một",
        "trong",
        "được",
        "có",
        "không",
        "người",
        "này",
        "đó",
        "khi",
        "như",
        "từ",
        "đến",
        "về",
        "theo",
        "trên",
        "dưới",
        "nên",
        "sẽ",
        "bạn",
        "những",
        "chúng",
        "hãy",
        "thể",
        "sự",
        "mình",
        "cũng",
        "vì",
        "làm",
        "nếu",
        "rất",
        "còn",
        "đã",
        "đang",
        "lại",
        "hay",
        "thì",
        "mà",
        "nhiều",
        "nhất",
        "tôi",
        "ta",
        "họ",
        "anh",
        "chị",
        "em",
        "ông",
        "bà",
        "việc",
        "điều",
        "cách",
        "sau",
        "trước",
        "giữa",
        "cùng",
        "you",
        "your",
        "yours",
        "we",
        "our",
        "ours",
        "can",
        "use",
        "using",
        "used",
        "let",
        "see",
        "https",
        "http",
        "www",
        "com",
        "org",
        "net",
        "thuviensach",
    ];
    STOP.contains(&word)
}

/// Truncates a string at a character boundary.
fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out = text.chars().take(max).collect::<String>();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_simple_latin_bytes() {
        let maps = HashMap::new();
        let cids = std::collections::HashSet::new();
        assert_eq!(decode_bytes(b"Hello", None, &maps, &cids), "Hello");
    }

    #[test]
    fn decodes_cid_with_unicode_map() {
        let mut map = ToUnicodeMap::new();
        map.insert(0x0041, "A".into());
        map.insert(0x1EA1, "ạ".into());
        let mut maps = HashMap::new();
        let name: Name = "F1".into();
        maps.insert(name.clone(), Some(map));
        let mut cids = std::collections::HashSet::new();
        cids.insert(name.clone());
        let bytes = [0x00, 0x41, 0x1e, 0xa1];
        assert_eq!(decode_bytes(&bytes, Some(&name), &maps, &cids), "Aạ");
    }

    #[test]
    fn clean_text_collapses_whitespace() {
        assert_eq!(clean_text("  a   b\tc  "), "a b c");
    }

    #[test]
    fn summarize_picks_relevant_sentences_and_terms() {
        let insight = DocumentInsight {
            text: "The transformer model uses self attention to process sequences. Self attention lets the model relate different positions of a single sequence. Other unrelated sentence about cooking rice and vegetables. The transformer achieves state of the art translation quality.".to_string(),
            ..DocumentInsight::default()
        };
        let (summary, keywords, about) = summarize(&insight);
        assert!(!summary.is_empty());
        assert!(keywords.iter().any(|(word, _)| word == "attention"));
        assert!(about.contains("attention"));
    }

    #[test]
    fn stop_words_are_ignored_in_terms() {
        let terms = top_terms("the and for attention attention model", 5);
        assert!(!terms.iter().any(|(word, _)| word == "the"));
        assert!(terms.iter().any(|(word, _)| word == "attention"));
    }

    #[test]
    fn split_sentences_requires_a_few_words() {
        let sentences =
            split_sentences("Short. This is a longer sentence with enough words. Tiny.");
        assert!(sentences.iter().any(|s| s.contains("longer sentence")));
    }

    #[test]
    fn mmr_summary_avoids_repeating_the_same_sentence() {
        let insight = DocumentInsight {
            text: "The transformer model uses self attention for translation tasks. Apple growers harvest fruit in the autumn season here. Neural networks learn patterns from large data collections. Databases store rows and answer queries with indexes. Gardening needs sunlight water and good soil daily.".to_string(),
            ..DocumentInsight::default()
        };
        let (summary, _, _) = summarize(&insight);
        assert_eq!(summary.len(), 3);
        // The summary must cover more than a single topic.
        let joined = summary.join(" ").to_lowercase();
        assert!(joined.contains("transformer") || joined.contains("neural"));
    }

    #[test]
    fn top_phrases_finds_repeated_bigrams() {
        let phrases = top_phrases(
            "machine learning helps. machine learning wins. cooking rice daily.",
            4,
        );
        assert!(phrases
            .iter()
            .any(|(phrase, _)| phrase == "machine learning"));
    }

    #[test]
    fn title_and_headings_come_from_font_sizes() {
        let spans = vec![
            Span {
                text: "Body copy here and more".to_string(),
                size: 11.0,
                first_page: true,
            },
            Span {
                text: "HUGE STAMP".to_string(),
                size: 60.0,
                first_page: true,
            },
            Span {
                text: "Big Document Title".to_string(),
                size: 24.0,
                first_page: true,
            },
            Span {
                text: "Chapter One".to_string(),
                size: 16.0,
                first_page: false,
            },
            Span {
                text: "more body text here again".to_string(),
                size: 11.0,
                first_page: false,
            },
            Span {
                text: "yet more body copy text".to_string(),
                size: 11.0,
                first_page: false,
            },
        ];
        assert_eq!(detect_title(&spans).as_deref(), Some("Big Document Title"));
        let headings = detect_headings(&spans);
        assert!(headings.iter().any(|h| h == "Chapter One"));
        assert!(!headings.iter().any(|h| h == "Body copy here and more"));
    }
}
