//! What scripts tell the application while they run.

use crate::backend::Hide;
use crate::scopes::VariableChange;
use crate::source::Script;
use api_core::error::{AppError, ErrorCode};
use api_script_proto::flatted::Budget;
use api_script_proto::teleport::{self, Shown};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

pub use api_script_proto::teleport::LogValue;

/// One log entry is shown up to this size (architecture section 13).
pub const LOG_TEXT_LIMIT: usize = 64 << 10;

/// Longer names of tests are cut.
pub const TEST_NAME_LIMIT: usize = 4 << 10;

pub mod codes {
    use super::ErrorCode;

    /// No process could be started and proved to be isolated, so no script runs.
    pub const UNAVAILABLE: ErrorCode = ErrorCode::new("scripts.unavailable");
}

/// Something that happened in a script. They arrive in the order in which they happened.
#[derive(Clone, Debug)]
pub struct ScriptEvent {
    pub script: Script,
    pub kind: ScriptEventKind,
}

#[derive(Clone)]
#[non_exhaustive]
pub enum ScriptEventKind {
    /// The first event of each script.
    Started,
    /// For the Console.
    Log(LogEntry),
    /// For the Console: something about the script that its author did not write, such as a
    /// method without locale support or dropped log entries.
    Notice(String),
    /// For Test Results.
    Test(TestResult),
    /// For Test Results and the Console. A script can have more than one, for example one in
    /// each timer.
    Error(ScriptError),
    /// The script ended and has changed these variables. They are also in the summary.
    Variables(Vec<VariableChange>),
    /// The script changed the request.
    RequestChanged,
    /// `pm.execution.skipRequest()`: the request is not sent, and no other script runs.
    Skipped,
    /// `pm.execution.setNextRequest(..)`.
    NextRequest(NextRequest),
    /// `pm.visualizer.set(..)`.
    Visualizer(Arc<Visualizer>),
    /// Post-response scripts did not run, because of the response.
    TestsNotRun(NotRun),
    /// No script of this send runs: the process could not be started or isolated. The request
    /// goes on without scripts.
    Unavailable(AppError),
    /// The last event of each script that started.
    Finished {
        time: Duration,
        /// At least one error was reported.
        failed: bool,
    },
}

/// Without the text of a notice: it can name a host.
impl fmt::Debug for ScriptEventKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut with =
            |name: &str, value: &dyn fmt::Debug| f.debug_tuple(name).field(value).finish();
        match self {
            Self::Started => f.write_str("Started"),
            Self::Log(entry) => with("Log", entry),
            Self::Notice(text) => write!(f, "Notice({} bytes)", text.len()),
            Self::Test(test) => with("Test", test),
            Self::Error(error) => with("Error", error),
            Self::Variables(changes) => with("Variables", changes),
            Self::RequestChanged => f.write_str("RequestChanged"),
            Self::Skipped => f.write_str("Skipped"),
            Self::NextRequest(next) => with("NextRequest", next),
            Self::Visualizer(visualizer) => with("Visualizer", visualizer),
            Self::TestsNotRun(cause) => with("TestsNotRun", cause),
            Self::Unavailable(error) => with("Unavailable", error),
            Self::Finished { time, failed } => f
                .debug_struct("Finished")
                .field("time", time)
                .field("failed", failed)
                .finish(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Log,
    Info,
    Debug,
    Warn,
    Error,
    /// `console.clear()`. The entry has no text.
    Clear,
}

/// One call of `console.log` and its relatives.
#[derive(Clone)]
pub struct LogEntry {
    pub level: LogLevel,
    /// All arguments in one text of at most [`LOG_TEXT_LIMIT`] bytes, with secrets hidden.
    pub text: Arc<str>,
    pub is_cut: bool,
    /// The arguments as they arrived. `None` when `text` says it all.
    values: Option<(Arc<str>, Hide)>,
}

impl fmt::Debug for LogEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LogEntry")
            .field("level", &self.level)
            .field("bytes", &self.text.len())
            .finish_non_exhaustive()
    }
}

impl LogEntry {
    pub(crate) fn new(level: LogLevel, values: String, hide: &Hide) -> Self {
        // Some room, so that a secret on the edge is still found as a whole.
        let limit = LOG_TEXT_LIMIT + 4096;
        let shown =
            teleport::display(&values, Budget::default(), limit).unwrap_or_else(|e| Shown {
                text: format!("[unreadable log entry: {e}]"),
                is_cut: false,
                has_parts: false,
            });
        let mut text = hide(&shown.text, shown.is_cut);
        let is_cut = shown.is_cut || text.len() > LOG_TEXT_LIMIT;
        text.truncate(text.floor_char_boundary(LOG_TEXT_LIMIT));
        let can_unfold = is_cut || shown.has_parts;
        Self {
            level,
            text: text.into(),
            is_cut,
            values: can_unfold.then(|| (values.into(), hide.clone())),
        }
    }

    /// An entry of the application itself.
    pub(crate) fn plain(level: LogLevel, text: &str) -> Self {
        Self {
            level,
            text: text.into(),
            is_cut: false,
            values: None,
        }
    }

    /// Whether [`LogEntry::values`] has more than one text.
    pub fn can_unfold(&self) -> bool {
        self.values.is_some()
    }

    /// The arguments as a tree, with secrets hidden. It is built with every call, so keep it
    /// only while the entry is unfolded.
    pub fn values(&self) -> Vec<LogValue> {
        let whole = || vec![LogValue::Text(self.text.to_string())];
        let Some((text, hide)) = &self.values else {
            return whole();
        };
        let budget = Budget {
            nodes: 200_000,
            bytes: 16 << 20,
            ..Budget::default()
        };
        match teleport::values(text, budget) {
            Ok(mut values) => {
                for value in &mut values {
                    value.map_texts(&|text| hide(text, false));
                }
                values
            }
            Err(_) => whole(),
        }
    }

