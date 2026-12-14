#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cli;
mod ui;

use std::path::PathBuf;

fn main() {
    pdf_tool::crash_log::install_panic_hook();

    let raw: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();

    match cli::parse_args(&raw) {
        Ok(Some(options)) => {
            std::process::exit(cli::run_scan_cli(&options));
        }
        Ok(None) => {
            // GUI mode: an optional bare folder argument preselects a folder.
            let initial_folder = raw.first().map(PathBuf::from);
            ui::run(initial_folder);
        }
        Err(message) => {
            // `--help` also arrives here; print it and exit successfully.
            if message.starts_with("PDF Tool") {
                println!("{message}");
                std::process::exit(0);
            }
            eprintln!("{message}");
            std::process::exit(1);
        }
    }
}
