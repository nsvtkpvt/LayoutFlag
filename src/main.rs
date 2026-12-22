#![cfg_attr(feature = "gui", windows_subsystem = "windows")]
#[cfg(feature = "flags")]
mod audio;
mod config;
#[cfg(feature = "flags")]
mod flag;
mod input;
mod runtime;
mod storage;
#[cfg(not(feature = "gui"))]
fn main() -> std::io::Result<()> {
    runtime::cli::main()
}
#[cfg(feature = "gui")]
fn main() {
    runtime::main()
}
