#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod backend;
#[cfg(windows)]
mod native;

#[cfg(windows)]
fn main() {
    native::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("WinJump requires Windows 11.");
    std::process::exit(1);
}
