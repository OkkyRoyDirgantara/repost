//! The one error shape that reaches the UI (architecture section 5.1, rule 7).

use std::fmt;

/// A stable name for a kind of failure, such as `store.conflict`.
///
/// Each crate declares its own codes as constants. The UI may branch on a code, never on the
/// text of a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ErrorCode(&'static str);

impl ErrorCode {
    pub const fn new(code: &'static str) -> Self {
        Self(code)
    }

    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// An error as the UI shows it.
///
/// Whoever builds one must keep secret values out of both texts: `message` is shown to the user
/// and `detail` goes to the Console.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppError {
    pub code: ErrorCode,
    /// English, for the user.
    pub message: String,
    /// Technical text for the Console. Empty when there is nothing to add.
    pub detail: String,
}

impl AppError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            detail: String::new(),
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AppError {}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: ErrorCode = ErrorCode::new("test.sample");

    #[test]
    fn the_user_sees_the_message_only() {
        let error = AppError::new(SAMPLE, "The item was changed in another tab")
            .with_detail("rev 4, expected 3");
        assert_eq!(error.to_string(), "The item was changed in another tab");
        assert_eq!(error.code.as_str(), "test.sample");
        assert_eq!(error.detail, "rev 4, expected 3");
        assert_eq!(AppError::new(SAMPLE, "x").detail, "");
    }
}
