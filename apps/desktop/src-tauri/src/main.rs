#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! One program, three roles: the background engine (`--background`), the window (no
//! arguments) and the native messaging host (started by a browser).
mod browser;
mod control;
mod dropbox;
mod engine;
mod manager;
mod post;
mod process;
mod system;
mod ui;

const BACKGROUND: &str = "--background";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if browser::is_host_launch(&args) {
        browser::run_host(&args, BACKGROUND);
    } else if args.iter().any(|a| a == dropbox::FLAG) {
        dropbox::run();
    } else if args.iter().any(|a| a == BACKGROUND) {
        engine::run();
    } else {
        ui::run();
    }
}
