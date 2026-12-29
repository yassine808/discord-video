//! Integration checks for the public Rust engine API (no ffmpeg needed; the
//! real encode path is covered by `scripts/ci_e2e.py` and `scripts/smoke-ui.js`).

use std::path::PathBuf;

use discord_video::plan::{initial_total_bps, plan_with_total, resolve_trim, SourceSpec};
use discord_video::process::{shrink, ShrinkOptions};
use discord_video::types::HARD_LIMIT_BYTES;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("discord-video-it-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn plan_stays_under_the_cap_for_a_typical_clip() {
    let source = SourceSpec {
        width: 1920,
        height: 1080,
        audio_channels: Some(2),
        duration: 45.0,
        size_bytes: 120_000_000,
    };
    let trim = resolve_trim(Some(5.0), Some(25.0), source.duration).unwrap();
    let total = initial_total_bps(&source, &trim, HARD_LIMIT_BYTES);
    let plan = plan_with_total(&source, &trim, HARD_LIMIT_BYTES, total).unwrap();
    assert!(plan.audio_bps.is_some());
    assert!(plan.video_bps >= 32_000);
    assert!(plan.total_bps as f64 * trim.duration / 8.0 <= HARD_LIMIT_BYTES as f64);
}

#[test]
fn shrink_refuses_to_raise_the_hard_cap_before_touching_disk() {
    let dir = scratch("cap");
    let input = dir.join("clip.mp4");
    std::fs::write(&input, b"not a real video").unwrap();
    let error = shrink(
        input.to_str().unwrap(),
        ShrinkOptions {
            max_bytes: Some(HARD_LIMIT_BYTES + 1),
            ..Default::default()
        },
    )
    .expect_err("raising the cap must be rejected");
    assert!(error.message.contains("not raise"), "{}", error.message);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shrink_reports_a_missing_input_plainly() {
    let error = shrink(
        "this-file-does-not-exist-anywhere.mp4",
        ShrinkOptions::default(),
    )
    .expect_err("missing input must fail");
    assert!(
        error.message.contains("Could not open"),
        "{}",
        error.message
    );
}
