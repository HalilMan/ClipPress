use crate::media::planner::EncodePlan;
use crate::media::tools::command_no_window;
use crate::win32::job::JobObject;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EncoderKind {
    Nvenc,
    Amf,
    Qsv,
    Cpu,
}

impl EncoderKind {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Nvenc => "NVENC",
            Self::Amf => "AMF",
            Self::Qsv => "QSV",
            Self::Cpu => "CPU",
        }
    }

    pub fn codec_name(self) -> &'static str {
        match self {
            Self::Nvenc => "h264_nvenc",
            Self::Amf => "h264_amf",
            Self::Qsv => "h264_qsv",
            Self::Cpu => "libx264",
        }
    }

    fn extra_args(self) -> &'static [&'static str] {
        match self {
            Self::Nvenc => &["-preset", "p4", "-rc", "vbr"],
            Self::Amf => &["-quality", "balanced", "-rc", "vbr_peak"],
            Self::Qsv => &["-preset", "medium"],
            Self::Cpu => &["-preset", "veryfast"],
        }
    }
}

/// Shared cancellation handle that immediately kills any running FFmpeg process via its Job Object.
#[derive(Clone, Default)]
pub struct CancelHandle {
    cancelled: Arc<AtomicBool>,
    active_job: Arc<Mutex<Option<JobObject>>>,
}

