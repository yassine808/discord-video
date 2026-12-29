#!/usr/bin/env python3
"""Create a synthetic H.264/AAC clip for manual tests and screenshots.

Usage: python scripts/make_fixture.py recovery/demo.mp4 [seconds]
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
EXE = ".exe" if sys.platform == "win32" else ""


def find_ffmpeg() -> str:
    override = os.environ.get("FFMPEG_BINARY")
    if override:
        return override
    found = shutil.which("ffmpeg")
    if found:
        return found
    recovery = ROOT / "recovery" / "tools" / "ff"
    if recovery.is_dir():
        for build in sorted(recovery.iterdir(), reverse=True):
            candidate = build / "bin" / f"ffmpeg{EXE}"
            if candidate.is_file():
                return str(candidate)
    raise RuntimeError("Could not find ffmpeg. Install it or set FFMPEG_BINARY.")


def main() -> int:
    if len(sys.argv) < 2:
        print("usage: make_fixture.py <output.mp4> [seconds]", file=sys.stderr)
        return 2
    target = Path(sys.argv[1]).expanduser().resolve()
    seconds = float(sys.argv[2]) if len(sys.argv) > 2 else 12.0
    target.parent.mkdir(parents=True, exist_ok=True)
    cmd = [
        find_ffmpeg(), "-hide_banner", "-loglevel", "error", "-y",
        "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30",
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000",
        "-t", f"{seconds:g}",
        "-c:v", "libx264", "-preset", "veryfast", "-b:v", "3M", "-pix_fmt", "yuv420p",
        "-c:a", "aac", "-b:a", "128k", "-ac", "2",
        "-movflags", "+faststart",
        str(target),
    ]
    proc = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    if proc.returncode != 0:
        print(proc.stderr, file=sys.stderr)
        return proc.returncode
    print(f"created {target} ({target.stat().st_size} bytes, {seconds:g}s)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
