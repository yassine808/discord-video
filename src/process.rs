//! The shrink pipeline: probe → validate trim → plan bitrate → two ffmpeg
//! passes → measure the real bytes → retry lower if over → verify the MP4 →
//! rename into place. Nothing is reported as saved until it passes every check.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::cancel;
use crate::errors::{DiscordVideoError, Result};
use crate::output;
use crate::plan::{self, EncodePlan, SourceSpec, TrimRange, TARGET_FILL};
use crate::probe;
use crate::tools::{self, RunOptions};
use crate::types::{
    clock, file_name, megabytes, path_text, resolve_path, round, Progress, ProgressCallback,
    HARD_LIMIT_BYTES, MAX_RETRIES, MIN_TRIM_SECONDS, TOOL, VERSION,
};

const ENCODE_TIMEOUT_MS: u64 = 3_600_000;
/// Overall progress windows (percent) for the two passes.
const PASS1_BASE: f64 = 8.0;
const PASS1_SPAN: f64 = 37.0;
const PASS2_BASE: f64 = 48.0;
const PASS2_SPAN: f64 = 45.0;

#[derive(Default)]
pub struct ShrinkOptions {
    /// File or directory; `None` writes beside the input.
    pub out: Option<PathBuf>,
    pub start: Option<f64>,
    pub end: Option<f64>,
    /// `None` = [`HARD_LIMIT_BYTES`]. Values above the hard cap are rejected.
    pub max_bytes: Option<u64>,
    pub progress: Option<ProgressCallback>,
}

fn report(callback: &Option<ProgressCallback>, message: impl Into<String>, percent: Option<f64>) {
    if let Some(callback) = callback {
        callback(&Progress::new(message, percent));
    }
}

/// Metadata for the desktop editor. Adds the app's hard limit and minimum trim.
pub fn inspect(input: &str) -> Result<Value> {
    tools::ensure_tools()?;
    let path = resolve_path(input);
    let media = probe::probe_media(&path)?;
    Ok(json!({
        "path": path_text(&path),
        "name": file_name(&path),
        "size_bytes": media.size_bytes,
        "duration_seconds": round(media.duration, 3),
        "width": media.video.width,
        "height": media.video.height,
        "fps": round(media.video.fps, 2),
        "video_codec": media.video.codec_name,
        "pix_fmt": media.video.pix_fmt,
        "has_audio": media.audio.is_some(),
        "audio_codec": media.audio.as_ref().map(|audio| audio.codec_name.clone()),
        "audio_channels": media.audio.as_ref().map(|audio| audio.channels),
        "rotation_degrees": media.video.rotation_degrees,
        "max_bytes": HARD_LIMIT_BYTES,
        "min_trim_seconds": MIN_TRIM_SECONDS,
    }))
}

struct TempFileGuard(Option<PathBuf>);

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

fn fresh_pass_dir() -> Result<PathBuf> {
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "discord-video-{}-{nanos}-{counter}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).map_err(|error| {
        DiscordVideoError::processing(format!(
            "Could not create the temporary pass folder \"{}\": {error}",
            dir.display()
        ))
    })?;
    Ok(dir)
}

fn seconds_arg(value: f64) -> String {
    format!("{value:.6}")
}

fn parse_clock_time(text: &str) -> Option<f64> {
    let mut parts = text.split(':');
    let hours: f64 = parts.next()?.trim().parse().ok()?;
    let minutes: f64 = parts.next()?.trim().parse().ok()?;
    let seconds: f64 = parts.next()?.trim().parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(hours * 3600.0 + minutes * 60.0 + seconds)
}

fn encode_base(ffmpeg: &str, input: &str, start: f64, duration: f64) -> Vec<String> {
    [
        ffmpeg,
        "-hide_banner",
        "-nostdin",
        "-y",
        "-loglevel",
        "error",
        "-nostats",
        "-filter_threads",
        "2",
        "-progress",
        "pipe:1",
        "-threads",
        "2",
        "-ss",
        &seconds_arg(start),
        "-i",
        input,
        "-t",
        &seconds_arg(duration),
        "-map",
        "0:V:0",
    ]
    .iter()
    .map(|part| (*part).to_string())
    .collect()
}

