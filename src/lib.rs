//! Core (non-GUI) logic for PDF Tool.
//!
//! The binary crate in `main.rs` builds the Windows interface on top of these
//! modules. Keeping scanning and reporting here makes them easy to test without
//! opening a window.

pub mod crash_log;
pub mod history;
pub mod insight;
pub mod report;
pub mod scan;
pub mod settings;
pub mod util;
