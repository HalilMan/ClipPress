#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod media;
mod ui;
mod win32;

use std::path::PathBuf;
use windows_reactor::App;

fn log_last_error(kind: &str, detail: &str) {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("ClipPress");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }

    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "<unknown>".to_string());
    let args: Vec<String> = std::env::args_os()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

    let report = format!("kind: {kind}\nexe: {exe}\nargs: {args:?}\nerror: {detail}\n");
    let _ = std::fs::write(dir.join("last_error.log"), report);
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        let location = info
            .location()
            .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
            .unwrap_or_else(|| "<unknown>".to_string());
        log_last_error("panic", &format!("{payload} at {location}"));
        previous(info);
    }));
}

fn main() {
    install_panic_hook();
    let initial_file = std::env::args_os().nth(1).map(PathBuf::from);
    if let Err(err) = App::run_component::<ui::ClipPressApp>(initial_file) {
        log_last_error("startup", &err.to_string());
        eprintln!("ClipPress failed to start: {err}");
    }
}
