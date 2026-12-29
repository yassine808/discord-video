# Changelog

## 1.0.0 - 2026-12-29

First public release.

### Added

- **Windows desktop app** (Rust + WebView2, no Electron/Node/Python at
  runtime) with the NVIDIA-Fix visual language: black, `#76B900` green,
  tick-strip motif, cut-corner mark.
- **In-app video preview** for the selected source and the finished MP4,
  served over a local loopback HTTP server with Range support (no whole-file
  blobs, nothing leaves the machine).
- **Trim editor**: dual-handle timeline, playhead, typed start/end times
  (`ss` or `m:ss.s`), live kept-duration readout, keyboard nudging.
- **Hard 20,000,000 byte cap**: measured on the real encoded file; oversize
  outputs are discarded and retried at a lower bitrate (up to 3 retries), and
  a clip that cannot fit is refused plainly with no file left behind.
- **Frame-accurate re-encode trims** (H.264 `yuv420p` + AAC, MP4
  `+faststart`, two-pass), verified by probing the output duration against
  the requested range.
- **Quiet heavy runs**: every ffmpeg/ffprobe child runs at BelowNormal
  priority, at most 2 threads, no GPU/hardware encoding.
- **Original never modified**: output defaults to `<name>.discord.mp4` beside
  the input with unique `-2`, `-3` names; explicit `--out` can name a file or
  folder but never the input.
- **Fast launch**: embedded UI assets, lazy extraction of bundled
  ffmpeg/ffprobe on first use to
  `%LOCALAPPDATA%\Discord-Video\ffmpeg\<version>`.
- **Result page** with measured size vs the cap, reduction, kept/trimmed
  timeline, verification details, result preview, and Open / Copy / Folder
  actions.
- **CLI**: `discord-video shrink`, `discord-video probe`, `--version`,
  `--json` reports with stable keys (`status`, `input`, `trim`, `plan`,
  `output`, `paths.video`).
- **Progress + Cancel** in the desktop app; cancelling kills ffmpeg and leaves
  no temp or output file.
- **Dev/CI tooling**: `scripts/ci_e2e.py` (real CLI end-to-end),
  `scripts/smoke-ui.js` (real WebView2 window via CDP, handle drag, output
  size check and screenshots), `scripts/build-release.ps1`.
