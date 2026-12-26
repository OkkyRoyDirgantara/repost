//! Text of any size: where it is kept, how lines are found, and the jobs that
//! index, format and search it.
//!
//! Nothing here depends on iced. The heavy functions take a [`Cancel`] flag
//! and block, so the application runs them on a worker thread.

pub mod body;
pub mod cells;
pub mod document;
pub mod filter;
pub mod folds;
pub mod index;
pub mod rows;
pub mod search;
pub mod sink;
pub mod source;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use api_formats::pretty::FormatError;

pub use api_formats::detect::{BodyFormat, ImageKind, TextEncoding};
pub use api_formats::pretty::{Language, SyntaxError, TokenKind};
pub use body::{Body, Opened, ViewOptions, format_text, open, preview};
pub use document::Document;
pub use filter::{FilterError, Filtered, filter};
pub use folds::Folds;
pub use index::LineIndex;
pub use rows::{Row, RowLayout};
pub use search::{Matcher, Query, Summary, search};
pub use sink::Sink;
pub use source::{MemoryWriter, Source, TempFile};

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

/// Why a job did not produce a result. Never holds text of the body.
#[derive(Debug)]
pub enum JobError {
    Cancelled,
    Io(std::io::Error),
    /// The text is not valid for the requested format.
    Syntax(SyntaxError),
    /// The output would be unreasonably large.
    TooLarge,
}

impl From<std::io::Error> for JobError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<FormatError> for JobError {
    fn from(error: FormatError) -> Self {
        match error {
            FormatError::Syntax(error) => Self::Syntax(error),
            FormatError::TooLarge => Self::TooLarge,
            FormatError::Cancelled => Self::Cancelled,
            FormatError::Io(error) => Self::Io(error),
        }
    }
}

impl std::fmt::Display for JobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => write!(f, "Cancelled"),
            Self::Io(error) => write!(f, "Could not read or write the text: {error}"),
            Self::Syntax(error) => error.fmt(f),
            Self::TooLarge => write!(f, "The formatted text is too large"),
        }
    }
}

impl std::error::Error for JobError {}
