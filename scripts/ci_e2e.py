#!/usr/bin/env python3
"""End-to-end CLI check used by CI and for local verification.

Creates synthetic clips with ffmpeg, drives the public `discord-video` CLI
through probe and shrink, and checks every promise the app makes:

- the saved MP4 is at or below the 20,000,000 byte cap (and honors --max-bytes);
- a trimmed clip lands on the requested range and is re-encoded H.264/AAC;
- default output names are unique and never overwrite the input;
- the input SHA-256 never changes;
- silent clips, lowered caps and impossible requests are handled honestly.
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
HARD_CAP = 20_000_000
EXE = ".exe" if sys.platform == "win32" else ""


def find_tool(env_name: str, exe_name: str) -> str:
    override = os.environ.get(env_name)
    if override:
        return override
    sibling = os.environ.get("FFMPEG_BINARY")
    if sibling and exe_name == "ffprobe":
        candidate = Path(sibling).with_name(f"ffprobe{EXE}")
        if candidate.is_file():
            return str(candidate)
    found = shutil.which(exe_name)
    if found:
        return found
    recovery = ROOT / "recovery" / "tools" / "ff"
    if recovery.is_dir():
        for build in sorted(recovery.iterdir(), reverse=True):
            candidate = build / "bin" / f"{exe_name}{EXE}"
            if candidate.is_file():
                return str(candidate)
    raise RuntimeError(f"Could not find {exe_name}. Install ffmpeg or set {env_name}.")


def find_cli() -> Path:
    override = os.environ.get("DISCORD_VIDEO_CLI")
    if override:
        path = Path(override)
        if path.is_file():
            return path
        raise RuntimeError(f"DISCORD_VIDEO_CLI does not exist: {path}")
    for profile in ("release", "debug"):
        candidate = ROOT / "target" / profile / f"discord-video{EXE}"
        if candidate.is_file():
            return candidate
    raise RuntimeError(
        "discord-video CLI not built. Run: cargo build --release --bin discord-video"
    )


FFMPEG = find_tool("FFMPEG_BINARY", "ffmpeg")
FFPROBE = find_tool("FFPROBE_BINARY", "ffprobe")
CLI = find_cli()


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def run_cli(*args: str) -> subprocess.CompletedProcess:
    proc = subprocess.run(
        [str(CLI), *args],
        cwd=str(ROOT),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=600,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"CLI failed ({proc.returncode}): {' '.join(args)}\n"
            f"stdout:\n{proc.stdout}\nstderr:\n{proc.stderr}"
        )
    return proc


def run_cli_expect_error(*args: str) -> str:
    proc = subprocess.run(
        [str(CLI), *args],
        cwd=str(ROOT),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=300,
    )
    if proc.returncode == 0:
        raise AssertionError(f"expected a failure but the CLI succeeded: {' '.join(args)}")
    return proc.stderr.strip()


def make_clip(
    target: Path,
    seconds: float,
    width: int,
    height: int,
    fps: int = 30,
    audio: bool = True,
    bitrate: str = "3M",
) -> None:
    target.parent.mkdir(parents=True, exist_ok=True)
    cmd = [
        FFMPEG, "-hide_banner", "-loglevel", "error", "-y",
        "-f", "lavfi", "-i", f"testsrc2=size={width}x{height}:rate={fps}",
    ]
    if audio:
        cmd += ["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"]
    cmd += ["-t", str(seconds), "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p"]
    if bitrate:
        cmd += ["-b:v", bitrate]
    if audio:
        cmd += ["-c:a", "aac", "-b:a", "128k", "-ac", "2"]
    else:
        cmd += ["-an"]
    cmd.append(str(target))
    proc = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=300)
    if proc.returncode != 0:
        raise RuntimeError(f"ffmpeg fixture failed:\n{proc.stderr}")


def ffprobe_streams(path: Path) -> dict:
    proc = subprocess.run(
        [
            FFPROBE, "-v", "error", "-print_format", "json",
            "-show_entries", "format=duration,size:stream=codec_type,codec_name,pix_fmt,width,height",
            str(path),
        ],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=60,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"ffprobe failed on {path}:\n{proc.stderr}")
    return json.loads(proc.stdout)


def check_output_video(result: dict, requested_duration: float) -> None:
    out = result["output"]
    path = Path(result["paths"]["video"])
    size = path.stat().st_size
    assert path.is_file() and size > 0, (path, size)
    assert size == out["size_bytes"], (size, out["size_bytes"])
    assert size <= HARD_CAP, size
    assert size <= out["max_bytes"], (size, out["max_bytes"])
    assert out["under_limit"] is True, out
    assert out["faststart"] is True, out
    assert out["video_codec"] == "h264", out
    assert out["pix_fmt"] == "yuv420p", out
    assert out["headroom_bytes"] == out["max_bytes"] - size, out
    assert abs(out["duration_seconds"] - requested_duration) <= 0.2, out
    streams = ffprobe_streams(path)
    kinds = {stream["codec_type"]: stream for stream in streams["streams"]}
    assert kinds.get("video", {}).get("codec_name") == "h264", streams
    assert kinds["video"].get("pix_fmt") == "yuv420p", streams
    assert abs(float(streams["format"]["duration"]) - requested_duration) <= 0.25, streams
    return kinds


def main() -> int:
    work = Path(tempfile.mkdtemp(prefix="discord-video-ci-"))
    try:
        cli = Path(CLI)
        print(f"cli: {cli}")
        print(f"ffmpeg: {FFMPEG}")

        version = run_cli("--version").stdout.strip()
        assert version == "discord-video 1.0.0", version
        print(f"version OK: {version}")

        source = work / "ci-input.mp4"
        make_clip(source, seconds=12, width=1280, height=720, fps=30, audio=True)
        original_sha = sha256(source)
        print(f"fixture: {source.name} ({source.stat().st_size} bytes)")

        # ---- probe ----
        probe = json.loads(run_cli("probe", str(source), "--json").stdout)
        assert abs(probe["duration_seconds"] - 12.0) <= 0.1, probe
        assert probe["width"] == 1280 and probe["height"] == 720, probe
        assert probe["has_audio"] is True and probe["audio_codec"] == "aac", probe
        assert probe["max_bytes"] == HARD_CAP, probe
        print(f"probe OK: {probe['width']}x{probe['height']} {probe['duration_seconds']}s")

        # ---- trimmed shrink, default output beside the input ----
        result = json.loads(
            run_cli("shrink", str(source), "--start", "2", "--end", "8", "--json").stdout
        )
        assert result["status"] == "success", result
        assert Path(result["input"]["path"]).name == source.name, result
        assert Path(result["input"]["path"]).is_file(), result
        assert result["trim"]["start_seconds"] == 2.0, result
        assert result["trim"]["end_seconds"] == 8.0, result
        assert result["trim"]["duration_seconds"] == 6.0, result
        assert result["trim"]["trimmed_seconds"] == 6.0, result
        assert result["trim"]["is_full_clip"] is False, result
        expected_output = source.with_name("ci-input.discord.mp4")
        assert Path(result["paths"]["video"]).name == expected_output.name, result["paths"]
        assert Path(result["paths"]["video"]).parent.resolve() == source.parent.resolve(), result["paths"]
        kinds = check_output_video(result, 6.0)
        assert kinds.get("audio", {}).get("codec_name") == "aac", kinds
        print(
            "trim + cap OK: "
            f"{result['output']['size_bytes']} bytes, "
            f"{result['output']['duration_seconds']}s, "
            f"attempts={result['output']['attempts']}"
        )

        # ---- second default run picks a unique name ----
        second = json.loads(run_cli("shrink", str(source), "--start", "4", "--end", "9", "--json").stdout)
        assert Path(second["paths"]["video"]).name == "ci-input.discord-2.mp4", second["paths"]
        check_output_video(second, 5.0)
        assert expected_output.is_file(), "first output should still exist"
        print(f"unique name OK: {Path(second['paths']['video']).name}")

        # ---- explicit --out directory + lowered cap (must actually measure under it) ----
        out_dir = work / "out-dir"
        out_dir.mkdir()
        capped = json.loads(
            run_cli(
                "shrink", str(source), "--out", str(out_dir), "--max-bytes", "1200000", "--json"
            ).stdout
        )
        assert capped["status"] == "success", capped
        assert Path(capped["paths"]["video"]).parent.resolve() == out_dir.resolve(), capped["paths"]
        assert capped["output"]["max_bytes"] == 1_200_000, capped
        assert capped["output"]["size_bytes"] <= 1_200_000, capped
        check_output_video(capped, 12.0)
        print(
            "lowered cap OK: "
            f"{capped['output']['size_bytes']} <= 1,200,000 bytes (attempts={capped['output']['attempts']})"
        )

        # ---- silent portrait clip ----
        silent = work / "silent-portrait.mp4"
        make_clip(silent, seconds=4, width=360, height=640, fps=24, audio=False, bitrate="1200k")
        silent_sha = sha256(silent)
        silent_result = json.loads(
            run_cli("shrink", str(silent), "--out", str(work / "silent-out.mp4"), "--json").stdout
        )
        assert silent_result["status"] == "success", silent_result
        assert silent_result["output"]["audio_codec"] is None, silent_result
        assert silent_result["plan"]["audio_bps"] is None, silent_result
        assert silent_result["output"]["width"] == 360 and silent_result["output"]["height"] == 640, silent_result
        check_output_video(silent_result, 4.0)
        print("silent portrait OK: no audio stream, 360x640 kept")

        # ---- refusals ----
        over = run_cli_expect_error("shrink", str(source), "--max-bytes", str(HARD_CAP + 1), "--json")
        assert "cannot raise" in over or "not raise" in over, over
        too_small = run_cli_expect_error("shrink", str(source), "--max-bytes", "1000", "--json")
        assert "too long" in too_small, too_small
        same = run_cli_expect_error("shrink", str(source), "--out", str(source), "--json")
        assert "overwrite the original" in same, same
        bad_trim = run_cli_expect_error("shrink", str(source), "--start", "9", "--end", "3", "--json")
        assert "error:" in bad_trim, bad_trim
        print("refusals OK: raised cap, impossible cap, input overwrite, inverted trim")

        # ---- input is read-only ----
        assert sha256(source) == original_sha, "the source input was modified"
        assert sha256(silent) == silent_sha, "the silent input was modified"
        print("input unchanged: OK")
        print("\nE2E PASSED")
        return 0
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
