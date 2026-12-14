//! Core (non-GUI) logic for DemPDF.
//!
//! The binary crate in `main.rs` builds the Windows interface on top of these
//! modules. Keeping scanning and reporting here makes them easy to test without
//! opening a window.

pub mod report;
pub mod scan;
pub mod settings;
pub mod util;
