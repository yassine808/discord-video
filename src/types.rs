//! Shared shapes and constants for the engine.

use std::path::{Component, Path, PathBuf};

pub const TOOL: &str = "discord-video";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Discord's standard upload limit, treated as a hard cap in decimal bytes.
pub const HARD_LIMIT_BYTES: u64 = 20_000_000;
/// Shortest trim range the engine accepts.
pub const MIN_TRIM_SECONDS: f64 = 0.1;
/// Extra encode attempts after an oversized result.
pub const MAX_RETRIES: u32 = 3;
pub const SUPPORTED_SUFFIXES: &[&str] = &["mp4", "mov", "mkv", "webm", "m4v", "avi"];

#[derive(Debug, Clone)]
pub struct VideoInfo {
    pub codec_name: String,
    /// Display dimensions (rotation metadata applied).
    pub width: u32,
    pub height: u32,
    pub coded_width: u32,
    pub coded_height: u32,
    pub rotation_degrees: i32,
    pub fps: f64,
    pub fps_text: String,
    pub pix_fmt: Option<String>,
    pub duration: f64,
}

#[derive(Debug, Clone)]
pub struct AudioInfo {
    pub codec_name: String,
    pub channels: u32,
    pub sample_rate: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct MediaInfo {
    pub container: Option<String>,
    pub duration: f64,
    pub size_bytes: u64,
    pub video: VideoInfo,
    pub audio: Option<AudioInfo>,
}

#[derive(Debug, Clone)]
pub struct Progress {
    pub message: String,
    /// Overall completion from 0 to 100 when known.
    pub percent: Option<f64>,
}

impl Progress {
    pub fn new(message: impl Into<String>, percent: Option<f64>) -> Self {
        Self {
            message: message.into(),
            percent: percent.map(|value| value.clamp(0.0, 100.0)),
        }
    }
}

pub type ProgressCallback = Box<dyn Fn(&Progress) + Send + Sync + 'static>;

pub fn round6(value: f64) -> f64 {
    (value * 1e6).round() / 1e6
}

pub fn round(value: f64, digits: i32) -> f64 {
    let factor = 10_f64.powi(digits);
    (value * factor).round() / factor
}

/// `m:ss.s` (or `h:mm:ss.s`) for terminals and logs.
pub fn clock(seconds: f64) -> String {
    let value = if seconds.is_finite() {
        seconds.max(0.0)
    } else {
        0.0
    };
    let total_tenths = (value * 10.0).round() as u64;
    let tenths = total_tenths % 10;
    let total_seconds = total_tenths / 10;
    let seconds = total_seconds % 60;
    let minutes = (total_seconds / 60) % 60;
    let hours = total_seconds / 3600;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}.{tenths}")
    } else {
        format!("{minutes}:{seconds:02}.{tenths}")
    }
}

/// Decimal megabytes with one decimal, matching the UI.
pub fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

/// Absolute, lexically normalised path (no `\\?\` prefix).
pub fn resolve_path(input: &str) -> PathBuf {
    let path = Path::new(input);
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    normalize_path(&absolute)
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}
