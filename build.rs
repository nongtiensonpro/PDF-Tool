//! Minimal build script: the application icon is embedded with
//! `include_bytes!`, so this only tells Cargo when to rebuild.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app.ico");
}
