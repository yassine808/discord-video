//! Errors with messages suitable for the CLI and the UI.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    General,
    UnsupportedMedia,
    InvalidTrim,
    Processing,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiscordVideoError {
    pub kind: ErrorKind,
    pub message: String,
}

impl DiscordVideoError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::General,
            message: message.into(),
        }
    }

    pub fn unsupported_media(message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::UnsupportedMedia,
            message: message.into(),
        }
    }

    pub fn invalid_trim(message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::InvalidTrim,
            message: message.into(),
        }
    }

    pub fn processing(message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::Processing,
            message: message.into(),
        }
    }

    pub fn cancelled() -> Self {
        Self {
            kind: ErrorKind::Cancelled,
            message: "Cancelled.".to_string(),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.kind == ErrorKind::Cancelled
    }
}

impl fmt::Display for DiscordVideoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DiscordVideoError {}

pub type Result<T> = std::result::Result<T, DiscordVideoError>;
