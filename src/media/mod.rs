pub mod encoder;
pub mod planner;
pub mod probe;
pub mod sanitize;
pub mod tools;

use crate::media::encoder::{
    CancelHandle, EncodeError, EncodeRequest, EncoderKind, ProgressSnapshot, detect_best_encoder,
    run_encode_pass,
};
use crate::media::planner::{
    MAX_OUTPUT_BYTES, MIN_FREE_DISK_BYTES, plan_encode, tighten_for_overshoot,
};
use crate::media::probe::probe_video;
use crate::media::sanitize::{build_output_paths, cache_dir};
use crate::media::tools::discover_tools;
use crate::win32;
use std::path::Path;

#[derive(Clone, Debug)]
pub enum CrushEvent {
    Metadata {
        file_name: String,
        original_mb: f64,
        duration_secs: f64,
    },
    EncoderSelected(EncoderKind),
    Status(String),
    Progress(ProgressSnapshot),
    Finished(CrushOutcome),
    Cancelled,
    Error(String),
}

#[derive(Clone, Debug)]
pub enum CrushOutcome {
    FastPath {
        size_mb: f64,
    },
    Compressed {
        original_mb: f64,
        final_mb: f64,
        encoder: EncoderKind,
    },
}

/// Runs the full end-to-end crush pipeline on a background thread and emits typed `CrushEvent`s.
pub fn crush_video(input_path: &Path, cancel: &CancelHandle, mut emit: impl FnMut(CrushEvent)) {
    let Some(tools) = discover_tools() else {
        emit(CrushEvent::Error(
            "FFmpeg and ffprobe were not found. Install FFmpeg on PATH or place them in a bin/ folder next to ClipPress."
                .to_string(),
        ));
        return;
    };

    emit(CrushEvent::Status("Probing video...".to_string()));
    let info = match probe_video(&tools.ffprobe, input_path) {
        Ok(info) => info,
        Err(err) => {
            emit(CrushEvent::Error(err));
            return;
        }
    };

    let file_name = info
        .canonical_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("video.mp4")
        .to_string();
    let original_mb = info.file_size_mb();

    emit(CrushEvent::Metadata {
        file_name,
        original_mb,
        duration_secs: info.duration_secs,
    });

    if cancel.is_cancelled() {
        emit(CrushEvent::Cancelled);
        return;
    }

    // Fast-path: <= 19.5 MB and already H.264 .mp4 -> copy directly to clipboard.
    if info.is_fast_path_eligible() {
        if let Err(err) = win32::clipboard::copy_file_to_clipboard(&info.canonical_path) {
            emit(CrushEvent::Error(format!(
                "Failed to copy video to clipboard: {err}"
            )));
            return;
        }
        win32::sound::play_success_chime();
        emit(CrushEvent::Finished(CrushOutcome::FastPath {
            size_mb: original_mb,
        }));
        return;
    }

    let cache = match cache_dir() {
        Ok(dir) => dir,
        Err(err) => {
            emit(CrushEvent::Error(err));
            return;
        }
    };

    match win32::available_disk_bytes(&cache) {
        Ok(free) if free < MIN_FREE_DISK_BYTES => {
            emit(CrushEvent::Error(
                "Not enough free disk space in %LOCALAPPDATA% (at least 100 MB required)."
                    .to_string(),
            ));
            return;
        }
        Err(err) => {
            emit(CrushEvent::Error(format!(
                "Failed to check available disk space: {err}"
            )));
            return;
        }
        _ => {}
    }

    emit(CrushEvent::Status(
        "Detecting hardware encoder...".to_string(),
    ));
    let mut encoder = detect_best_encoder(&tools.ffmpeg, cancel);
    if cancel.is_cancelled() {
        emit(CrushEvent::Cancelled);
        return;
    }
    emit(CrushEvent::EncoderSelected(encoder));

    let (part_path, final_path) =
        build_output_paths(&cache, &info.canonical_path, info.file_size_bytes);
    let mut plan = plan_encode(info.duration_secs);
    let mut overshoot_attempt: u8 = 0;

    loop {
        let _ = std::fs::remove_file(&part_path);
        let status_label = if overshoot_attempt == 0 {
            format!("Compressing ({} kbps)...", plan.video_kbps)
        } else {
            format!(
                "Tightening bitrate (retry {}/2, {} kbps)...",
                overshoot_attempt, plan.video_kbps
            )
        };
        emit(CrushEvent::Status(status_label));

        let pass_result = run_encode_pass(
            &EncodeRequest {
                ffmpeg: &tools.ffmpeg,
                canonical_input: &info.canonical_path,
                part_output: &part_path,
                duration_secs: info.duration_secs,
                plan: &plan,
                encoder,
            },
            cancel,
            |snap| emit(CrushEvent::Progress(snap)),
        );

        match pass_result {
            Ok(()) => {}
            Err(EncodeError::Cancelled) => {
                let _ = std::fs::remove_file(&part_path);
                emit(CrushEvent::Cancelled);
                return;
            }
            Err(EncodeError::Failed(err)) => {
                let _ = std::fs::remove_file(&part_path);
                // Auto-fallback to CPU if a GPU encoder fails at runtime.
                if encoder != EncoderKind::Cpu {
                    encoder = EncoderKind::Cpu;
                    emit(CrushEvent::EncoderSelected(encoder));
                    emit(CrushEvent::Status(
                        "GPU encode failed, falling back to CPU...".to_string(),
                    ));
                    continue;
                }
                emit(CrushEvent::Error(err));
                return;
            }
        }

        let part_size = match std::fs::metadata(&part_path) {
            Ok(meta) if meta.len() > 0 => meta.len(),
            _ => {
                let _ = std::fs::remove_file(&part_path);
                emit(CrushEvent::Error(
                    "FFmpeg produced an empty output file.".to_string(),
                ));
                return;
            }
        };

        if part_size > MAX_OUTPUT_BYTES {
            let _ = std::fs::remove_file(&part_path);
            if let Some(tighter) = tighten_for_overshoot(&plan, overshoot_attempt) {
                plan = tighter;
                overshoot_attempt += 1;
                continue;
            }
            let mb = part_size as f64 / 1_000_000.0;
            emit(CrushEvent::Error(format!(
                "Output remained over 19.8 MB ({mb:.1} MB) after 2 retries. Try a shorter clip."
            )));
            return;
        }

        // Atomic commit: replace any prior cached output with the verified .part.mp4.
        let _ = std::fs::remove_file(&final_path);
        if let Err(err) = std::fs::rename(&part_path, &final_path) {
            let _ = std::fs::remove_file(&part_path);
            emit(CrushEvent::Error(format!(
                "Failed to finalize output file: {err}"
            )));
            return;
        }

        // Only write to clipboard after output is verified <= 19.8 MB.
        if let Err(err) = win32::clipboard::copy_file_to_clipboard(&final_path) {
            emit(CrushEvent::Error(format!(
                "Compressed file saved, but clipboard copy failed: {err}"
            )));
            return;
        }

        win32::sound::play_success_chime();
        emit(CrushEvent::Finished(CrushOutcome::Compressed {
            original_mb,
            final_mb: part_size as f64 / 1_000_000.0,
            encoder,
        }));
        return;
    }
}
