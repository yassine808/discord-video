# AGENTS.md — discord-video

Operating notes for any agent working in this repository. Read this first,
then update the **Mission log** before you stop working. `plan.md` holds the
roadmap; `progress.md` holds the working log.

## What this is

**discord-video** shrinks any video under Discord's **20 MB** upload limit and
lets the user trim it first. Same stack and visual language as NVIDIA-Fix:
Rust engine + Rust WebView2 host, embedded HTML/CSS/JS UI, bundled ffmpeg,
loopback preview server. Windows desktop app + CLI.

## Ground rules

- **Hard output cap: 20,000,000 bytes.** No output may ever exceed it. Measure
  the real encoded file; if it is over, lower the bitrate and retry. Never
  report success without a measured size at or below the cap.
- **Trim is frame-accurate.** The output is re-encoded (never stream-copied),
  so start/end land on the requested frames. Verify the output duration
  against the requested range.
- **The input is read-only.** Never modify the original. Default output goes
  beside it as `<stem>.discord.mp4` (unique name if taken).
- **Throttle heavy runs.** Yassine games on this machine: every heavy ffmpeg
  run uses `BelowNormal` priority, at most 2 threads, no GPU / hwaccel. Video
  is H.264 (`libx264`), audio is AAC, MP4 with `+faststart`.
- **Truth over optimism.** Report measured bytes, duration, resolution and
  attempts. A clip that cannot fit at a usable bitrate is refused plainly.
- **Never commit media.** `recovery/`, `release/`, `*.mp4`, `*.mov`, `*.mkv`,
  `*.webm`, `*.m4v`, `*.avi` and `*.part.mp4` are ignored. Never commit
  ffmpeg/ffprobe binaries.
- **App runtime is 100% Rust + WebView2.** Python (fixtures, E2E, smoke) and
  Node (CDP smoke) are dev-only. No Node, Electron or Python at runtime.

## Layout

| Path | Contents |
| --- | --- |
| `src/` | Rust engine (`lib.rs` + modules) and CLI (`bin/cli.rs`). |
| `src/bin/desktop/` | Rust WebView2 host + loopback preview server. |
| `ui/` | HTML/CSS/JS embedded in the exe (`bridge.js` is the IPC shim). |
| `build/` | App icon (window, taskbar, favicon). |
| `tests/` | Rust integration tests. |
| `scripts/` | Dev/release scripts (`build-release.ps1`, `ci_e2e.py`, `smoke-ui.js`, `make_fixture.py`, `make_icon.py`). |
| `recovery/` | Local workspace, ignored: fixtures, outputs, portable ffmpeg. |
| `docs/screenshots/` | README screenshots from the real window. |

## Build, test, release

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo build --release --bin discord-video --bin discord-video-desktop
python scripts\ci_e2e.py                    # real CLI end-to-end on a synthetic clip
node scripts\smoke-ui.js --path "recovery\demo.mp4" --shot docs\screenshots
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1
# -> release\Discord-Video-<version>.exe
```

Portable ffmpeg lives in ignored `recovery/tools/ff/<build>/bin/`; the
`bundle-ffmpeg` feature embeds it from there (override with
`DISCORD_VIDEO_EMBED_FFMPEG` / `DISCORD_VIDEO_EMBED_FFPROBE`).

## Conventions

- CLI version output: `discord-video <version>`. Subcommands: `shrink`, `probe`.
- JSON result keys are stable: `status`, `input`, `trim`, `plan`, `output`,
  `paths.video`.
- Keep the existing UI language: black, `#76B900` green, Barlow/Bahnschrift
  fallback, tick-strip motif, cut-corner mark. No remote assets at startup.
- Windows-only tooling assumptions (WebView2, PowerShell release script) match
  NVIDIA-Fix.

## Mission log

### 2026-12-29 — session 1: initial build

- Goal: ship `discord-video` v1.0.0 — shrink any video under 20 MB and trim it
  in the same Rust + WebView2 design as NVIDIA-Fix.
- Status: shipped — Rust engine + CLI, WebView2 desktop app with in-app
  preview and trim timeline, bundled ffmpeg, E2E/smoke tests green, GitHub
  release `v1.0.0` published with `Discord-Video-1.0.0.exe` and screenshots
  (see `progress.md` and `plan.md`).
