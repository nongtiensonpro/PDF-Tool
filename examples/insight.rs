// Read one PDF (or every PDF in a folder) and print the offline insight:
// metadata, outline, word count, keywords and an extractive summary.
//
//   cargo run --release --example insight -- "C:\path\to\file.pdf"
//   cargo run --release --example insight -- "C:\Users\nongt\OneDrive\Desktop\TEST"

use pdf_tool::insight::analyze_pdf;
use std::path::Path;

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_else(|| {
        eprintln!("Usage: insight <file-or-folder>");
        std::process::exit(2);
    });
    let path = std::path::PathBuf::from(arg);
    let mut files = Vec::new();
    collect(&path, &mut files);
    files.sort();
    for file in files.iter().take(30) {
        println!("=== {} ===", file.display());
        match analyze_pdf(file) {
            Ok(insight) => {
                println!(
                    "pages={} text_pages={} words={} has_text={}",
                    insight.total_pages,
                    insight.pages_with_text,
                    insight.word_count,
                    insight.has_text
                );
                if let Some(title) = &insight.title {
                    println!("title: {title}");
                }
                if let Some(author) = &insight.author {
                    println!("author: {author}");
                }
                if let Some(subject) = &insight.subject {
                    println!("subject: {subject}");
                }
                if !insight.keywords.is_empty() {
                    println!("meta keywords: {}", insight.keywords.join(", "));
                }
                if let Some(creator) = &insight.creator {
                    println!("creator: {creator}");
                }
                if let Some(producer) = &insight.producer {
                    println!("producer: {producer}");
                }
                if let Some(date) = &insight.creation_date {
                    println!("created: {date}");
                }
                if !insight.outline.is_empty() {
                    println!(
                        "outline ({}): {}",
                        insight.outline.len(),
                        insight
                            .outline
                            .iter()
                            .take(5)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(" | ")
                    );
                }
                println!("about: {}", insight.about);
                if !insight.keywords_from_text.is_empty() {
                    let terms: Vec<String> = insight
                        .keywords_from_text
                        .iter()
                        .map(|(w, n)| format!("{w}({n})"))
                        .collect();
                    println!("top terms: {}", terms.join(", "));
                }
                for (i, sentence) in insight.summary.iter().enumerate() {
                    println!("summary[{}]: {}", i + 1, sentence);
                }
            }
            Err(err) => println!("ERROR: {err}"),
        }
        println!();
    }
}

fn collect(path: &Path, out: &mut Vec<std::path::PathBuf>) {
    if path.is_file() {
        if path
            .extension()
            .is_some_and(|ext| ext.to_string_lossy().eq_ignore_ascii_case("pdf"))
        {
            out.push(path.to_path_buf());
        }
        return;
    }
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            collect(&entry.path(), out);
        }
    }
}
