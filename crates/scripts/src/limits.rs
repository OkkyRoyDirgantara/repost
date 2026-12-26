use api_core::settings::ScriptSettings;
use std::time::Duration;

const MB: usize = 1 << 20;

/// What the scripts of one send may use (architecture sections 5.2 and 7.2). All scripts of a
/// send count together, except for the time.
#[derive(Clone, Debug)]
pub struct Limits {
    /// For each script. The sandbox itself reports when it is over.
    pub script: Duration,
    /// The process is killed this long after `script`.
    pub kill_after: Duration,
    /// Memory of the JavaScript engine.
    pub memory: usize,
    /// The same for a response body above `large_body`: 1 GB, or `memory` when that is more.
    pub memory_large: usize,
    pub large_body: u64,
    /// The largest response body that scripts can read.
    pub body: u64,
    /// The largest message of the process that is not a log entry.
    pub message: usize,
    /// Larger log entries are dropped and counted, like all that come after the next two limits.
    pub log_entry: usize,
    pub log_entries: usize,
    pub log_bytes: usize,
    pub tests: usize,
    pub variable_changes: usize,
    pub variable_bytes: usize,
    /// Calls of `pm.sendRequest`.
    pub requests: usize,
    /// Further calls wait, also while a response is still on its way to the process.
    pub requests_at_once: usize,
    /// The largest response of `pm.sendRequest`.
    pub response: u64,
    /// Calls for cookies and for `pm.vault`.
    pub store_calls: usize,
    /// Everything else: test results, requests, the visualizer, the changed request.
    pub other_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            script: Duration::from_secs(10),
            kill_after: Duration::from_secs(1),
            memory: 512 * MB,
            memory_large: 1024 * MB,
            large_body: 20 * MB as u64,
            body: 50 * MB as u64,
            message: 32 * MB,
            log_entry: MB,
            log_entries: 5_000,
            log_bytes: 16 * MB,
            tests: 10_000,
            variable_changes: 10_000,
            variable_bytes: 16 * MB,
            requests: 1_000,
            requests_at_once: 10,
            response: 50 * MB as u64,
            store_calls: 10_000,
            other_bytes: 64 * MB,
        }
    }
}

impl From<&ScriptSettings> for Limits {
    fn from(settings: &ScriptSettings) -> Self {
        let memory = usize::try_from(settings.memory_mb).unwrap_or(usize::MAX / MB);
        let memory = memory.saturating_mul(MB);
        Self {
            script: Duration::from_millis(settings.timeout_ms),
            memory,
            memory_large: memory.max(Self::default().memory_large),
            ..Self::default()
        }
    }
}

impl Limits {
    /// Memory of the engine for a script that gets a body of this size.
    pub(crate) fn memory_for(&self, body: u64) -> usize {
        if body > self.large_body {
            self.memory_large
        } else {
            self.memory
        }
    }
}
