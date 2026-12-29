//! Output naming: `<stem>.discord.mp4` beside the input (unique if taken) or an
//! explicit `--out` file/directory. The input path is never chosen as output.

use std::fs;
use std::path::{Path, PathBuf};

use crate::errors::{DiscordVideoError, Result};
use crate::types::resolve_path;

pub fn base_output_name(input: &Path) -> String {
    let stem = input
        .file_stem()
        .map(|value| value.to_string_lossy().into_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "video".to_string());
    format!("{stem}.discord.mp4")
}

/// First free `<stem>.discord.mp4`, `<stem>.discord-2.mp4`, ... in `dir`.
pub fn unique_output_path(dir: &Path, input: &Path) -> Result<PathBuf> {
    let stem = input
        .file_stem()
        .map(|value| value.to_string_lossy().into_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "video".to_string());
    for index in 1..=9999u32 {
        let name = if index == 1 {
            format!("{stem}.discord.mp4")
        } else {
            format!("{stem}.discord-{index}.mp4")
        };
        let candidate = dir.join(name);
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err(DiscordVideoError::new(format!(
        "Could not find a free output name in \"{}\".",
        dir.display()
    )))
}

fn absolute(path: &Path) -> PathBuf {
    resolve_path(&path.to_string_lossy())
}

fn same_file_path(a: &Path, b: &Path) -> bool {
    let a = absolute(a);
    let b = absolute(b);
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// Resolve where the MP4 will be written.
///
/// - `out = None`: beside the input, unique `<stem>.discord.mp4`.
/// - `out` ends in `.mp4` (or is an existing file): that exact file, overwritten
///   on success unless it is the input itself.
/// - otherwise: a directory (created if needed) with a unique name inside.
pub fn resolve_output_path(input: &Path, out: Option<&Path>) -> Result<PathBuf> {
    let input = absolute(input);
    let Some(raw) = out else {
        let dir = input
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        return unique_output_path(&dir, &input);
    };
    let target = absolute(raw);
    let is_mp4_name = target
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"));
    let explicit_file = target.is_file() || (!target.is_dir() && is_mp4_name);
    let final_path = if explicit_file {
        if let Some(parent) = target.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|error| {
                    DiscordVideoError::new(format!(
                        "Could not create \"{}\": {error}",
                        parent.display()
                    ))
                })?;
            }
        }
        target
    } else {
        fs::create_dir_all(&target).map_err(|error| {
            DiscordVideoError::new(format!(
                "Could not create \"{}\": {error}",
                target.display()
            ))
        })?;
        unique_output_path(&target, &input)?
    };
    if same_file_path(&input, &final_path) {
        return Err(DiscordVideoError::new(
            "Refusing to overwrite the original video. Choose a different output name.",
        ));
    }
    Ok(final_path)
}

/// Staging name beside the final output. `*.part.mp4` is gitignored and removed
/// on failure/cancel.
pub fn temp_output_path(final_path: &Path) -> PathBuf {
    let name = final_path
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video.discord.mp4".to_string());
    final_path.with_file_name(format!("{name}.{}.part.mp4", std::process::id()))
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "discord-video-output-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn names_output_beside_input_and_avoids_collisions() {
        let dir = scratch("unique");
        let input = dir.join("My Clip.mov");
        fs::write(&input, b"x").unwrap();

        let first = resolve_output_path(&input, None).unwrap();
        assert_eq!(first, dir.join("My Clip.discord.mp4"));
        fs::write(&first, b"existing").unwrap();

        let second = resolve_output_path(&input, None).unwrap();
        assert_eq!(second, dir.join("My Clip.discord-2.mp4"));
        fs::write(&second, b"existing").unwrap();

        let third = resolve_output_path(&input, None).unwrap();
        assert_eq!(third, dir.join("My Clip.discord-3.mp4"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn explicit_file_overwrites_but_directory_gets_unique_name() {
        let dir = scratch("explicit");
        let input = dir.join("clip.mp4");
        fs::write(&input, b"x").unwrap();

        let exact = dir.join("custom.mp4");
        fs::write(&exact, b"old").unwrap();
        assert_eq!(
            resolve_output_path(&input, Some(&exact)).unwrap(),
            dir.join("custom.mp4")
        );

        let out_dir = dir.join("nested").join("outputs");
        let chosen = resolve_output_path(&input, Some(&out_dir)).unwrap();
        assert_eq!(chosen, out_dir.join("clip.discord.mp4"));
        assert!(out_dir.is_dir());
        fs::write(&chosen, b"existing").unwrap();
        let next = resolve_output_path(&input, Some(&out_dir)).unwrap();
        assert_eq!(next, out_dir.join("clip.discord-2.mp4"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_to_overwrite_the_input() {
        let dir = scratch("same");
        let input = dir.join("clip.mp4");
        fs::write(&input, b"x").unwrap();
        let error = resolve_output_path(&input, Some(&input)).unwrap_err();
        assert!(
            error.message.contains("Refusing to overwrite"),
            "{}",
            error.message
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn temp_file_sits_beside_final_output_and_is_a_part_file() {
        let final_path = Path::new("C:\\Videos\\clip.discord.mp4");
        let temp = temp_output_path(final_path);
        assert_eq!(temp.parent(), final_path.parent());
        let name = temp.file_name().unwrap().to_string_lossy();
        assert!(name.ends_with(".part.mp4"), "{name}");
        assert!(name.starts_with("clip.discord.mp4."), "{name}");
    }
}
