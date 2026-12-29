//! discord-video engine.
//!
//! Everything the app does runs in Rust: the engine probes the source with
//! ffprobe, plans a two-pass H.264/AAC encode, enforces the 20,000,000 byte
//! Discord cap by measuring the real output, and re-encodes trims frame
//! accurately. No Node, Electron or Python is used at runtime.

pub mod cancel;
pub mod cli;
pub mod errors;
pub mod output;
pub mod plan;
pub mod probe;
pub mod process;
pub mod tools;
pub mod types;