fn video_encode_args(plan: &EncodePlan) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(filter) = plan.scale_filter() {
        args.push("-vf".to_string());
        args.push(filter);
    }
    args.extend(
        [
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-b:v",
            &plan.video_bps.to_string(),
            "-pix_fmt",
            "yuv420p",
        ]
        .iter()
        .map(|part| (*part).to_string()),
    );
    args
}

/// Pass 1: analysis only, video stream to the null muxer, no audio.
fn pass1_command(
    ffmpeg: &str,
    input: &str,
    trim: &TrimRange,
    plan: &EncodePlan,
    pass_prefix: &str,
) -> Vec<String> {
    let mut cmd = encode_base(ffmpeg, input, trim.start, trim.duration);
    cmd.extend(video_encode_args(plan));
    cmd.extend(
        [
            "-pass",
            "1",
            "-passlogfile",
            pass_prefix,
            "-an",
            "-sn",
            "-dn",
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-threads",
            "2",
            "-f",
            "null",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        ]
        .iter()
        .map(|part| (*part).to_string()),
    );
    cmd
}

/// Pass 2: the real encode into a staged MP4 beside the final output.
fn pass2_command(
    ffmpeg: &str,
    input: &str,
    trim: &TrimRange,
    plan: &EncodePlan,
    pass_prefix: &str,
    temp_output: &Path,
) -> Vec<String> {
    let mut cmd = encode_base(ffmpeg, input, trim.start, trim.duration);
    cmd.extend(video_encode_args(plan));
    cmd.extend(
        ["-pass", "2", "-passlogfile", pass_prefix, "-map", "0:a:0?"]
            .iter()
            .map(|part| (*part).to_string()),
    );
    if let Some(audio_bps) = plan.audio_bps {
        let kbps = (audio_bps + 500) / 1000;
        let channels = plan.audio_channels.unwrap_or(2);
        cmd.extend(
            [
                "-c:a",
                "aac",
                "-b:a",
                &format!("{kbps}k"),
                "-ar",
                "48000",
                "-ac",
                &channels.to_string(),
            ]
            .iter()
            .map(|part| (*part).to_string()),
        );
    } else {
        cmd.push("-an".to_string());
    }
    cmd.extend(
        [
            "-sn",
            "-dn",
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-threads",
            "2",
            "-movflags",
            "+faststart",
            "-f",
            "mp4",
        ]
        .iter()
        .map(|part| (*part).to_string()),
    );
    cmd.push(path_text(temp_output));
    cmd
}

/// Run one ffmpeg pass, translating `-progress pipe:1` into overall percent.
fn run_encode_pass(
    cmd: &[String],
    label: &str,
    duration: f64,
    base_percent: f64,
    span_percent: f64,
    callback: &Option<ProgressCallback>,
) -> Result<()> {
    report(callback, label, Some(base_percent));
    let mut out_time_us: Option<f64> = None;
    let mut out_time_clock: Option<f64> = None;
    let options = RunOptions {
        check: true,
        low_priority: true,
        timeout_ms: ENCODE_TIMEOUT_MS,
    };
    tools::run_streaming(cmd, options, |line| {
        let Some((key, value)) = line.split_once('=') else {
            return;
        };
        let value = value.trim();
        match key.trim() {
            "out_time_us" => {
                if let Ok(us) = value.parse::<i64>() {
                    if us >= 0 {
                        out_time_us = Some(us as f64 / 1_000_000.0);
                    }
                }
            }
            "out_time_ms" => {
                // Older ffmpeg builds only emit out_time_ms (also microseconds).
                if out_time_us.is_none() {
                    if let Ok(us) = value.parse::<i64>() {
                        if us >= 0 {
                            out_time_us = Some(us as f64 / 1_000_000.0);
                        }
                    }
                }
            }
            "out_time" => {
                out_time_clock = parse_clock_time(value);
            }
            "progress" => {
                if let Some(seconds) = out_time_us.or(out_time_clock) {
                    let fraction = (seconds / duration).clamp(0.0, 1.0);
                    report(
                        callback,
                        label,
                        Some(base_percent + span_percent * fraction),
                    );
                }
                out_time_clock = None;
            }
            _ => {}
        }
    })?;
    Ok(())
}

