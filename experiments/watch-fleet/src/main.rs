#[cfg(any(target_os = "linux", target_os = "macos"))]
extern crate kui_value as kui_core;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod host;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use host::{main, modules, ops, simulator};

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn main() {
    eprintln!("kui-watch-fleet runs on Linux and macOS");
    std::process::exit(1);
}
