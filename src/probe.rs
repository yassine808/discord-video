//! ffprobe-based reading: media info for planning and for verifying outputs.

use std::path::Path;

use serde_json::Value;

use crate::errors::{DiscordVideoError, Result};
use crate::tools::ffprobe_json;
use crate::types::{AudioInfo, MediaInfo, VideoInfo};

fn arg_list(parts: &[&str], target: &Path) -> Vec<String> {
    let mut args: Vec<String> = parts.iter().map(|part| (*part).to_string()).collect();
    args.push(target.to_string_lossy().into_owned());
    args
}

fn field_f64(value: Option<&Value>, fallback: f64) -> f64 {
    match value {
        Some(Value::Number(number)) => number.as_f64().unwrap_or(fallback),
        Some(Value::String(text)) => text.trim().parse::<f64>().unwrap_or(fallback),
        _ => fallback,
    }
}

fn field_u32(value: Option<&Value>) -> Option<u32> {
    let number = field_f64(value, f64::NAN);
    if number.is_finite() && number >= 0.0 {
        Some(number.trunc() as u32)
    } else {
        None
    }
}

fn string_field(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(text)) if !text.trim().is_empty() => Some(text.clone()),
        _ => None,
    }
}

fn parse_rate(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let rate = match text.split_once('/') {
        Some((num, den)) => {
            let num: f64 = num.trim().parse().ok()?;
            let den: f64 = den.trim().parse().ok()?;
            if den <= 0.0 || num <= 0.0 {
                return None;
            }
            num / den
        }
        None => text.parse::<f64>().ok()?,
    };
    (rate.is_finite() && rate > 0.0 && rate < 10_000.0).then_some(rate)
}

fn rotation_degrees(stream: &Value) -> i32 {
    if let Some(list) = stream.get("side_data_list").and_then(Value::as_array) {
        for entry in list {
            if let Some(rotation) = entry.get("rotation").and_then(Value::as_f64) {
                if rotation.is_finite() {
                    return rotation.round() as i32;
                }
            }
        }
    }
    if let Some(rotate) = stream.pointer("/tags/rotate").and_then(Value::as_str) {
        if let Ok(rotation) = rotate.trim().parse::<f64>() {
            if rotation.is_finite() {
                return rotation.round() as i32;
            }
        }
    }
    0
}

fn display_dimensions(width: u32, height: u32, rotation: i32) -> (u32, u32) {
    let normalized = rotation.rem_euclid(360);
    if normalized == 90 || normalized == 270 {
        (height, width)
    } else {
        (width, height)
    }
}

