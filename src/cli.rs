//! Command line for the shrink engine:
//!   shrink <input> [--start TIME] [--end TIME] [--out PATH] [--max-bytes N] [--json]
//!   probe <input> [--json]
//!   --version

use std::path::PathBuf;

use serde_json::Value;

use crate::errors::{DiscordVideoError, Result};
use crate::process::{self, ShrinkOptions};
use crate::types::{megabytes, Progress, ProgressCallback, TOOL, VERSION};

pub fn usage() -> String {
    [
        "usage: discord-video <command> [options]",
        "",
        "commands:",
        "  shrink <input> [--start TIME] [--end TIME] [--out PATH] [--max-bytes N] [--json]",
        "      re-encode the clip (optionally trimmed) into an MP4 under 20 MB",
        "  probe <input> [--json]",
        "      read duration, dimensions, frame rate and audio info",
        "",
        "options:",
        "  --start TIME     trim start in seconds or m:ss.s (default: start of video)",
        "  --end TIME       trim end in seconds or m:ss.s (default: end of video)",
        "  --out PATH       output .mp4 file or directory (default: beside input)",
        "  --max-bytes N    lower the cap; never above 20,000,000 bytes",
        "  --json           print the result as JSON",
        "  --version        print the version",
    ]
    .join("\n")
}

fn value(args: &[String], name: &str) -> Result<Option<String>> {
    let Some(index) = args.iter().position(|arg| arg == name) else {
        return Ok(None);
    };
    let found = args
        .get(index + 1)
        .cloned()
        .ok_or_else(|| DiscordVideoError::new(format!("Missing value for {name}. See --help.")))?;
    Ok(Some(found))
}

fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|arg| arg == name)
}

const VALUE_OPTIONS: &[&str] = &["--start", "--end", "--out", "--max-bytes"];

fn find_input(args: &[String]) -> Option<String> {
    let mut index = 0usize;
    while index < args.len() {
        let arg = &args[index];
        if VALUE_OPTIONS.contains(&arg.as_str()) {
            index += 2;
            continue;
        }
        if arg.starts_with("--") {
            index += 1;
            continue;
        }
        return Some(arg.clone());
    }
    None
}

/// Parse `12.5` (seconds) or `m:ss.s` / `h:mm:ss.s` into seconds.
pub fn parse_time(text: &str) -> Option<f64> {
    let cleaned = text.trim().replace(',', ".");
    if cleaned.is_empty() {
        return None;
    }
    if !cleaned.contains(':') {
        let value: f64 = cleaned.parse().ok()?;
        return value.is_finite().then_some(value);
    }
    let parts: Vec<&str> = cleaned.split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let mut total = 0.0;
    for (index, part) in parts.iter().enumerate() {
        let value: f64 = part.trim().parse().ok()?;
        if !value.is_finite() || value < 0.0 {
            return None;
        }
        let is_last = index + 1 == parts.len();
        if !is_last && (value.fract() != 0.0 || value >= 60.0) {
            return None;
        }
        if is_last && parts.len() > 1 && value >= 60.0 {
            return None;
        }
        total = total * 60.0 + value;
    }
    Some(total)
}

fn parse_time_option(args: &[String], name: &str) -> Result<Option<f64>> {
    let Some(raw) = value(args, name)? else {
        return Ok(None);
    };
    let parsed = parse_time(&raw).ok_or_else(|| {
        DiscordVideoError::invalid_trim(format!(
            "Could not read {name} \"{raw}\". Use seconds (12.5) or m:ss.s (0:12.5)."
        ))
    })?;
    Ok(Some(parsed))
}

fn print_probe(info: &Value) {
    println!("Input       : {}", text(info.get("path")));
    println!(
        "Size        : {}",
        megabytes(number(info.get("size_bytes"), 0.0) as u64)
    );
    println!(
        "Duration    : {:.3} s ({})",
        number(info.get("duration_seconds"), 0.0),
        crate::types::clock(number(info.get("duration_seconds"), 0.0))
    );
    println!(
        "Video       : {} {}x{} at {} fps",
        text(info.get("video_codec")),
        number(info.get("width"), 0.0) as u32,
        number(info.get("height"), 0.0) as u32,
        number(info.get("fps"), 0.0)
    );
    match info.get("audio_codec").and_then(Value::as_str) {
        Some(codec) => println!(
            "Audio       : {} ({} channel(s))",
            codec,
            number(info.get("audio_channels"), 0.0) as u32
        ),
        None => println!("Audio       : none"),
    }
    println!(
        "Output cap  : {} bytes ({}); shortest trim {:.1} s",
        number(info.get("max_bytes"), 0.0) as u64,
        megabytes(number(info.get("max_bytes"), 0.0) as u64),
        number(info.get("min_trim_seconds"), 0.0)
    );
}