impl CancelHandle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        if let Ok(mut guard) = self.active_job.lock() {
            // Dropping the JobObject triggers JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE immediately.
            guard.take();
        }
    }

    fn set_job(&self, job: JobObject) {
        if let Ok(mut guard) = self.active_job.lock() {
            *guard = Some(job);
        }
        if self.is_cancelled() {
            self.clear_job();
        }
    }

    fn clear_job(&self) {
        if let Ok(mut guard) = self.active_job.lock() {
            guard.take();
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ProgressLine {
    OutTimeUs(u64),
    Speed(String),
    FrameTick,
    End,
}

/// Parses a single `key=value` line from FFmpeg `-progress pipe:1`.
pub fn parse_progress_line(line: &str) -> Option<ProgressLine> {
    let trimmed = line.trim();
    let (key, value) = trimmed.split_once('=')?;
    match key {
        "out_time_us" => {
            let us = value.trim().parse::<i64>().ok()?;
            if us >= 0 {
                Some(ProgressLine::OutTimeUs(us as u64))
            } else {
                None
            }
        }
        "speed" => {
            let speed = value.trim();
            if speed.is_empty() || speed.eq_ignore_ascii_case("N/A") {
                None
            } else {
                Some(ProgressLine::Speed(speed.to_string()))
            }
        }
        "progress" => match value.trim() {
            "continue" => Some(ProgressLine::FrameTick),
            "end" => Some(ProgressLine::End),
            _ => None,
        },
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProgressSnapshot {
    pub percent: f64,
    pub out_time_secs: f64,
    pub speed: String,
}

/// Auto-detects the best working H.264 encoder: NVENC -> AMF -> QSV -> CPU.
pub fn detect_best_encoder(ffmpeg: &Path, cancel: &CancelHandle) -> EncoderKind {
    let available = list_compiled_encoders(ffmpeg);
    for candidate in [EncoderKind::Nvenc, EncoderKind::Amf, EncoderKind::Qsv] {
        if cancel.is_cancelled() {
            return EncoderKind::Cpu;
        }
        if available.contains(candidate.codec_name())
            && probe_gpu_encoder(ffmpeg, candidate, cancel)
        {
            return candidate;
        }
    }
    EncoderKind::Cpu
}

fn list_compiled_encoders(ffmpeg: &Path) -> String {
    command_no_window(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default()
}

fn probe_gpu_encoder(ffmpeg: &Path, encoder: EncoderKind, cancel: &CancelHandle) -> bool {
    let Ok(job) = JobObject::new_kill_on_close() else {
        return false;
    };
    let Ok(mut child) = command_no_window(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=256x256:d=0.1",
            "-frames:v",
            "1",
            "-c:v",
            encoder.codec_name(),
            "-f",
            "null",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };

    if job.assign_child(&child).is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return false;
    }
    cancel.set_job(job);
    let ok = child.wait().is_ok_and(|status| status.success());
    cancel.clear_job();
    ok
}

pub enum EncodeError {
    Cancelled,
    Failed(String),
}

pub struct EncodeRequest<'a> {
    pub ffmpeg: &'a Path,
    pub canonical_input: &'a Path,
    pub part_output: &'a Path,
    pub duration_secs: f64,
    pub plan: &'a EncodePlan,
    pub encoder: EncoderKind,
}

/// Runs a single FFmpeg encode pass into `part_output`, streaming progress snapshots without
/// buffering full output, and binding the process to an RAII Win32 Job Object.
pub fn run_encode_pass(
    req: &EncodeRequest<'_>,
    cancel: &CancelHandle,
    mut on_progress: impl FnMut(ProgressSnapshot),
) -> Result<(), EncodeError> {
    if cancel.is_cancelled() {
        return Err(EncodeError::Cancelled);
    }

    let job = JobObject::new_kill_on_close()
        .map_err(|err| EncodeError::Failed(format!("Failed to create Win32 Job Object: {err}")))?;

    let video_rate = format!("{}k", req.plan.video_kbps);
    let max_rate = format!("{}k", (req.plan.video_kbps as f64 * 1.2).ceil() as u32);
    let buf_size = format!("{}k", req.plan.video_kbps.saturating_mul(2));
    let audio_rate = format!("{}k", req.plan.audio_kbps);

    let mut cmd = command_no_window(req.ffmpeg);
    cmd.args(["-hide_banner", "-y", "-i"])
        .arg(req.canonical_input)
        .args(["-c:v", req.encoder.codec_name()])
        .args(req.encoder.extra_args())
        .args([
            "-b:v",
            &video_rate,
            "-maxrate",
            &max_rate,
            "-bufsize",
            &buf_size,
            "-vf",
            req.plan.scale_filter,
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            &audio_rate,
            "-ac",
            "2",
            "-movflags",
            "+faststart",
            "-progress",
            "pipe:1",
            "-nostats",
            "-loglevel",
            "error",
        ])
        .arg(req.part_output)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|err| EncodeError::Failed(format!("Failed to start FFmpeg: {err}")))?;

    if let Err(err) = job.assign_child(&child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(EncodeError::Failed(format!(
            "Failed to attach FFmpeg to Job Object: {err}"
        )));
    }
    cancel.set_job(job);

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    // Drain stderr on a tiny helper thread so FFmpeg can never deadlock on a full pipe.
    let stderr_handle = std::thread::spawn(move || {
        let mut collected = String::new();
        if let Some(err_pipe) = stderr {
            let mut reader = BufReader::new(err_pipe);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                if collected.len() < 1024 {
                    collected.push_str(&line);
                }
                line.clear();
            }
        }
        collected
    });

    if let Some(out_pipe) = stdout {
        let reader = BufReader::new(out_pipe);
        let mut latest_us: u64 = 0;
        let mut latest_speed = String::new();

        for line in reader.lines() {
            if cancel.is_cancelled() {
                break;
            }
            let Ok(line) = line else {
                break;
            };
            if let Some(parsed) = parse_progress_line(&line) {
                match parsed {
                    ProgressLine::OutTimeUs(us) => latest_us = us,
                    ProgressLine::Speed(speed) => latest_speed = speed,
                    ProgressLine::FrameTick => {
                        let out_secs = latest_us as f64 / 1_000_000.0;
                        let percent = if req.duration_secs > 0.0 {
                            ((out_secs / req.duration_secs) * 100.0).clamp(0.0, 99.5)
                        } else {
                            0.0
                        };
                        on_progress(ProgressSnapshot {
                            percent,
                            out_time_secs: out_secs,
                            speed: latest_speed.clone(),
                        });
                    }
                    ProgressLine::End => {
                        on_progress(ProgressSnapshot {
                            percent: 100.0,
                            out_time_secs: req.duration_secs,
                            speed: latest_speed.clone(),
                        });
                    }
                }
            }
        }
    }

    let status = child.wait();
    cancel.clear_job();
    let stderr_text = stderr_handle.join().unwrap_or_default();

    if cancel.is_cancelled() {
        return Err(EncodeError::Cancelled);
    }

    match status {
        Ok(exit) if exit.success() => Ok(()),
        Ok(exit) => {
            let detail = stderr_text.trim();
            if detail.is_empty() {
                Err(EncodeError::Failed(format!(
                    "FFmpeg exited with status {exit}."
                )))
            } else {
                Err(EncodeError::Failed(format!("FFmpeg error: {detail}")))
            }
        }
        Err(err) => Err(EncodeError::Failed(format!(
            "Failed while waiting for FFmpeg: {err}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ffmpeg_progress_lines_incrementally() {
        assert_eq!(
            parse_progress_line("out_time_us=12500000"),
            Some(ProgressLine::OutTimeUs(12_500_000))
        );
        assert_eq!(
            parse_progress_line("speed=4.25x "),
            Some(ProgressLine::Speed("4.25x".to_string()))
        );
        assert_eq!(
            parse_progress_line("progress=continue"),
            Some(ProgressLine::FrameTick)
        );
        assert_eq!(parse_progress_line("progress=end"), Some(ProgressLine::End));
    }

    #[test]
    fn ignores_na_or_negative_progress_values() {
        assert_eq!(parse_progress_line("out_time_us=N/A"), None);
        assert_eq!(parse_progress_line("out_time_us=-500"), None);
        assert_eq!(parse_progress_line("speed=N/A"), None);
        assert_eq!(parse_progress_line("frame=120"), None);
    }
}
