use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaTools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub source_label: &'static str,
}

/// Creates a `Command` that executes directly without a shell and hides any console window.
pub fn command_no_window(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// Auto-discovers `ffmpeg.exe` and `ffprobe.exe` in priority order:
/// 1. Beside executable (`bin/`)
/// 2. `PATH`
/// 3. Shutter Encoder
/// 4. ShareX
pub fn discover_tools() -> Option<MediaTools> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
        && let Some(tools) = check_dir(&exe_dir.join("bin"), "Bundled (bin/)")
    {
        return Some(tools);
    }

    if let Some(tools) = discover_in_path() {
        return Some(tools);
    }

    for dir in shutter_encoder_dirs() {
        if let Some(tools) = check_dir(&dir, "Shutter Encoder") {
            return Some(tools);
        }
    }

    for dir in sharex_dirs() {
        if let Some(tools) = check_dir(&dir, "ShareX") {
            return Some(tools);
        }
    }

    None
}

fn check_dir(dir: &Path, source_label: &'static str) -> Option<MediaTools> {
    let ffmpeg = dir.join("ffmpeg.exe");
    let ffprobe = dir.join("ffprobe.exe");
    if ffmpeg.is_file() && ffprobe.is_file() {
        Some(MediaTools {
            ffmpeg,
            ffprobe,
            source_label,
        })
    } else {
        None
    }
}

fn discover_in_path() -> Option<MediaTools> {
    let path_var = std::env::var_os("PATH")?;
    let mut ffmpeg = None;
    let mut ffprobe = None;

    for dir in std::env::split_paths(&path_var) {
        if ffmpeg.is_none() {
            let candidate = dir.join("ffmpeg.exe");
            if candidate.is_file() {
                ffmpeg = Some(candidate);
            }
        }
        if ffprobe.is_none() {
            let candidate = dir.join("ffprobe.exe");
            if candidate.is_file() {
                ffprobe = Some(candidate);
            }
        }
        if let (Some(ff), Some(fp)) = (&ffmpeg, &ffprobe) {
            return Some(MediaTools {
                ffmpeg: ff.clone(),
                ffprobe: fp.clone(),
                source_label: "System PATH",
            });
        }
    }
    None
}

fn shutter_encoder_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        dirs.push(PathBuf::from(pf).join("Shutter Encoder").join("Library"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("Shutter Encoder").join("Library"));
    }
    dirs
}

fn sharex_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        dirs.push(
            PathBuf::from(profile)
                .join("Documents")
                .join("ShareX")
                .join("Tools"),
        );
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("ShareX").join("Tools"));
    }
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        dirs.push(PathBuf::from(pf).join("ShareX"));
    }
    dirs
}
