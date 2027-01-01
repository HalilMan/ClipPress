/// Target headroom size in bytes (18.8 MB).
pub const TARGET_BYTES: u64 = 18_800_000;
/// Fast-path ceiling in bytes (19.5 MB).
pub const FAST_PATH_MAX_BYTES: u64 = 19_500_000;
/// Hard verified ceiling before clipboard copy (19.8 MB).
pub const MAX_OUTPUT_BYTES: u64 = 19_800_000;
/// Minimum required free disk space on the cache volume (100 MB).
pub const MIN_FREE_DISK_BYTES: u64 = 100_000_000;

pub const MAX_OVERSHOOT_RETRIES: u8 = 2;
pub const OVERSHOOT_TIGHTEN_FACTOR: f64 = 0.82;

const MIN_VIDEO_KBPS: u32 = 100;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EncodePlan {
    pub total_kbps: u32,
    pub video_kbps: u32,
    pub audio_kbps: u32,
    pub scale_filter: &'static str,
}

/// Computes target bitrates and scaling filter for a video of `duration_secs` aiming for 18.8 MB.
pub fn plan_encode(duration_secs: f64) -> EncodePlan {
    let safe_duration = duration_secs.max(0.5);
    let total_kbps = ((TARGET_BYTES as f64 * 8.0) / safe_duration / 1000.0).floor() as u32;
    let audio_kbps = if total_kbps < 600 { 64 } else { 96 };
    let video_kbps = total_kbps.saturating_sub(audio_kbps).max(MIN_VIDEO_KBPS);
    let scale_filter = select_scale_filter(video_kbps);

    EncodePlan {
        total_kbps,
        video_kbps,
        audio_kbps,
        scale_filter,
    }
}

/// Selects an FFmpeg `-vf` scale filter that always guarantees even dimensions
/// and caps resolution to 720p (< 1300 kbps) or 480p (< 450 kbps).
pub fn select_scale_filter(video_kbps: u32) -> &'static str {
    if video_kbps < 450 {
        "scale=-2:'min(480,trunc(ih/2)*2)'"
    } else if video_kbps < 1300 {
        "scale=-2:'min(720,trunc(ih/2)*2)'"
    } else {
        "scale=trunc(iw/2)*2:trunc(ih/2)*2"
    }
}

/// Tightens an encode plan by 0.82x on overshoot, capped at `MAX_OVERSHOOT_RETRIES` (2).
/// `attempt` is the 0-based retry index (0 = first retry, 1 = second retry, >= 2 stops).
pub fn tighten_for_overshoot(current: &EncodePlan, attempt: u8) -> Option<EncodePlan> {
    if attempt >= MAX_OVERSHOOT_RETRIES {
        return None;
    }
    let next_video_kbps = ((current.video_kbps as f64) * OVERSHOOT_TIGHTEN_FACTOR)
        .floor()
        .max(MIN_VIDEO_KBPS as f64) as u32;
    let next_total = next_video_kbps.saturating_add(current.audio_kbps);
    let next_audio = if next_total < 600 {
        64
    } else {
        current.audio_kbps
    };
    let scale_filter = select_scale_filter(next_video_kbps);

    Some(EncodePlan {
        total_kbps: next_video_kbps.saturating_add(next_audio),
        video_kbps: next_video_kbps,
        audio_kbps: next_audio,
        scale_filter,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_bitrate_and_audio_tier_correctly() {
        // 60s clip: 18.8 MB * 8 / 60s / 1000 = 2506 kbps total -> 96k audio, 2410k video
        let short = plan_encode(60.0);
        assert_eq!(short.total_kbps, 2506);
        assert_eq!(short.audio_kbps, 96);
        assert_eq!(short.video_kbps, 2410);
        assert_eq!(short.scale_filter, "scale=trunc(iw/2)*2:trunc(ih/2)*2");

        // 300s (5 min) clip: 18.8 MB * 8 / 300s / 1000 = 501 kbps total -> 64k audio, 437k video
        let long = plan_encode(300.0);
        assert_eq!(long.total_kbps, 501);
        assert_eq!(long.audio_kbps, 64);
        assert_eq!(long.video_kbps, 437);
        assert_eq!(long.scale_filter, "scale=-2:'min(480,trunc(ih/2)*2)'");
    }

    #[test]
    fn selects_scaling_filters_at_thresholds() {
        assert_eq!(
            select_scale_filter(2000),
            "scale=trunc(iw/2)*2:trunc(ih/2)*2"
        );
        assert_eq!(
            select_scale_filter(1300),
            "scale=trunc(iw/2)*2:trunc(ih/2)*2"
        );
        assert_eq!(
            select_scale_filter(1299),
            "scale=-2:'min(720,trunc(ih/2)*2)'"
        );
        assert_eq!(
            select_scale_filter(450),
            "scale=-2:'min(720,trunc(ih/2)*2)'"
        );
        assert_eq!(
            select_scale_filter(449),
            "scale=-2:'min(480,trunc(ih/2)*2)'"
        );
    }

    #[test]
    fn tightens_overshoot_with_two_retry_circuit_breaker() {
        let initial = plan_encode(120.0); // total 1253, audio 96, video 1157
        assert_eq!(initial.video_kbps, 1157);

        let retry1 = tighten_for_overshoot(&initial, 0).expect("retry 1 allowed");
        assert_eq!(retry1.video_kbps, (1157.0 * 0.82_f64).floor() as u32);

        let retry2 = tighten_for_overshoot(&retry1, 1).expect("retry 2 allowed");
        assert_eq!(
            retry2.video_kbps,
            ((retry1.video_kbps as f64) * 0.82_f64).floor() as u32
        );

        assert!(tighten_for_overshoot(&retry2, 2).is_none());
    }
}
