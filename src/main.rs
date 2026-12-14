#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ui;

use std::path::PathBuf;

fn main() {
    let initial_folder = std::env::args_os().nth(1).map(PathBuf::from);
    ui::run(initial_folder);
}
