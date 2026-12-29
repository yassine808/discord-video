//! Pure planning: trim validation, bitrate budget, resolution tier and retry
//! math. Nothing in this module touches the filesystem or spawns a process, so
//! every guarantee the encoder relies on is unit-tested here.

use crate::errors::{DiscordVideoError, Result};
use crate::types::{round6, MediaInfo, HARD_LIMIT_BYTES, MIN_TRIM_SECONDS};

/// Aim at 98.5% of the allowed bytes so container overhead and encoder
/// variance land under the cap on the first pass.
pub const TARGET_FILL: f64 = 0.985;
/// When a file still comes out over the cap, retry at 97% of the cap.
pub const RETRY_FILL: f64 = 0.97;
/// Never target more than 95% of the source's own overall bitrate, so a small
/// input is shrunk instead of being bloated up to the cap.
pub const SOURCE_RATE_CEILING: f64 = 0.95;
/// Below this the output is not worth calling a video.
pub const MIN_VIDEO_BPS: u32 = 32_000;
/// Plenty for 1080p H.264; keeps short clips from growing needlessly.
pub const MAX_VIDEO_BPS: u32 = 12_000_000;
pub const AUDIO_SAMPLE_RATE: u32 = 48_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    P1080,
    P720,
    P480,
    P360,
}

impl Tier {
    /// Pick the largest picture the video bitrate can carry credibly.
    pub fn for_video_bps(bps: u32) -> Self {
        if bps >= 3_000_000 {
            Tier::P1080
        } else if bps >= 1_500_000 {
            Tier::P720
        } else if bps >= 700_000 {
            Tier::P480
        } else {
            Tier::P360
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tier::P1080 => "1080p",
            Tier::P720 => "720p",
            Tier::P480 => "480p",
            Tier::P360 => "360p",
        }
    }

