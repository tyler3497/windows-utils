#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Err(err) = windows_utils_lib::run() {
        eprintln!("Windows Utils failed to start: {err}");
        std::process::exit(1);
    }
}
