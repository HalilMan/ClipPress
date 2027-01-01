#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod media;
mod ui;
mod win32;

use std::path::PathBuf;
use windows_reactor::App;

fn main() {
    let initial_file = std::env::args_os().nth(1).map(PathBuf::from);
    if let Err(err) = App::run_component::<ui::ClipPressApp>(initial_file) {
        eprintln!("ClipPress failed to start: {err}");
    }
}
