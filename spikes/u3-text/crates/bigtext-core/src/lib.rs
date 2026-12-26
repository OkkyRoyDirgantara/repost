//! Document model for viewing very large text without loading or shaping it.
//!
//! Nothing here depends on a GUI library. The heavy functions (`LineIndex`,
//! `json_format`, `search`) are plain blocking calls that take a [`Cancel`]
//! flag, so the application can run them on any worker thread.

pub mod cells;
pub mod document;
pub mod folds;
pub mod index;
pub mod json_format;
pub mod json_lex;
pub mod rows;
pub mod search;
pub mod sink;
pub mod source;

pub use document::{Document, Syntax};
pub use folds::Folds;
pub use index::LineIndex;
pub use rows::{Row, RowLayout};

pub use source::Source;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Shared flag that asks a running job to stop.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Why a background job did not produce a result.
#[derive(Debug)]
pub enum JobError {
    Cancelled,
    Io(std::io::Error),
    /// The input is not valid for the requested format.
    Syntax {
        offset: u64,
        message: &'static str,
    },
    /// The output would be unreasonably large.
    TooLarge,
}

impl From<std::io::Error> for JobError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl std::fmt::Display for JobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => write!(f, "cancelled"),
            Self::Io(error) => write!(f, "{error}"),
            Self::Syntax { offset, message } => {
                write!(f, "{message} at byte {offset}")
            }
            Self::TooLarge => write!(f, "the formatted text would be too large"),
        }
    }
}

impl std::error::Error for JobError {}