fn print_shrink_result(result: &Value) {
    let empty = Value::Object(Default::default());
    let output = result.get("output").unwrap_or(&empty);
    let trim = result.get("trim").unwrap_or(&empty);
    let plan = result.get("plan").unwrap_or(&empty);
    println!("Saved        : {}", text(output.get("path")));
    println!(
        "Size         : {} ({} bytes) — limit {} ({} under)",
        megabytes(number(output.get("size_bytes"), 0.0) as u64),
        number(output.get("size_bytes"), 0.0) as u64,
        megabytes(number(output.get("max_bytes"), 0.0) as u64),
        megabytes(number(output.get("headroom_bytes"), 0.0) as u64)
    );
    println!(
        "Duration     : {:.3} s (kept {:.3} s–{:.3} s, trimmed {:.3} s)",
        number(output.get("duration_seconds"), 0.0),
        number(trim.get("start_seconds"), 0.0),
        number(trim.get("end_seconds"), 0.0),
        number(trim.get("trimmed_seconds"), 0.0)
    );
    println!(
        "Video        : H.264 {}x{} yuv420p, {} kbps (2-pass)",
        number(output.get("width"), 0.0) as u32,
        number(output.get("height"), 0.0) as u32,
        number(plan.get("video_kbps"), 0.0) as u32
    );
    match output.get("audio_codec").and_then(Value::as_str) {
        Some(codec) => println!(
            "Audio        : {} {} channel(s), {} kbps",
            codec,
            number(output.get("audio_channels"), 0.0) as u32,
            number(plan.get("audio_kbps"), 0.0) as u32
        ),
        None => println!("Audio        : none"),
    }
    println!(
        "Attempts     : {} ({} passes each{})",
        number(output.get("attempts"), 0.0) as u32,
        number(output.get("encode_passes"), 0.0) as u32,
        if output.get("faststart").and_then(Value::as_bool) == Some(true) {
            "; faststart"
        } else {
            ""
        }
    );
    println!(
        "Reduction    : {}% smaller than the source ({} s elapsed)",
        number(output.get("reduction_percent"), 0.0),
        number(result.get("elapsed_seconds"), 0.0)
    );
}

fn text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        Some(Value::Null) | None => "null".to_string(),
        Some(other) => serde_json::to_string(other).unwrap_or_else(|_| "null".to_string()),
    }
}

fn number(value: Option<&Value>, fallback: f64) -> f64 {
    match value {
        Some(Value::Number(number)) => number.as_f64().unwrap_or(fallback),
        Some(Value::String(text)) => text.trim().parse().unwrap_or(fallback),
        _ => fallback,
    }
}

fn run_probe(input: Option<String>, rest: &[String]) -> Result<()> {
    let input = input.ok_or_else(|| DiscordVideoError::new("probe needs an input file."))?;
    let info = process::inspect(&input)?;
    if has_flag(rest, "--json") {
        let text = serde_json::to_string_pretty(&info)
            .map_err(|error| DiscordVideoError::new(error.to_string()))?;
        println!("{text}");
    } else {
        print_probe(&info);
    }
    Ok(())
}

fn run_shrink(input: Option<String>, rest: &[String]) -> Result<()> {
    let input = input.ok_or_else(|| DiscordVideoError::new("shrink needs an input file."))?;
    let start = parse_time_option(rest, "--start")?;
    let end = parse_time_option(rest, "--end")?;
    let out = value(rest, "--out")?.map(PathBuf::from);
    let max_bytes = match value(rest, "--max-bytes")? {
        Some(raw) => Some(raw.trim().parse::<u64>().map_err(|_| {
            DiscordVideoError::new(format!(
                "Could not read --max-bytes \"{raw}\". Use a whole number of bytes."
            ))
        })?),
        None => None,
    };
    let json = has_flag(rest, "--json");
    let progress: Option<ProgressCallback> = if json {
        None
    } else {
        Some(Box::new(|progress: &Progress| {
            let percent = progress
                .percent
                .map(|value| format!(" {:>3.0}%", value))
                .unwrap_or_default();
            eprintln!("{}{}", progress.message, percent);
        }))
    };
    let result = process::shrink(
        &input,
        ShrinkOptions {
            out,
            start,
            end,
            max_bytes,
            progress,
        },
    )?;
    if json {
        let text = serde_json::to_string_pretty(&result)
            .map_err(|error| DiscordVideoError::new(error.to_string()))?;
        println!("{text}");
    } else {
        print_shrink_result(&result);
    }
    Ok(())
}

pub fn run_cli(args: &[String]) -> i32 {
    if has_flag(args, "--version") || has_flag(args, "-V") {
        println!("{TOOL} {VERSION}");
        return 0;
    }
    let Some(command) = args.first() else {
        println!("{}", usage());
        return 1;
    };
    if command == "help" || command == "-h" || command == "--help" {
        println!("{}", usage());
        return 0;
    }
    let rest: Vec<String> = args.iter().skip(1).cloned().collect();
    let input = find_input(&rest);
    let outcome = match command.as_str() {
        "shrink" => run_shrink(input, &rest),
        "probe" => run_probe(input, &rest),
        _ => {
            println!("{}", usage());
            return 1;
        }
    };
    match outcome {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("error: {}", error.message);
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_seconds_and_clock_times() {
        assert_eq!(parse_time("12.5"), Some(12.5));
        assert_eq!(parse_time("0:12.5"), Some(12.5));
        assert_eq!(parse_time("1:02.25"), Some(62.25));
        assert_eq!(parse_time("1:02:03.5"), Some(3723.5));
        assert_eq!(parse_time(" 0,5 "), Some(0.5));
        assert_eq!(parse_time(""), None);
        assert_eq!(parse_time("abc"), None);
        assert_eq!(parse_time("1:75"), None);
        assert_eq!(parse_time("1:2:3:4"), None);
        assert_eq!(parse_time("1:60:00"), None);
    }

    #[test]
    fn finds_input_between_options() {
        let first = split(&["--start", "1.5", "clip.mp4", "--end", "3"]);
        assert_eq!(find_input(&first), Some("clip.mp4".to_string()));
        let second = split(&["--json", "--out", "dir", "clip.mp4"]);
        assert_eq!(find_input(&second), Some("clip.mp4".to_string()));
    }

    fn split(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| (*part).to_string()).collect()
    }
}