/// True when the top-level MP4 `moov` box sits before `mdat`.
pub fn mp4_faststart(path: &Path) -> Result<bool> {
    let mut file = File::open(path)
        .map_err(|error| DiscordVideoError::new(format!("{}: {error}", path.display())))?;
    let length = file
        .metadata()
        .map_err(|error| DiscordVideoError::new(error.to_string()))?
        .len();
    let mut offset = 0u64;
    let mut moov: Option<u64> = None;
    let mut mdat: Option<u64> = None;
    while offset.saturating_add(8) <= length {
        file.seek(SeekFrom::Start(offset))
            .map_err(|error| DiscordVideoError::new(error.to_string()))?;
        let mut header = [0u8; 16];
        file.read_exact(&mut header[..8])
            .map_err(|error| DiscordVideoError::new(error.to_string()))?;
        let size32 = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let kind = [header[4], header[5], header[6], header[7]];
        let (size, header_len) = if size32 == 1 {
            file.read_exact(&mut header[8..16])
                .map_err(|error| DiscordVideoError::new(error.to_string()))?;
            let large = u64::from_be_bytes([
                header[8], header[9], header[10], header[11], header[12], header[13], header[14],
                header[15],
            ]);
            (large, 16u64)
        } else if size32 == 0 {
            (length.saturating_sub(offset), 8u64)
        } else {
            (size32 as u64, 8u64)
        };
        if size < header_len {
            return Ok(false);
        }
        if kind == *b"moov" && moov.is_none() {
            moov = Some(offset);
        } else if kind == *b"mdat" && mdat.is_none() {
            mdat = Some(offset);
        }
        if moov.is_some() && mdat.is_some() {
            break;
        }
        match offset.checked_add(size) {
            Some(next) if next > offset => offset = next,
            _ => break,
        }
    }
    Ok(matches!((moov, mdat), (Some(m), Some(d)) if m < d))
}

/// The re-encode is frame-accurate, so the finished duration may differ from
/// the request by at most a couple of frames plus muxer rounding.
fn duration_tolerance(fps: f64) -> f64 {
    let fps = if fps.is_finite() && fps >= 1.0 {
        fps
    } else {
        30.0
    };
    (2.0 / fps).max(0.05) + 0.05
}

