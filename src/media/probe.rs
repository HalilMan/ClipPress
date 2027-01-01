use crate::media::planner::FAST_PATH_MAX_BYTES;
use crate::media::tools::command_no_window;
use crate::win32::clipboard::normalize_verbatim_path;
use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const FILE_SHARE_READ: u32 = 0x0000_0001;

#[derive(Clone, Debug, PartialEq)]
pub struct VideoInfo {
    pub canonical_path: PathBuf,
    pub duration_secs: f64,
    pub width: u32,
    pub height: u32,
    pub video_codec: String,
    pub file_size_bytes: u64,
}

impl VideoInfo {
    pub fn file_size_mb(&self) -> f64 {
        self.file_size_bytes as f64 / 1_000_000.0
    }

    /// Fast-path: already <= 19.5 MB and H.264 `.mp4`.
    pub fn is_fast_path_eligible(&self) -> bool {
        let is_mp4 = self
            .canonical_path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"));
        self.file_size_bytes <= FAST_PATH_MAX_BYTES
            && is_mp4
            && self.video_codec.eq_ignore_ascii_case("h264")
    }
}

/// Validates input existence, non-zero size, non-write-locked status, canonicalizes the path
/// to prevent `-` CLI flag injection, and probes video stream metadata via `ffprobe`.
pub fn probe_video(ffprobe: &Path, raw_path: &Path) -> Result<VideoInfo, String> {
    if !raw_path.exists() {
        return Err(format!("File does not exist: {}", raw_path.display()));
    }

    let canonical_path = normalize_verbatim_path(
        &std::fs::canonicalize(raw_path)
            .map_err(|err| format!("Failed to resolve input path: {err}"))?,
    );

    let metadata = std::fs::metadata(&canonical_path)
        .map_err(|err| format!("Failed to read file metadata: {err}"))?;
    if !metadata.is_file() {
        return Err("Selected path is not a file.".to_string());
    }

    let file_size_bytes = metadata.len();
    if file_size_bytes == 0 {
        return Err("Video file is empty (0 bytes).".to_string());
    }

    // Open with FILE_SHARE_READ only: succeeds on read-only files, fails if another process
    // currently holds an active write handle (for example, an in-progress recording).
    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&canonical_path)
        .map_err(|_| {
            "File is currently open for writing by another program. Finish saving or recording first."
                .to_string()
        })?;

    let output = command_no_window(ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,width,height:format=duration",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(&canonical_path)
        .output()
        .map_err(|err| format!("Failed to run ffprobe: {err}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            "Not a valid or supported video file.".to_string()
        } else {
            stderr
        };
        return Err(format!("ffprobe failed: {detail}"));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_ffprobe_output(&stdout, canonical_path, file_size_bytes)
}

pub fn parse_ffprobe_output(
    stdout: &str,
    canonical_path: PathBuf,
    file_size_bytes: u64,
) -> Result<VideoInfo, String> {
    let mut codec: Option<String> = None;
    let mut width: Option<u32> = None;
    let mut height: Option<u32> = None;
    let mut duration: Option<f64> = None;

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key {
            "codec_name" if !value.is_empty() => codec = Some(value.to_string()),
            "width" => width = value.parse::<u32>().ok(),
            "height" => height = value.parse::<u32>().ok(),
            "duration" => duration = value.parse::<f64>().ok(),
            _ => {}
        }
    }

    let video_codec = codec.ok_or_else(|| "No video stream found in file.".to_string())?;
    let duration_secs = duration
        .filter(|d| d.is_finite() && *d > 0.0)
        .ok_or_else(|| "Could not determine a valid video duration.".to_string())?;
    let width = width.filter(|&w| w > 0).unwrap_or(0);
    let height = height.filter(|&h| h > 0).unwrap_or(0);

    Ok(VideoInfo {
        canonical_path,
        duration_secs,
        width,
        height,
        video_codec,
        file_size_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_ffprobe_output_and_fast_path() {
        let sample = "codec_name=h264\nwidth=1920\nheight=1080\nduration=42.500000\n";
        let info = parse_ffprobe_output(sample, PathBuf::from(r"C:\clips\demo.mp4"), 15_000_000)
            .expect("should parse valid ffprobe output");
        assert_eq!(info.video_codec, "h264");
        assert_eq!(info.width, 1920);
        assert_eq!(info.height, 1080);
        assert!((info.duration_secs - 42.5).abs() < 1e-6);
        assert!(info.is_fast_path_eligible());
    }

    #[test]
    fn rejects_non_h264_or_oversized_from_fast_path() {
        let sample = "codec_name=hevc\nwidth=1920\nheight=1080\nduration=10.0\n";
        let info = parse_ffprobe_output(sample, PathBuf::from(r"C:\clips\demo.mp4"), 10_000_000)
            .expect("should parse");
        assert!(!info.is_fast_path_eligible());

        let sample_h264 = "codec_name=h264\nwidth=1920\nheight=1080\nduration=10.0\n";
        let big =
            parse_ffprobe_output(sample_h264, PathBuf::from(r"C:\clips\demo.mp4"), 21_000_000)
                .expect("should parse");
        assert!(!big.is_fast_path_eligible());
    }

    #[test]
    fn fails_when_video_stream_missing() {
        let sample = "duration=12.0\n";
        let err = parse_ffprobe_output(sample, PathBuf::from(r"C:\clips\audio.mp3"), 500_000)
            .expect_err("audio-only should fail");
        assert!(err.contains("No video stream"));
    }
}