    /// Landscape bounds (width, height). Portraits swap these in
    /// [`fit_dimensions`].
    pub fn bounds(self) -> (u32, u32) {
        match self {
            Tier::P1080 => (1920, 1080),
            Tier::P720 => (1280, 720),
            Tier::P480 => (854, 480),
            Tier::P360 => (640, 360),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrimRange {
    pub start: f64,
    pub end: f64,
    pub duration: f64,
}

impl TrimRange {
    pub fn trimmed_seconds(&self, source_duration: f64) -> f64 {
        (source_duration - self.duration).max(0.0)
    }

    pub fn is_full_clip(&self, source_duration: f64) -> bool {
        self.start <= 0.000_5 && (source_duration - self.end).abs() <= 0.001
    }
}

/// Validate user-supplied trim points against the probed duration.
///
/// `None` means "from the start" / "to the end". The end is clamped only for
/// sub-10 ms rounding noise; everything else is an explicit error.
pub fn resolve_trim(start: Option<f64>, end: Option<f64>, duration: f64) -> Result<TrimRange> {
    if !duration.is_finite() || duration <= 0.0 {
        return Err(DiscordVideoError::unsupported_media(
            "Could not read a positive duration for this video.",
        ));
    }
    let start = start.unwrap_or(0.0);
    let end = end.unwrap_or(duration);
    if !start.is_finite() || !end.is_finite() {
        return Err(DiscordVideoError::invalid_trim(
            "Trim start and end must be finite numbers of seconds.",
        ));
    }
    if start < 0.0 {
        return Err(DiscordVideoError::invalid_trim(format!(
            "Trim start cannot be negative (got {start:.3} s)."
        )));
    }
    if start >= duration {
        return Err(DiscordVideoError::invalid_trim(format!(
            "Trim start ({start:.3} s) is at or past the end of the video ({duration:.3} s)."
        )));
    }
    if end <= start {
        return Err(DiscordVideoError::invalid_trim(format!(
            "Trim end ({end:.3} s) must be after trim start ({start:.3} s)."
        )));
    }
    if end > duration + 0.01 {
        return Err(DiscordVideoError::invalid_trim(format!(
            "Trim end ({end:.3} s) is past the end of the video ({duration:.3} s)."
        )));
    }
    let end = end.min(duration);
    let start = round6(start);
    let end = round6(end);
    let span = round6(end - start);
    if span < MIN_TRIM_SECONDS - 1e-9 {
        return Err(DiscordVideoError::invalid_trim(format!(
            "Trimmed range is too short ({span:.3} s). Keep at least {MIN_TRIM_SECONDS:.1} s."
        )));
    }
    Ok(TrimRange {
        start,
        end,
        duration: span,
    })
}

/// What the planner needs to know about the source, independent of ffprobe.
#[derive(Debug, Clone, Copy)]
pub struct SourceSpec {
    /// Display width (after rotation metadata is applied).
    pub width: u32,
    pub height: u32,
    /// `None` when the source has no audio stream.
    pub audio_channels: Option<u32>,
    pub duration: f64,
    pub size_bytes: u64,
}

impl SourceSpec {
    pub fn from_media(media: &MediaInfo) -> Self {
        Self {
            width: media.video.width,
            height: media.video.height,
            audio_channels: media.audio.as_ref().map(|audio| audio.channels.max(1)),
            duration: media.duration,
            size_bytes: media.size_bytes,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EncodePlan {
    pub width: u32,
    pub height: u32,
    /// The resolution ceiling this plan was allowed to use.
    pub tier: &'static str,
    pub video_bps: u32,
    pub audio_bps: Option<u32>,
    /// Output audio channels (`Some(1)` or `Some(2)`); `None` = no audio track.
    pub audio_channels: Option<u32>,
    /// Actual planned video + audio bitrate (after the 12 Mbps video cap).
    pub total_bps: u32,
    pub scaled: bool,
    pub duration: f64,
}

impl EncodePlan {
    pub fn scale_filter(&self) -> Option<String> {
        self.scaled
            .then(|| format!("scale={}:{}:flags=lanczos", self.width, self.height))
    }

    pub fn video_kbps(&self) -> u32 {
        (self.video_bps + 500) / 1000
    }

    pub fn audio_kbps(&self) -> Option<u32> {
        self.audio_bps.map(|bps| (bps + 500) / 1000)
    }

    /// Bytes this plan is expected to produce for its trimmed duration.
    pub fn estimated_bytes(&self) -> u64 {
        (self.total_bps as f64 * self.duration / 8.0).floor() as u64
    }
}

fn audio_candidates(channels: u32) -> &'static [u32] {
    if channels.max(1) == 1 {
        &[96_000, 64_000, 48_000, 32_000]
    } else {
        &[128_000, 96_000, 64_000, 48_000, 32_000]
    }
}

fn preferred_audio_bps(total_bps: f64, channels: u32) -> u32 {
    if channels.max(1) == 1 {
        if total_bps >= 1_200_000.0 {
            96_000
        } else if total_bps >= 300_000.0 {
            64_000
        } else if total_bps >= 140_000.0 {
            48_000
        } else {
            32_000
        }
    } else if total_bps >= 1_200_000.0 {
        128_000
    } else if total_bps >= 400_000.0 {
        96_000
    } else if total_bps >= 180_000.0 {
        64_000
    } else if total_bps >= 100_000.0 {
        48_000
    } else {
        32_000
    }
}

/// Divide a total bitrate between audio and video, stepping audio down before
/// starving the picture below [`MIN_VIDEO_BPS`].
fn allocate(total_bps: f64, channels: Option<u32>) -> Result<(u32, Option<u32>)> {
    let Some(channels) = channels else {
        if total_bps < MIN_VIDEO_BPS as f64 {
            return Err(too_long());
        }
        let video = (total_bps.floor() as u64).min(MAX_VIDEO_BPS as u64) as u32;
        return Ok((video, None));
    };
    let preferred = preferred_audio_bps(total_bps, channels);
    let candidates = audio_candidates(channels);
    let start_index = candidates
        .iter()
        .position(|candidate| *candidate == preferred)
        .unwrap_or(candidates.len() - 1);
    for &audio in &candidates[start_index..] {
        let remaining = total_bps - audio as f64;
        if remaining >= MIN_VIDEO_BPS as f64 {
            let video = (remaining.floor() as u64).min(MAX_VIDEO_BPS as u64) as u32;
            return Ok((video, Some(audio)));
        }
    }
    Err(too_long())
}

fn too_long() -> DiscordVideoError {
    DiscordVideoError::unsupported_media(
        "This clip is too long to fit under 20 MB at a usable bitrate. Trim it shorter and try again.",
    )
}

fn target_total_bps(source: &SourceSpec, trim_duration: f64, max_bytes: u64) -> f64 {
    let budget = max_bytes as f64 * TARGET_FILL * 8.0 / trim_duration;
    let source_total = if source.duration > 0.0 && source.size_bytes > 0 {
        source.size_bytes as f64 * 8.0 / source.duration
    } else {
        f64::INFINITY
    };
    budget.min(source_total * SOURCE_RATE_CEILING)
}

/// The total bitrate the first attempt aims for.
pub fn initial_total_bps(source: &SourceSpec, trim: &TrimRange, max_bytes: u64) -> f64 {
    target_total_bps(source, trim.duration, max_bytes)
}

/// Geometry for a resize into `max_w` x `max_h`; portrait sources swap the
/// bounds, nothing is upscaled, and both sides are even for yuv420p.
pub fn fit_dimensions(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let src_w = src_w.max(2);
    let src_h = src_h.max(2);
    let (bound_w, bound_h) = if src_w >= src_h {
        (max_w.max(2), max_h.max(2))
    } else {
        (max_h.max(2), max_w.max(2))
    };
    let scale = (bound_w as f64 / src_w as f64)
        .min(bound_h as f64 / src_h as f64)
        .min(1.0);
    if scale >= 1.0 {
        // Keep the native size unless an odd side forces a 1 px trim.
        return ((src_w & !1).max(2), (src_h & !1).max(2));
    }
    let width = even_round(src_w as f64 * scale, bound_w);
    let height = even_round(src_h as f64 * scale, bound_h);
    (width, height)
}

fn even_round(value: f64, bound: u32) -> u32 {
    let rounded = ((value / 2.0).round() * 2.0) as u32;
    rounded.clamp(2, bound & !1)
}

/// Turn a total bitrate into a concrete encode plan.
pub fn plan_with_total(
    source: &SourceSpec,
    trim: &TrimRange,
    _max_bytes: u64,
    total_bps: f64,
) -> Result<EncodePlan> {
    if !total_bps.is_finite() || total_bps <= 0.0 {
        return Err(too_long());
    }
    let (video_bps, audio_bps) = allocate(total_bps, source.audio_channels)?;
    let audio_channels = audio_bps.map(|_| {
        if source.audio_channels.unwrap_or(2).max(1) == 1 {
            1
        } else {
            2
        }
    });
    let tier = Tier::for_video_bps(video_bps);
    let (bound_w, bound_h) = tier.bounds();
    let (width, height) = fit_dimensions(source.width, source.height, bound_w, bound_h);
    let scaled = width != source.width || height != source.height;
    let total = video_bps.saturating_add(audio_bps.unwrap_or(0));
    Ok(EncodePlan {
        width,
        height,
        tier: tier.label(),
        video_bps,
        audio_bps,
        audio_channels,
        total_bps: total,
        scaled,
        duration: trim.duration,
    })
}

/// First-attempt plan for a source and trim range.
pub fn plan_initial(source: &SourceSpec, trim: &TrimRange, max_bytes: u64) -> Result<EncodePlan> {
    let total = initial_total_bps(source, trim, max_bytes);
    plan_with_total(source, trim, max_bytes, total)
}

/// After an oversized result, scale the planned bitrate by the overshoot plus
/// a safety margin so the retry lands comfortably under the cap.
pub fn retry_total_bps(plan: &EncodePlan, actual_size: u64, max_bytes: u64) -> f64 {
    let safe = max_bytes as f64 * RETRY_FILL;
    let actual = actual_size.max(1) as f64;
    (plan.total_bps as f64 * safe / actual).floor()
}

pub fn effective_cap(max_bytes: u64) -> u64 {
    max_bytes.min(HARD_LIMIT_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(width: u32, height: u32, seconds: f64, size_bytes: u64, audio: bool) -> SourceSpec {
        SourceSpec {
            width,
            height,
            audio_channels: audio.then_some(2),
            duration: seconds,
            size_bytes,
        }
    }

    #[test]
    fn trim_defaults_to_the_full_clip() {
        let range = resolve_trim(None, None, 12.5).expect("full trim");
        assert_eq!(range.start, 0.0);
        assert_eq!(range.end, 12.5);
        assert_eq!(range.duration, 12.5);
        assert!(range.is_full_clip(12.5));
        assert_eq!(range.trimmed_seconds(12.5), 0.0);
    }

    #[test]
    fn trim_accepts_inner_range() {
        let range = resolve_trim(Some(3.25), Some(9.5), 12.5).expect("inner trim");
        assert_eq!(range.start, 3.25);
        assert_eq!(range.end, 9.5);
        assert_eq!(range.duration, 6.25);
        assert!(!range.is_full_clip(12.5));
        assert_eq!(range.trimmed_seconds(12.5), 6.25);
    }

    #[test]
    fn trim_rejects_bad_ranges() {
        assert!(resolve_trim(Some(-0.1), None, 10.0).is_err());
        assert!(resolve_trim(Some(10.0), None, 10.0).is_err());
        assert!(resolve_trim(Some(5.0), Some(5.0), 10.0).is_err());
        assert!(resolve_trim(Some(6.0), Some(5.0), 10.0).is_err());
        assert!(resolve_trim(None, Some(10.5), 10.0).is_err());
        assert!(resolve_trim(Some(9.95), Some(10.0), 10.0).is_err());
        assert!(resolve_trim(None, None, 0.0).is_err());
        assert!(resolve_trim(Some(f64::NAN), None, 10.0).is_err());
    }

    #[test]
    fn trim_tolerates_rounding_past_the_end() {
        let range = resolve_trim(Some(8.0), Some(10.004), 10.0).expect("rounding noise");
        assert_eq!(range.end, 10.0);
        assert_eq!(range.duration, 2.0);
    }

    #[test]
    fn resolution_tiers_have_clear_thresholds() {
        assert_eq!(Tier::for_video_bps(12_000_000), Tier::P1080);
        assert_eq!(Tier::for_video_bps(3_000_000), Tier::P1080);
        assert_eq!(Tier::for_video_bps(2_999_999), Tier::P720);
        assert_eq!(Tier::for_video_bps(1_500_000), Tier::P720);
        assert_eq!(Tier::for_video_bps(1_499_999), Tier::P480);
        assert_eq!(Tier::for_video_bps(700_000), Tier::P480);
        assert_eq!(Tier::for_video_bps(699_999), Tier::P360);
    }

    #[test]
    fn fits_landscape_and_portrait_with_even_sides() {
        assert_eq!(fit_dimensions(3840, 2160, 1920, 1080), (1920, 1080));
        assert_eq!(fit_dimensions(1920, 1080, 1920, 1080), (1920, 1080));
        assert_eq!(fit_dimensions(1280, 720, 1920, 1080), (1280, 720));
        assert_eq!(fit_dimensions(1440, 1080, 1280, 720), (960, 720));
        assert_eq!(fit_dimensions(1080, 1920, 1280, 720), (720, 1280));
        assert_eq!(fit_dimensions(1080, 1920, 1920, 1080), (1080, 1920));
        assert_eq!(fit_dimensions(1919, 1079, 1920, 1080), (1918, 1078));
        let (w, h) = fit_dimensions(2560, 1080, 1920, 1080);
        assert_eq!((w, h), (1920, 810));
        assert_eq!(w % 2, 0);
        assert_eq!(h % 2, 0);
        let (w, h) = fit_dimensions(853, 480, 854, 480);
        assert_eq!((w, h), (852, 480));
    }

    #[test]
    fn plan_fits_under_the_cap_with_room_for_overhead() {
        let src = source(1920, 1080, 30.0, 60_000_000, true);
        let range = resolve_trim(None, None, 30.0).unwrap();
        let plan = plan_initial(&src, &range, HARD_LIMIT_BYTES).unwrap();
        assert_eq!(plan.width, 1920);
        assert_eq!(plan.height, 1080);
        assert!(!plan.scaled);
        assert_eq!(plan.audio_bps, Some(128_000));
        assert_eq!(plan.audio_bps.unwrap() + plan.video_bps, plan.total_bps);
        let budget = (HARD_LIMIT_BYTES as f64 * TARGET_FILL * 8.0 / 30.0).floor() as u32;
        assert!(plan.total_bps <= budget, "{} > {budget}", plan.total_bps);
        assert!(plan.estimated_bytes() < (HARD_LIMIT_BYTES as f64 * TARGET_FILL) as u64);
        assert!(plan.video_bps < MAX_VIDEO_BPS);
        assert_eq!(plan.total_bps, budget);
        assert_eq!(plan.video_bps + plan.audio_bps.unwrap(), budget);
    }

    #[test]
    fn short_clip_caps_video_bitrate_so_it_does_not_bloat() {
        let src = source(3840, 2160, 3.0, 80_000_000, true);
        let range = resolve_trim(None, None, 3.0).unwrap();
        let plan = plan_initial(&src, &range, HARD_LIMIT_BYTES).unwrap();
        assert_eq!(plan.video_bps, MAX_VIDEO_BPS);
        assert_eq!(plan.audio_bps, Some(128_000));
        assert_eq!(plan.width, 1920);
        assert_eq!(plan.height, 1080);
        assert!(plan.estimated_bytes() < 5_000_000);
        assert!(plan.estimated_bytes() < HARD_LIMIT_BYTES);
    }

    #[test]
    fn small_source_is_not_bloated_up_to_the_cap() {
        let src = source(1280, 720, 10.0, 5_000_000, true);
        let range = resolve_trim(None, None, 10.0).unwrap();
        let plan = plan_initial(&src, &range, HARD_LIMIT_BYTES).unwrap();
        let source_total = 5_000_000.0 * 8.0 / 10.0;
        assert!(plan.total_bps as f64 <= source_total * SOURCE_RATE_CEILING + 1.0);
        assert!(plan.estimated_bytes() < 5_000_000);
    }

    #[test]
    fn long_clip_downscales_and_lowers_audio_then_stays_under_cap() {
        let src = source(3840, 2160, 600.0, 3_000_000_000, true);
        let range = resolve_trim(None, None, 600.0).unwrap();
        let plan = plan_initial(&src, &range, HARD_LIMIT_BYTES).unwrap();
        assert_eq!(plan.audio_bps, Some(64_000));
        assert_eq!((plan.width, plan.height), (640, 360));
        assert_eq!(plan.tier, "360p");
        assert!(plan.scaled);
        assert!(plan.estimated_bytes() <= (HARD_LIMIT_BYTES as f64 * TARGET_FILL) as u64);

        let longer = source(3840, 2160, 1800.0, 9_000_000_000, true);
        let long_range = resolve_trim(None, None, 1800.0).unwrap();
        let long_plan = plan_initial(&longer, &long_range, HARD_LIMIT_BYTES).unwrap();
        assert_eq!(long_plan.audio_bps, Some(32_000));
        assert_eq!((long_plan.width, long_plan.height), (640, 360));
        assert!(long_plan.estimated_bytes() <= (HARD_LIMIT_BYTES as f64 * TARGET_FILL) as u64);
    }

    #[test]
    fn trimming_raises_the_available_bitrate_for_the_kept_part() {
        let src = source(1920, 1080, 600.0, 1_500_000_000, true);
        let full = resolve_trim(None, None, 600.0).unwrap();
        let cut = resolve_trim(Some(120.0), Some(200.0), 600.0).unwrap();
        let full_plan = plan_initial(&src, &full, HARD_LIMIT_BYTES).unwrap();
        let cut_plan = plan_initial(&src, &cut, HARD_LIMIT_BYTES).unwrap();
        assert!(cut_plan.video_bps > full_plan.video_bps * 5);
        assert_eq!(cut_plan.audio_bps, Some(128_000));
        assert_eq!(
            cut_plan.estimated_bytes(),
            (HARD_LIMIT_BYTES as f64 * TARGET_FILL) as u64
        );
        assert!(cut_plan.estimated_bytes() <= (HARD_LIMIT_BYTES as f64 * TARGET_FILL) as u64);
    }

    #[test]
    fn impossible_duration_is_refused_plainly() {
        let src = source(1920, 1080, 4000.0, 9_000_000_000, true);
        let range = resolve_trim(None, None, 4000.0).unwrap();
        let error = plan_initial(&src, &range, HARD_LIMIT_BYTES).unwrap_err();
        assert!(error.message.contains("too long"), "{}", error.message);
        assert!(
            error.message.contains("Trim it shorter"),
            "{}",
            error.message
        );
    }

    #[test]
    fn silent_video_skips_audio_and_gets_the_whole_budget() {
        let src = source(1920, 1080, 600.0, 500_000_000, false);
        let range = resolve_trim(None, None, 600.0).unwrap();
        let plan = plan_initial(&src, &range, HARD_LIMIT_BYTES).unwrap();
        assert_eq!(plan.audio_bps, None);
        assert_eq!(plan.audio_channels, None);
        let total = (HARD_LIMIT_BYTES as f64 * TARGET_FILL * 8.0 / 600.0).floor() as u32;
        assert!(plan.video_bps <= total);
        assert!(plan.video_bps > total - 100);
    }

    #[test]
    fn audio_preference_steps_down_with_the_budget() {
        let cases = [
            (2_000_000.0, 2, 128_000),
            (500_000.0, 2, 96_000),
            (200_000.0, 2, 64_000),
            (110_000.0, 2, 48_000),
            (70_000.0, 2, 32_000),
            (500_000.0, 1, 64_000),
            (160_000.0, 1, 48_000),
        ];
        for (total, channels, expected) in cases {
            let (video, audio) = allocate(total, Some(channels)).unwrap();
            assert_eq!(audio, Some(expected), "total {total} ch {channels}");
            assert!(video as f64 + expected as f64 <= total);
            assert!(video >= MIN_VIDEO_BPS);
        }
        assert!(allocate(60_000.0, Some(2)).is_err());
        assert!(allocate(30_000.0, None).is_err());
    }

    #[test]
    fn audio_is_capped_to_leave_minimum_video() {
        // 120k total for stereo: 48k audio leaves 72k for video.
        let (video, audio) = allocate(120_000.0, Some(2)).unwrap();
        assert_eq!(audio, Some(48_000));
        assert_eq!(video, 72_000);
    }

    #[test]
    fn every_duration_either_fits_or_is_refused() {
        let durations = [
            3.0, 10.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1200.0, 1800.0, 2400.0,
        ];
        for seconds in durations {
            let src = source(1920, 1080, seconds, 500_000_000, true);
            let range = resolve_trim(None, None, seconds).unwrap();
            match plan_initial(&src, &range, HARD_LIMIT_BYTES) {
                Ok(plan) => {
                    let estimate = plan.estimated_bytes() as f64 + 4096.0;
                    assert!(
                        estimate < HARD_LIMIT_BYTES as f64,
                        "{seconds}s estimate {estimate} should leave margin"
                    );
                    assert!(plan.width % 2 == 0 && plan.height % 2 == 0);
                }
                Err(error) => assert!(error.message.contains("too long")),
            }
        }
    }

    #[test]
    fn retry_lowers_the_bitrate_from_actual_overshoot() {
        let src = source(1920, 1080, 100.0, 400_000_000, true);
        let range = resolve_trim(None, None, 100.0).unwrap();
        let plan = plan_initial(&src, &range, HARD_LIMIT_BYTES).unwrap();
        let actual = 21_000_000u64;
        let next_total = retry_total_bps(&plan, actual, HARD_LIMIT_BYTES);
        assert!(next_total < plan.total_bps as f64);
        let retry = plan_with_total(&src, &range, HARD_LIMIT_BYTES, next_total).unwrap();
        let projected = actual as f64 * retry.total_bps as f64 / plan.total_bps as f64;
        assert!(
            projected <= HARD_LIMIT_BYTES as f64 * RETRY_FILL + 1.0,
            "projected {projected}"
        );
        assert!(retry.estimated_bytes() < HARD_LIMIT_BYTES);
    }

    #[test]
    fn retry_handles_a_barely_oversized_file() {
        let src = source(1920, 1080, 30.0, 60_000_000, true);
        let range = resolve_trim(None, None, 30.0).unwrap();
        let plan = plan_initial(&src, &range, HARD_LIMIT_BYTES).unwrap();
        let next = retry_total_bps(&plan, 20_000_001, HARD_LIMIT_BYTES);
        assert!(next < plan.total_bps as f64);
        assert!(next > plan.total_bps as f64 * 0.95);
    }

    #[test]
    fn scale_filter_only_when_needed() {
        let src_hd = source(1280, 720, 10.0, 8_000_000, true);
        let range = resolve_trim(None, None, 10.0).unwrap();
        let plan = plan_initial(&src_hd, &range, HARD_LIMIT_BYTES).unwrap();
        assert_eq!(plan.width, 1280);
        assert_eq!(plan.scale_filter(), None);

        let src_4k = source(3840, 2160, 10.0, 80_000_000, true);
        let plan_4k = plan_initial(&src_4k, &range, HARD_LIMIT_BYTES).unwrap();
        assert_eq!(
            plan_4k.scale_filter().as_deref(),
            Some("scale=1920:1080:flags=lanczos")
        );
    }

    #[test]
    fn hard_cap_cannot_be_raised() {
        assert_eq!(effective_cap(HARD_LIMIT_BYTES + 5), HARD_LIMIT_BYTES);
        assert_eq!(effective_cap(5_000_000), 5_000_000);
    }
}
