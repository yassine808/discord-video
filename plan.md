# Plan — discord-video

**Goal:** a public Windows app + CLI that takes any video, lets the user trim
it, and writes a Discord-ready MP4 under **20 MB** — same design and stack as
NVIDIA-Fix (Rust engine + WebView2 host + embedded HTML/CSS/JS + bundled
ffmpeg).

## Non-negotiables

| Rule | How it is enforced |
| --- | --- |
| Output is **≤ 20,000,000 bytes** | Two-pass bitrate plan aims at 98.5% of the cap; the finished file is measured; over-cap outputs are discarded and retried at a lower bitrate (up to 3 retries), then the command fails if it still does not fit. |
| Trim is **frame-accurate** | Start/end are passed to an ffmpeg re-encode (`-ss` + `-t`), never a keyframe stream copy. The output duration is probed and compared with the requested duration. |
| Original is **never modified** | Input is only read by ffprobe/ffmpeg. Output is a new `.discord.mp4` beside it (unique suffix if taken), staged as a temp file and renamed on success. |
| Machine stays usable | Every ffmpeg/ffprobe run uses `BelowNormal` priority, `-threads 2`, no GPU/hwaccel, `libx264` + AAC, MP4 `+faststart`. |
| Honest result | Byte size, duration, resolution, bitrates and retry count come from the actual file. Impossible clips are refused with a reason. |
| 100% Rust runtime | Engine, CLI and desktop host are Rust; UI is embedded HTML/CSS/JS. Python/Node are dev-only. |
| Nothing heavy in git | `recovery/`, `release/`, media files and ffmpeg binaries are ignored. |

## Architecture

```mermaid
flowchart LR
  UI[Embedded UI<br/>HTML/CSS/JS] <-->|IPC bridge| Host[Rust WebView2 host]
  Host --> Preview[Loopback Range server]
  UI -->|video preview| Preview
  Host --> Engine[Rust engine]
  CLI[Rust CLI] --> Engine
  Engine --> Probe[ffprobe]
  Engine --> FF[ffmpeg - 2-pass libx264/AAC<br/>BelowNormal, 2 threads]
  FF --> Out[stem.discord.mp4 ≤ 20 MB]
```

- `src/plan.rs`: pure bitrate/resolution/trim planning, retry math (unit tested).
- `src/probe.rs`: ffprobe metadata (duration, display dimensions after
  rotation, fps, codecs, audio channels).
- `src/process.rs`: `shrink()` — validate → plan → pass 1 → pass 2 → measure →
  retry if over → verify streams/duration/faststart → rename.
- `src/output.rs`: unique `<stem>.discord.mp4` naming and explicit `--out`.
- `src/cli.rs`: `shrink`, `probe`, `--version`.
- `src/bin/desktop/`: WebView2 window, IPC (`info`, `probe`, `preview`,
  `shrink`, `cancel`, `pickVideo`, `openPath`, `showInFolder`, `copyText`),
  bundled-ffmpeg lazy extraction, loopback Range server.
- `ui/`: NVIDIA-Fix visual language — home drop zone, preview + dual-handle
  timeline editor, start/end inputs, progress view, result page with saved
  file card and preview.

## Encoding policy

1. Total budget = min(98.5% of `max_bytes`, 95% of source overall bitrate) so
   output fits and never bloats a small input.
2. Audio: AAC 48 kHz, mono/stereo; 128k stereo (96k mono) when budget allows,
   stepping down to 32k only to protect a minimum video bitrate.
3. Video: H.264 High, `yuv420p`, faststart, 2-pass ABR capped at 12 Mbps.
4. Resolution follows the video bitrate: ≥3.0 Mbps → 1080p, ≥1.5 Mbps → 720p,
   ≥0.7 Mbps → 480p, below → 360p. Portrait swaps bounds; dimensions are even.
5. If the video budget would fall below 32 kbps, refuse with: too long to fit
   under 20 MB at a usable bitrate (trim it shorter).
6. After encoding, measure bytes. Over cap → scale total bitrate by
   `0.97 × cap / actual` and retry (≤3 retries). Still over → error, no file.

## Milestones

- [x] 1. Scaffold: `AGENTS.md`, `plan.md`, `progress.md`, `Cargo.toml`,
      `.gitignore`, license, icon, portable ffmpeg in ignored `recovery/`.
- [x] 2. Engine: `plan`, `probe`, `output`, `process`, `tools` (streaming
      progress, cancellation, BelowNormal, 2 threads), `cli`.
- [x] 3. Tests: Rust unit/integration tests for planning/trim/retry/errors;
      real ffmpeg covered by Python CLI E2E (`scripts/ci_e2e.py`).
- [x] 4. Desktop host: WebView2 window, IPC, preview server, bundled ffmpeg,
      open/copy/folder actions.
- [x] 5. UI: same design as NVIDIA-Fix with preview, dual-handle timeline,
      time inputs, progress/cancel, result page with file preview and card.
- [x] 6. Build + verify: fmt, clippy, cargo test, ci_e2e, UI smoke on real
      window (including handle drag + output size check), bundled exe cold test.
- [x] 7. Public release: README, CHANGELOG, LICENSE, CI workflow, screenshots,
      commit, push `main`, tag `v1.0.0`, GitHub release with exe + screenshots,
      repo description/topics/homepage.

## Verification checklist

- Output file measured ≤ 20,000,000 bytes (E2E, smoke, release run).
- Trimmed output duration matches the requested range within one frame band;
  first/last frames come from the requested timestamps (re-encode path).
- Input SHA-256 unchanged after every run.
- A 10-bit / odd-sized / no-audio / portrait source is handled by the same
  pipeline (probe + even dimensions + optional audio).
- Cancel stops ffmpeg and leaves no temp/output file behind.
- UI smoke drives the real window: select file → preview paints → drag both
  timeline handles → click Shrink & save → result page + result preview →
  measured output ≤ cap.
- Release exe cold test: no ffmpeg on PATH, fresh `%LOCALAPPDATA%\Discord-Video`
  extraction, preview and shrink both work.

## Release checklist

- [x] `README.md` with download badge, screenshots, how it works, CLI, honest
      limits, build-from-source.
- [x] `CHANGELOG.md` 1.0.0, `LICENSE` MIT, `.github/workflows/ci.yml`.
- [x] `docs/screenshots/home.png` + `result.png` from the real window.
- [x] `release/Discord-Video-1.0.0.exe` built with bundled ffmpeg.
- [x] Explicit-file commit, push `main`, tag `v1.0.0`, GitHub release assets
      (exe + screenshots), repo description/topics/homepage check.