fn parse_media(data: &Value, size_bytes: u64) -> Result<MediaInfo> {
    let streams = data
        .get("streams")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let format = data.get("format").cloned().unwrap_or(Value::Null);

    let mut video: Option<&Value> = None;
    let mut audio: Option<&Value> = None;
    for stream in &streams {
        match stream.get("codec_type").and_then(Value::as_str) {
            Some("video") if video.is_none() => {
                let attached = stream
                    .pointer("/disposition/attached_pic")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                if attached != 0 {
                    continue;
                }
                video = Some(stream);
            }
            Some("audio") if audio.is_none() => audio = Some(stream),
            _ => {}
        }
    }

    let Some(video) = video else {
        return Err(DiscordVideoError::unsupported_media(
            "No video stream found in this file.",
        ));
    };

    let coded_width = field_u32(video.get("width")).unwrap_or(0);
    let coded_height = field_u32(video.get("height")).unwrap_or(0);
    if coded_width == 0 || coded_height == 0 {
        return Err(DiscordVideoError::unsupported_media(
            "The video stream has no usable dimensions.",
        ));
    }
    let rotation = rotation_degrees(video);
    let (width, height) = display_dimensions(coded_width, coded_height, rotation);

    let avg_rate = string_field(video.get("avg_frame_rate"));
    let real_rate = string_field(video.get("r_frame_rate"));
    let parsed_avg = avg_rate.as_deref().and_then(parse_rate);
    let parsed_real = real_rate.as_deref().and_then(parse_rate);
    let (fps, fps_text) = match (parsed_avg, parsed_real) {
        (Some(rate), _) => (rate, avg_rate.unwrap_or_default()),
        (None, Some(rate)) => (rate, real_rate.unwrap_or_default()),
        (None, None) => (0.0, String::new()),
    };

    let format_duration = field_f64(format.get("duration"), f64::NAN);
    let video_duration = field_f64(video.get("duration"), f64::NAN);
    let audio_duration = audio
        .map(|stream| field_f64(stream.get("duration"), f64::NAN))
        .unwrap_or(f64::NAN);
    let mut duration = format_duration;
    if !(duration.is_finite() && duration > 0.0) {
        duration = video_duration;
    }
    if !(duration.is_finite() && duration > 0.0) {
        duration = audio_duration;
    }
    if !(duration.is_finite() && duration > 0.0) {
        return Err(DiscordVideoError::unsupported_media(
            "Could not read a positive duration for this video.",
        ));
    }

    let video_info = VideoInfo {
        codec_name: video
            .get("codec_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase(),
        width,
        height,
        coded_width,
        coded_height,
        rotation_degrees: rotation,
        fps,
        fps_text,
        pix_fmt: string_field(video.get("pix_fmt")),
        duration: if video_duration.is_finite() && video_duration > 0.0 {
            video_duration
        } else {
            duration
        },
    };

    let audio_info = audio.map(|stream| AudioInfo {
        codec_name: stream
            .get("codec_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase(),
        channels: field_u32(stream.get("channels")).unwrap_or(2).max(1),
        sample_rate: field_u32(stream.get("sample_rate")),
    });

    Ok(MediaInfo {
        container: string_field(format.get("format_name")),
        duration,
        size_bytes,
        video: video_info,
        audio: audio_info,
    })
}

/// Probe a media file. Works for sources (any codec ffmpeg reads) and for
/// checking the encoded MP4; codec expectations are checked by the caller.
pub fn probe_media(target: &Path) -> Result<MediaInfo> {
    let metadata = std::fs::metadata(target).map_err(|error| {
        DiscordVideoError::new(format!("Could not read \"{}\": {error}", target.display()))
    })?;
    if !metadata.is_file() {
        return Err(DiscordVideoError::new(format!(
            "\"{}\" is not a file.",
            target.display()
        )));
    }
    let data = ffprobe_json(
        &arg_list(&["-show_format", "-show_streams", "-of", "json"], target),
        300_000,
    )?;
    parse_media(&data, metadata.len())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_rates() {
        assert_eq!(parse_rate("30/1"), Some(30.0));
        assert_eq!(
            parse_rate("30000/1001").map(|v| (v * 1000.0).round()),
            Some(29970.0)
        );
        assert_eq!(parse_rate("60"), Some(60.0));
        assert_eq!(parse_rate("0/0"), None);
        assert_eq!(parse_rate("30/0"), None);
        assert_eq!(parse_rate(""), None);
    }

    #[test]
    fn applies_rotation_to_display_dimensions() {
        assert_eq!(display_dimensions(1920, 1080, 90), (1080, 1920));
        assert_eq!(display_dimensions(1920, 1080, -90), (1080, 1920));
        assert_eq!(display_dimensions(1920, 1080, 270), (1080, 1920));
        assert_eq!(display_dimensions(1920, 1080, 180), (1920, 1080));
        assert_eq!(display_dimensions(1920, 1080, 0), (1920, 1080));
        assert_eq!(display_dimensions(1920, 1080, 360), (1920, 1080));
    }

    #[test]
    fn parses_rotated_phone_video_with_audio() {
        let data = json!({
            "streams": [
                {
                    "codec_type": "video",
                    "codec_name": "hevc",
                    "width": 1920,
                    "height": 1080,
                    "avg_frame_rate": "30000/1001",
                    "pix_fmt": "yuv420p10le",
                    "duration": "12.5",
                    "side_data_list": [{ "rotation": -90 }]
                },
                {
                    "codec_type": "audio",
                    "codec_name": "aac",
                    "channels": 2,
                    "sample_rate": "48000"
                }
            ],
            "format": { "format_name": "mov,mp4,m4a,3gp,3g2,mj2", "duration": "12.512" }
        });
        let media = parse_media(&data, 1234).expect("parse media");
        assert_eq!(media.video.width, 1080);
        assert_eq!(media.video.height, 1920);
        assert_eq!(media.video.coded_width, 1920);
        assert_eq!(media.video.rotation_degrees, -90);
        assert_eq!(media.video.codec_name, "hevc");
        assert_eq!(media.video.pix_fmt.as_deref(), Some("yuv420p10le"));
        assert!((media.video.fps - 29.97).abs() < 0.01);
        assert!((media.duration - 12.512).abs() < 1e-9);
        let audio = media.audio.expect("audio");
        assert_eq!(audio.channels, 2);
        assert_eq!(audio.sample_rate, Some(48000));
        assert_eq!(media.size_bytes, 1234);
    }

    #[test]
    fn skips_cover_art_and_handles_silent_video() {
        let data = json!({
            "streams": [
                { "codec_type": "video", "codec_name": "mjpeg", "width": 600, "height": 600, "disposition": { "attached_pic": 1 } },
                { "codec_type": "video", "codec_name": "vp9", "width": 1280, "height": 720, "r_frame_rate": "25/1" }
            ],
            "format": { "format_name": "matroska,webm", "duration": "4.0" }
        });
        let media = parse_media(&data, 99).expect("parse media");
        assert_eq!(media.video.codec_name, "vp9");
        assert_eq!(media.video.width, 1280);
        assert_eq!(media.video.fps, 25.0);
        assert!(media.audio.is_none());
    }

    #[test]
    fn rejects_files_without_video_or_duration() {
        let no_video = json!({
            "streams": [{ "codec_type": "audio", "codec_name": "mp3", "channels": 2 }],
            "format": { "duration": "10.0" }
        });
        assert!(parse_media(&no_video, 10).is_err());

        let no_duration = json!({
            "streams": [{ "codec_type": "video", "codec_name": "h264", "width": 640, "height": 360 }],
            "format": {}
        });
        let error = parse_media(&no_duration, 10).unwrap_err();
        assert!(error.message.contains("duration"), "{}", error.message);
    }
}
