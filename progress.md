# Progress — discord-video

## Plan

- [x] Project scaffold (AGENTS.md, plan.md, Cargo.toml, ignore rules, icon, portable ffmpeg)
- [x] Rust engine (planner, probe, output naming, two-pass process, CLI)
- [x] Rust tests + Python CLI E2E
- [x] WebView2 desktop host + loopback preview + bundled ffmpeg
- [x] Embedded UI (same design, preview, trim timeline, progress, result)
- [x] Verification: fmt, clippy, tests, E2E, UI smoke, bundled release exe
- [x] Docs, screenshots, commit, push, tag v1.0.0, GitHub release

## Log

### 2026-12-29 — session 1: scaffold

- Goal: build and publish discord-video 1.0.0.
- Done: workspace moved to `D:\Projects\discord-video`; repo + remote exist.
- Next: scaffold files, engine, UI, tests, release.

### 2026-12-29 — session 1: engine, desktop app, UI, tests

- Goal: build and verify discord-video 1.0.0 before publishing.
- Done: Rust engine (`plan`, `probe`, `output`, `process`, `tools`, `cli`), CLI
  (`shrink`, `probe`, `--version`), WebView2 desktop host with IPC, loopback
  Range preview server, lazy bundled ffmpeg extraction, embedded UI (preview,
  dual-handle trim timeline, typed times, progress/cancel, result page with
  measured size and saved-file card), Rust tests, `scripts/ci_e2e.py`,
  `scripts/smoke-ui.js`, `scripts/make_fixture.py`, `scripts/build-release.ps1`,
  README, CHANGELOG, CI workflow, screenshots from the real window.
- Verified: `cargo fmt --all -- --check`; `cargo clippy --all-targets -- -D
  warnings`; `cargo test --all-targets` (37 unit + 2 preview + 3 integration
  tests); `python scripts\ci_e2e.py` (trim + cap + lowered cap retry on attempt
  2 + silent portrait + refusals + input SHA unchanged); `node
  scripts\smoke-ui.js --path recovery\demo.mp4 --shot docs\screenshots` (launch
  938 ms warm, home preview 1280x720, handle drag 3s–9s, typed 2s–8s, output
  2,291,206 bytes ≤ 20,000,000, result preview); release
  `release\Discord-Video-1.0.0.exe` cold test with empty PATH and fresh
  `LOCALAPPDATA` (bundled ffmpeg extracted, smoke passed).
- Next: commit, push `main`, tag `v1.0.0`, publish GitHub release with exe and
  screenshots.

### 2026-12-29 — session 1: v1.0.0 published

- Goal: publish the release and repo metadata.
- Done: explicit-file commit `fad00c0`; pushed `main`; annotated tag `v1.0.0`;
  GitHub release https://github.com/yassine808/discord-video/releases/tag/v1.0.0
  with `Discord-Video-1.0.0.exe` (212,419,072 bytes), `home.png`, `result.png`;
  repo description kept, homepage set to the release, topics added (discord,
  ffmpeg, rust, webview2, windows, video-trimmer, video-compression, cli).
- Verified: `gh release view v1.0.0` lists all three assets, draft=false,
  prerelease=false; `gh repo view` shows homepage + 8 topics; release exe
  bundle cold-tested earlier in this session.
- Next: none.

### 2026-12-29 — session 1: CI green

- Goal: make the GitHub Actions workflow pass without ffmpeg on the unit job.
- Done: `shrink()` now validates `--max-bytes` and the input path before
  requiring ffmpeg/ffprobe, so usage errors are reported plainly on a machine
  with no tools installed. Commit `76dec8a`.
- Verified: `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D
  warnings`, `cargo test --all-targets`; GitHub Actions run `52568071258`
  passed all four jobs (Quality and docs, Engine tests, Desktop app, CLI
  shrink).
- Next: none.