    /// Bytes that this entry takes, for limits of the Console.
    pub fn size(&self) -> usize {
        self.text.len() + self.values.as_ref().map_or(0, |(values, _)| values.len())
    }
}

/// One `pm.test`, or one entry of the old `tests[..]`.
#[derive(Clone, PartialEq, Eq)]
pub struct TestResult {
    pub name: String,
    pub outcome: TestOutcome,
}

#[derive(Clone, PartialEq, Eq)]
pub enum TestOutcome {
    Passed,
    Failed {
        /// The kind of error, for example `AssertionError`.
        error: String,
        message: String,
    },
    /// `pm.test.skip`.
    Skipped,
}

/// Names and messages repeat values of the response.
impl fmt::Debug for TestResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.outcome {
            TestOutcome::Passed => "TestResult(passed)",
            TestOutcome::Failed { .. } => "TestResult(failed)",
            TestOutcome::Skipped => "TestResult(skipped)",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// Thrown by the script, or the time limit of the sandbox.
    Script,
    /// The process was stopped: a limit was reached, or the script did not end.
    Stopped,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ScriptError {
    pub kind: ErrorKind,
    /// The kind of error in JavaScript, for example `TypeError`.
    pub name: String,
    pub message: String,
    /// Counted from 1 in the source of the script. `None` when the place is unknown.
    pub line: Option<u32>,
    pub column: Option<u32>,
}

impl ScriptError {
    pub(crate) fn stopped(message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::Stopped,
            name: "Error".into(),
            message: message.into(),
            line: None,
            column: None,
        }
    }
}

/// As consoles write it: `TypeError: x is not a function`.
impl fmt::Display for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.name.as_str(), self.message.as_str()) {
            ("", message) => f.write_str(message),
            (name, "") => f.write_str(name),
            (name, message) => write!(f, "{name}: {message}"),
        }
    }
}

/// Without the message: it can repeat any value of the script.
impl fmt::Debug for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScriptError")
            .field("kind", &self.kind)
            .field("line", &self.line)
            .finish_non_exhaustive()
    }
}

/// Only the Runner acts on it (phase 2).
#[derive(Clone, PartialEq, Eq)]
pub enum NextRequest {
    /// The name or the id of a request, as the script gave it: secrets are not hidden in it.
    Named(String),
    /// `null`: stop after this request.
    Stop,
}

/// Without the name: a script can put any value there.
impl fmt::Debug for NextRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Named(_) => "Named",
            Self::Stop => "Stop",
        })
    }
}

/// The result of `pm.visualizer.set`. The template was already filled in by the process.
#[derive(Clone, PartialEq, Eq)]
pub struct Visualizer {
    /// Untrusted HTML, or why the template failed.
    pub html: Result<String, String>,
    /// The data as JSON text, for `pm.getData` in the page.
    pub data: String,
}

impl fmt::Debug for Visualizer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Visualizer")
            .field("html", &self.html.is_ok())
            .field("data_bytes", &self.data.len())
            .finish_non_exhaustive()
    }
}

/// Why Post-response scripts did not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotRun {
    TooLarge,
    Incomplete,
}

impl fmt::Display for NotRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooLarge => "Tests did not run: the response is too large for scripts",
            Self::Incomplete => "Tests did not run: the response is incomplete",
        })
    }
}

/// Cuts a text at a character.
pub(crate) fn cut(mut text: String, limit: usize) -> String {
    if text.len() > limit {
        text.truncate(text.floor_char_boundary(limit));
        text.push('…');
        text.shrink_to_fit();
    }
    text
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn entry(values: &str) -> LogEntry {
        let hide: Hide = Arc::new(|text, _| text.replace("secret", "••••"));
        LogEntry::new(LogLevel::Log, values.into(), &hide)
    }

    #[test]
    fn plain_texts_are_kept_once() {
        let plain = entry(r#"[["1",5],"a secret"]"#);
        assert_eq!(&*plain.text, "a •••• 5");
        assert!(!plain.can_unfold());
        assert_eq!(plain.values(), [LogValue::Text("a •••• 5".into())]);
        let object = entry(r#"[["1"],{"secret":"2"},"my secret"]"#);
        assert_eq!(&*object.text, r#"{••••: "my ••••"}"#);
        assert!(object.can_unfold());
        assert_eq!(
            object.values(),
            [LogValue::Object(vec![(
                "••••".into(),
                LogValue::Text("my ••••".into())
            )])]
        );
        for values in ["", "[", "[1]", "é"] {
            assert!(entry(values).text.starts_with("[unreadable"), "{values}");
        }
    }

    #[test]
    fn a_long_text_is_cut_after_secrets_are_hidden() {
        // The secret stands across the edge.
        let text = "x".repeat(LOG_TEXT_LIMIT - 3) + "secret" + &"y".repeat(LOG_TEXT_LIMIT);
        let long = entry(&format!(r#"[["1"],"{text}"]"#));
        assert!(long.is_cut && long.text.len() <= LOG_TEXT_LIMIT);
        assert!(!long.text.contains("sec"));
        assert!(long.can_unfold());
    }

    #[test]
    fn debug_output_has_no_values() {
        let error = ScriptError::stopped("token-1");
        let test = TestResult {
            name: "token-1".into(),
            outcome: TestOutcome::Passed,
        };
        let text = format!("{error:?} {test:?} {:?}", entry(r#"[["1"],"token-1"]"#));
        assert!(!text.contains("token-1"), "{text}");
        assert_eq!(error.to_string(), "Error: token-1");
    }
}
