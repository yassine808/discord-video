# discord-video

[![Download](https://img.shields.io/github/v/release/yassine808/discord-video?label=download&color=76B900)](https://github.com/yassine808/discord-video/releases/latest)
[![CI](https://github.com/yassine808/discord-video/actions/workflows/ci.yml/badge.svg)](https://github.com/yassine808/discord-video/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-76B900.svg)](LICENSE)

Fit any video under Discord's **20 MB** upload limit. Preview it in the app,
drag the trim handles to keep the good part, and save a Discord-ready MP4.
The original is never modified.

Windows desktop app + CLI, written in Rust with WebView2 and bundled
ffmpeg. 100% local: no uploads, no account, no Node/Python/Electron at runtime.

![Home screen with in-app preview and trim timeline](docs/screenshots/home.png)

![Result screen with measured size and saved file](docs/screenshots/result.png)

## Download

Grab the latest **[Discord-Video-1.0.0.exe](https://github.com/yassine808/discord-video/releases/latest)**
and run it. ffmpeg and ffprobe are embedded in the exe and extracted on first
use, so there is nothing else to install.

1. Drop a video (or paste its path, or click **browse**).
2. Preview it in the app and drag the green handles (or type start/end times)
   to choose what to keep.
3. Click **Shrink & save**. The finished file lands beside the original as
   `<name>.discord.mp4` (unique `-2`, `-3` names if taken).

## What it guarantees

| Promise | How it is enforced |
| --- | --- |
| Output is **≤ 20,000,000 bytes** | The finished MP4 is measured on disk. If it lands over the cap, the bitrate is lowered and the clip is re-encoded (up to 3 retries). If it still cannot fit, no file is saved and the app says why. |
| Trim is **frame-accurate** | Start and end are passed to a re-encode (`-ss` + `-t`), never a keyframe stream copy. The output duration is probed and compared with the requested range. |
| The original is **read-only** | Inputs are only read. Output is a new `<name>.discord.mp4`, staged as a temp file and renamed only after every check passes. |
| Your PC stays usable | Every ffmpeg run uses **BelowNormal** priority, at most **2 threads**, and no GPU/hardware encoding. |
| The result is **honest** | Size, duration, resolution, bitrates and attempt count all come from the real encoded file. A clip too long to fit at a usable bitrate is refused plainly instead of silently producing garbage. |
| It is a **clean MP4** | H.264 (`yuv420p`) + AAC in MP4 with `+faststart`, so Discord starts playing immediately. Two-pass encode. |
| It is **100% local** | No network calls, no telemetry, no upload. |

### Encoding policy

- Total bitrate targets 98.5% of the 20 MB cap (or 95% of the source's overall
  bitrate so a small clip is never bloated up to the cap).
- Audio: AAC 48 kHz, mono or stereo, stepping from 128 kbps down to 32 kbps
  only when needed to protect the picture.
- Video: H.264 High, capped at 12 Mbps; resolution steps down with the bitrate
  (1080p → 720p → 480p → 360p), portrait sources handled the same way, both
  sides even.
- If the video budget would fall below 32 kbps, the clip is refused as "too
  long to fit under 20 MB at a usable bitrate — trim it shorter".
- Faststart is verified by checking the MP4 box order (`moov` before `mdat`).

## CLI

The same engine ships as a CLI for scripts and batch jobs:

```powershell
# version
discord-video --version          # discord-video 1.0.0

# inspect a file
discord-video probe "clip.mov"
discord-video probe "clip.mov" --json

# shrink the whole clip (saves clip.discord.mp4 beside it)
discord-video shrink "clip.mov"

# keep 2s–8s and print the full JSON report
discord-video shrink "clip.mov" --start 2 --end 8 --json

# choose an output file or folder, lower the cap (never above 20,000,000)
discord-video shrink "clip.mov" --out "D:\Uploads\clip.mp4" --max-bytes 8000000
```

Times accept seconds (`12.5`) or `m:ss.s` (`0:12.5`, `1:02:03.5`). Exit code is
`0` on success and `2` on an error (message on stderr).

JSON result keys are stable: `status`, `input`, `trim`, `plan`, `output` and
`paths.video`. `output` includes the measured `size_bytes`, `max_bytes`,
`headroom_bytes`, `under_limit`, `duration_seconds`, `width`, `height`,
`video_codec`, `pix_fmt`, `audio_codec`, `faststart`, `attempts` and
`reduction_percent`.

## How it works

```mermaid
flowchart LR
  UI["Embedded UI<br/>HTML/CSS/JS"] <-->|"IPC bridge"| Host["Rust WebView2 host"]
  Host --> Preview["Loopback Range server"]
  UI -->|"video preview"| Preview
  Host --> Engine["Rust engine"]
  CLI["Rust CLI"] --> Engine
  Engine --> Probe["ffprobe"]
  Engine --> FF["ffmpeg · 2-pass libx264/AAC<br/>BelowNormal · 2 threads"]
  FF --> Out["name.discord.mp4 ≤ 20 MB"]
```

- **Rust engine** (`src/plan.rs`, `probe.rs`, `output.rs`, `process.rs`,
  `tools.rs`): pure bitrate/resolution/trim planner, ffprobe metadata,
  two-pass encode, verification and retry.
- **Desktop host** (`src/bin/desktop/`): native WebView2 window (no Electron),
  IPC, embedded UI assets, drag-and-drop, a loopback HTTP server with Range
  support for in-app video preview, and lazy extraction of the bundled
  ffmpeg/ffprobe to `%LOCALAPPDATA%\Discord-Video\ffmpeg\<version>` on first
  use — so the window opens fast and no tools are extracted at launch.
- **UI** (`ui/`): plain HTML/CSS/JS embedded in the exe. Selecting a clip
  inspects it with ffprobe and shows an in-app preview; the timeline has
  draggable start/end handles, a playhead, and typed times. During a run the
  app shows live progress and a Cancel button; the result page shows the
  measured size against the 20 MB cap, the kept/trimmed timeline, proof
  details, a preview of the saved MP4 and Open / Copy / Folder actions.
- **CLI** (`src/bin/cli.rs`): `shrink`, `probe`, `--version`.

## Honest limits

- The 20 MB cap is **decimal** bytes (20,000,000), the same number Discord's
  upload limit uses.
- A clip that is very long cannot fit at a watchable bitrate. Trim it shorter;
  the app refuses rather than saving a blocky mess.
- Audio is always re-encoded to AAC; unusual codecs (e.g. 5.1 or 24-bit PCM)
  are converted to mono/stereo AAC.
- The desktop app is Windows-only (WebView2). The Rust engine and CLI compile
  on other platforms, but release builds and scripts target Windows.
- The first in-app preview/inspect extracts the bundled ffmpeg/ffprobe once.

## Build from source

Requirements: Rust (stable), Windows WebView2 runtime (preinstalled on
Windows 10/11), and optionally `python`/`node` for the dev checks.

```powershell
# put portable ffmpeg/ffprobe under recovery\tools\ff\<build>\bin\ (ignored)
# or set FFMPEG_BINARY / FFPROBE_BINARY
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo build --release --bin discord-video --bin discord-video-desktop
python scripts\ci_e2e.py                    # real CLI end-to-end on a synthetic clip
node scripts\smoke-ui.js --path "recovery\demo.mp4" --shot docs\screenshots
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1
# -> release\Discord-Video-1.0.0.exe (ffmpeg/ffprobe embedded)
```

Dev-only helpers: `scripts/ci_e2e.py`, `scripts/smoke-ui.js`,
`scripts/make_fixture.py`, `scripts/make_icon.py`. They are not used at
runtime. Release builds embed ffmpeg from `recovery\tools\ff` via the
`bundle-ffmpeg` feature; override with `DISCORD_VIDEO_EMBED_FFMPEG` /
`DISCORD_VIDEO_EMBED_FFPROBE`.

## License

MIT — see [LICENSE](LICENSE). Bundled ffmpeg/ffprobe builds keep their own
license (see the build's `LICENSE` file).