/// Shrink (and optionally trim) one video under `max_bytes` (never above
/// [`HARD_LIMIT_BYTES`]) and return the report as JSON.
pub fn shrink(input: &str, options: ShrinkOptions) -> Result<Value> {
    let started = Instant::now();
    let progress = &options.progress;

    let max_bytes = options.max_bytes.unwrap_or(HARD_LIMIT_BYTES);
    if max_bytes == 0 {
        return Err(DiscordVideoError::new(
            "The output size limit must be at least 1 byte.",
        ));
    }
    if max_bytes > HARD_LIMIT_BYTES {
        return Err(DiscordVideoError::new(format!(
            "The Discord limit is {} bytes ({}). max-bytes can lower that cap, not raise it.",
            HARD_LIMIT_BYTES,
            megabytes(HARD_LIMIT_BYTES)
        )));
    }

    report(progress, "Reading video info…", Some(1.0));
    let input_path = resolve_path(input);
    let metadata = fs::metadata(&input_path).map_err(|error| {
        DiscordVideoError::new(format!(
            "Could not open \"{}\": {error}",
            input_path.display()
        ))
    })?;
    if !metadata.is_file() {
        return Err(DiscordVideoError::new(format!(
            "\"{}\" is not a file.",
            input_path.display()
        )));
    }
    cancel::check()?;
    // Validate arguments and the input path before requiring ffmpeg/ffprobe,
    // so bad usage is reported the same way on a PC without the tools.
    tools::ensure_tools()?;
    let media = probe::probe_media(&input_path)?;
    let trim = plan::resolve_trim(options.start, options.end, media.duration)?;
    let source_spec = SourceSpec::from_media(&media);
    let output_path = output::resolve_output_path(&input_path, options.out.as_deref())?;
    let temp_path = output::temp_output_path(&output_path);
    let mut temp_guard = TempFileGuard::new(temp_path.clone());
    let pass_dir = fresh_pass_dir()?;
    let _pass_guard = TempDirGuard(pass_dir.clone());

    report(
        progress,
        format!(
            "Planning bitrate for {} MB ({} kept)…",
            megabytes(max_bytes).trim_end_matches(" MB"),
            clock(trim.duration)
        ),
        Some(4.0),
    );

    let mut total_bps = plan::initial_total_bps(&source_spec, &trim, max_bytes);
    let mut attempts = 0u32;
    let mut accepted: Option<(EncodePlan, u64)> = None;
    let mut last_size = 0u64;
    let input_arg = path_text(&input_path);
    let ffmpeg = path_text(&tools::ffmpeg());

    for attempt in 0..=MAX_RETRIES {
        cancel::check()?;
        let plan = plan::plan_with_total(&source_spec, &trim, max_bytes, total_bps)?;
        attempts = attempt + 1;
        if attempt > 0 {
            report(
                progress,
                format!("Lowering the bitrate and retrying (attempt {attempts})…"),
                Some(4.0),
            );
        }
        let prefix = path_text(&pass_dir.join(format!("x264pass-{attempts}")));

        let suffix = if attempts > 1 {
            format!(" (attempt {attempts})")
        } else {
            String::new()
        };
        let label1 = format!("Encoding pass 1 of 2{suffix}…");
        cancel::check()?;
        run_encode_pass(
            &pass1_command(&ffmpeg, &input_arg, &trim, &plan, &prefix),
            &label1,
            trim.duration,
            PASS1_BASE,
            PASS1_SPAN,
            progress,
        )?;

        let label2 = format!("Encoding pass 2 of 2{suffix}…");
        cancel::check()?;
        run_encode_pass(
            &pass2_command(&ffmpeg, &input_arg, &trim, &plan, &prefix, &temp_path),
            &label2,
            trim.duration,
            PASS2_BASE,
            PASS2_SPAN,
            progress,
        )?;

        let actual = fs::metadata(&temp_path)
            .map_err(|error| {
                DiscordVideoError::processing(format!(
                    "ffmpeg finished but the output file is missing: {error}"
                ))
            })?
            .len();
        if actual == 0 {
            return Err(DiscordVideoError::processing(
                "ffmpeg produced an empty file. No output was saved.",
            ));
        }
        if actual <= max_bytes {
            accepted = Some((plan, actual));
            break;
        }
        last_size = actual;
        if attempt == MAX_RETRIES {
            break;
        }
        report(
            progress,
            format!(
                "Output was {} — lowering the bitrate and retrying…",
                megabytes(actual)
            ),
            Some(46.0),
        );
        total_bps = plan::retry_total_bps(&plan, actual, max_bytes);
    }

    let Some((plan, measured_size)) = accepted else {
        // The guard removes the oversized staged file when we return.
        return Err(DiscordVideoError::processing(format!(
            "Could not bring the output under {} after {} attempts (the last result was {}). No file was saved.",
            megabytes(max_bytes),
            attempts,
            megabytes(last_size)
        )));
    };

    report(
        progress,
        "Checking the final size, streams and duration…",
        Some(96.0),
    );
    cancel::check()?;
    let output_info = probe::probe_media(&temp_path)?;
    let staged_size = fs::metadata(&temp_path)
        .map_err(|error| DiscordVideoError::processing(error.to_string()))?
        .len();
    if staged_size != measured_size || staged_size > max_bytes {
        return Err(DiscordVideoError::processing(format!(
            "Final size check failed: {} bytes against a {} byte cap. No file was saved.",
            staged_size, max_bytes
        )));
    }
    if output_info.video.codec_name != "h264" {
        return Err(DiscordVideoError::processing(format!(
            "Output video codec is \"{}\", expected H.264. No file was saved.",
            output_info.video.codec_name
        )));
    }
    if output_info.video.pix_fmt.as_deref() != Some("yuv420p") {
        return Err(DiscordVideoError::processing(format!(
            "Output pixel format is \"{}\", expected yuv420p. No file was saved.",
            output_info.video.pix_fmt.as_deref().unwrap_or("unknown")
        )));
    }
    if plan.audio_bps.is_some()
        && output_info.audio.as_ref().map(|a| a.codec_name.as_str()) != Some("aac")
    {
        return Err(DiscordVideoError::processing(
            "Output audio stream is missing or not AAC. No file was saved.",
        ));
    }
    let delta = (output_info.duration - trim.duration).abs();
    let tolerance = duration_tolerance(media.video.fps);
    if delta > tolerance {
        return Err(DiscordVideoError::processing(format!(
            "Output duration {:.3} s does not match the requested {:.3} s (difference {:.3} s, allowed {:.3} s). No file was saved.",
            output_info.duration, trim.duration, delta, tolerance
        )));
    }
    cancel::check()?;
    let faststart = mp4_faststart(&temp_path)?;

    // Everything checked: move the staged MP4 into its final place.
    if output_path.exists() {
        fs::remove_file(&output_path).map_err(|error| {
            DiscordVideoError::processing(format!(
                "Could not replace \"{}\": {error}",
                output_path.display()
            ))
        })?;
    }
    fs::rename(&temp_path, &output_path).map_err(|error| {
        DiscordVideoError::processing(format!(
            "Could not save \"{}\": {error}",
            output_path.display()
        ))
    })?;
    temp_guard.disarm();
    let final_size = match fs::metadata(&output_path) {
        Ok(meta) => meta.len(),
        Err(error) => {
            let _ = fs::remove_file(&output_path);
            return Err(DiscordVideoError::processing(format!(
                "Could not confirm the saved file: {error}"
            )));
        }
    };
    if final_size != staged_size || final_size > max_bytes {
        let _ = fs::remove_file(&output_path);
        return Err(DiscordVideoError::processing(format!(
            "Saved size check failed: {} bytes against a {} byte cap. The file was removed.",
            final_size, max_bytes
        )));
    }

    let input_size = media.size_bytes;
    let reduction = if input_size > 0 {
        round((1.0 - final_size as f64 / input_size as f64) * 100.0, 1)
    } else {
        0.0
    };
    let trimmed_seconds = trim.trimmed_seconds(media.duration);
    report(progress, "Done.", Some(100.0));

    let report = json!({
        "status": "success",
        "tool": TOOL,
        "version": VERSION,
        "input": {
            "path": path_text(&input_path),
            "name": file_name(&input_path),
            "size_bytes": input_size,
            "duration_seconds": round(media.duration, 3),
            "width": media.video.width,
            "height": media.video.height,
            "fps": round(media.video.fps, 2),
            "video_codec": media.video.codec_name,
            "audio_codec": media.audio.as_ref().map(|audio| audio.codec_name.clone()),
            "audio_channels": media.audio.as_ref().map(|audio| audio.channels),
        },
        "trim": {
            "start_seconds": round(trim.start, 3),
            "end_seconds": round(trim.end, 3),
            "duration_seconds": round(trim.duration, 3),
            "trimmed_seconds": round(trimmed_seconds, 3),
            "is_full_clip": trim.is_full_clip(media.duration),
        },
        "plan": {
            "max_bytes": max_bytes,
            "target_bytes": (max_bytes as f64 * TARGET_FILL).floor() as u64,
            "tier": plan.tier,
            "width": plan.width,
            "height": plan.height,
            "scaled": plan.scaled,
            "video_bps": plan.video_bps,
            "video_kbps": plan.video_kbps(),
            "audio_bps": plan.audio_bps,
            "audio_kbps": plan.audio_kbps(),
            "total_bps": plan.total_bps,
        },
        "output": {
            "path": path_text(&output_path),
            "name": file_name(&output_path),
            "size_bytes": final_size,
            "duration_seconds": round(output_info.duration, 3),
            "width": output_info.video.width,
            "height": output_info.video.height,
            "fps": round(output_info.video.fps, 2),
            "video_codec": output_info.video.codec_name,
            "pix_fmt": output_info.video.pix_fmt,
            "audio_codec": output_info.audio.as_ref().map(|audio| audio.codec_name.clone()),
            "audio_channels": output_info.audio.as_ref().map(|audio| audio.channels),
            "max_bytes": max_bytes,
            "headroom_bytes": max_bytes - final_size,
            "under_limit": final_size <= max_bytes,
            "faststart": faststart,
            "attempts": attempts,
            "encode_passes": 2,
            "reduction_percent": reduction,
            "duration_delta_seconds": round(delta, 3),
        },
        "paths": {
            "video": path_text(&output_path),
        },
        "elapsed_seconds": round(started.elapsed().as_secs_f64(), 2),
    });
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_time_parses_ffmpeg_output() {
        assert_eq!(parse_clock_time("00:00:01.500000"), Some(1.5));
        assert_eq!(parse_clock_time("01:02:03.250000"), Some(3723.25));
        assert_eq!(parse_clock_time("garbage"), None);
        assert_eq!(parse_clock_time("00:01"), None);
    }

    #[test]
    fn duration_tolerance_allows_a_couple_of_frames() {
        assert!((duration_tolerance(30.0) - 0.116_666_666_7).abs() < 1e-6);
        assert!((duration_tolerance(60.0) - 0.10).abs() < 1e-9);
        assert!((duration_tolerance(0.0) - 0.116_666_666_7).abs() < 1e-6);
    }

    #[test]
    fn pass1_uses_null_output_and_both_passes_use_two_threads() {
        let trim = TrimRange {
            start: 3.0,
            end: 8.0,
            duration: 5.0,
        };
        let plan = EncodePlan {
            width: 1280,
            height: 720,
            tier: "720p",
            video_bps: 2_000_000,
            audio_bps: Some(96_000),
            audio_channels: Some(2),
            total_bps: 2_096_000,
            scaled: true,
            duration: 5.0,
        };
        let p1 = pass1_command("ffmpeg", "in.mp4", &trim, &plan, "pref");
        assert!(p1.iter().any(|arg| arg == "1"));
        assert!(p1.iter().any(|arg| arg == "NUL" || arg == "/dev/null"));
        assert!(p1.iter().any(|arg| arg == "-an"));
        assert!(p1.windows(2).any(|pair| pair == ["-filter_threads", "2"]));
        assert_eq!(p1.iter().filter(|arg| *arg == "-threads").count(), 2);
        assert!(p1.windows(2).any(|pair| pair == ["-b:v", "2000000"]));
        assert!(p1
            .windows(2)
            .any(|pair| pair == ["-vf", "scale=1280:720:flags=lanczos"]));
        assert!(p1.windows(2).any(|pair| pair == ["-ss", "3.000000"]));
        assert!(p1.windows(2).any(|pair| pair == ["-t", "5.000000"]));

        let p2 = pass2_command(
            "ffmpeg",
            "in.mp4",
            &trim,
            &plan,
            "pref",
            Path::new("out.part.mp4"),
        );
        assert!(p2.windows(2).any(|pair| pair == ["-pass", "2"]));
        assert!(p2.windows(2).any(|pair| pair == ["-b:a", "96k"]));
        assert!(p2
            .windows(2)
            .any(|pair| pair == ["-movflags", "+faststart"]));
        assert!(p2.windows(2).any(|pair| pair == ["-ar", "48000"]));
        assert_eq!(p2.last().map(String::as_str), Some("out.part.mp4"));
        assert!(!p2.iter().any(|arg| arg == "-an"));
    }

    #[test]
    fn silent_plan_skips_audio_options() {
        let trim = TrimRange {
            start: 0.0,
            end: 4.0,
            duration: 4.0,
        };
        let plan = EncodePlan {
            width: 1920,
            height: 1080,
            tier: "1080p",
            video_bps: 4_000_000,
            audio_bps: None,
            audio_channels: None,
            total_bps: 4_000_000,
            scaled: false,
            duration: 4.0,
        };
        let p2 = pass2_command(
            "ffmpeg",
            "in.mp4",
            &trim,
            &plan,
            "pref",
            Path::new("out.part.mp4"),
        );
        assert!(p2.iter().any(|arg| arg == "-an"));
        assert!(!p2.iter().any(|arg| arg == "-c:a"));
        assert!(!p2.iter().any(|arg| arg == "-vf"));
    }
}
