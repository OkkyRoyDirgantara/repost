//! Code snippets (FR-GEN-01): what the Code panel shows.
//!
//! The snippets come from `postman-code-generators` in a `script-host` process of its own, with
//! the same lock as the process of the scripts and never shared with one. [`variants`] is the
//! list for the panel, [`SnippetRequest`] what a snippet is made from, and [`Snippets`] the
//! service that makes it.

mod catalog;
mod curl;
mod request;
mod service;
mod url;

use std::fmt;

pub use catalog::{
    OptionInfo, OptionKind, OptionValue, SnippetOptions, Variant, variant, variants,
};
pub use request::{Login, LoginKind, SnippetBody, SnippetPart, SnippetPartValue, SnippetRequest};
pub use service::{Answer, Snippets};

/// Stands in a snippet where a secret is hidden: the same text as `api_engine::mask::MASK`.
pub const HIDDEN: &str = "••••";

/// A snippet that is ready to be shown and copied.
#[derive(Clone, PartialEq, Eq)]
pub struct Snippet {
    pub text: String,
    /// Some values are hidden, so the snippet does not work before somebody fills them in.
    pub has_hidden_values: bool,
    /// The request logs in with NTLM or Digest, and this language has no place for it.
    pub login_left_out: bool,
}

/// The text can hold secrets.
impl fmt::Debug for Snippet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Snippet")
            .field("bytes", &self.text.len())
            .field("has_hidden_values", &self.has_hidden_values)
            .field("login_left_out", &self.login_left_out)
            .finish()
    }
}

/// Why there is no snippet. The text is for the panel and never holds a value of the request.
#[derive(Debug)]
pub enum SnippetError {
    /// A newer question took the place of this one. Not to be shown.
    Replaced,
    /// The request can't be written in this language, or can't be sent at all.
    Unsupported(&'static str),
    /// The request is larger than [`SnippetRequest::MAX_BYTES`].
    TooLarge,
    /// No answer within the limit of 5 seconds.
    TooSlow,
    /// The generator refused the request, or its process ended.
    Failed,
    /// The process could not be started or locked.
    Start(crate::process::StartError),
}

impl fmt::Display for SnippetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Replaced => f.write_str("A newer snippet was asked for"),
            Self::Unsupported(why) => write!(f, "No snippet for this request: {why}"),
            Self::TooLarge => f.write_str("The request is too large for a snippet"),
            Self::TooSlow => f.write_str("The snippet took too long"),
            Self::Failed => f.write_str("The snippet could not be made"),
            Self::Start(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for SnippetError {}
