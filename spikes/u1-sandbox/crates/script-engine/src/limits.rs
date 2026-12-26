use std::time::Duration;

/// All limits for one send. Values are the proposal measured in this spike.
#[derive(Clone, Debug)]
pub struct Limits {
    /// Limit per script; the sandbox reports it itself.
    pub script: Duration,
    /// The host process is killed this long after `script`.
    pub kill_after: Duration,
    pub engine_memory: usize,
    pub engine_stack: usize,
    /// Largest frame that is not a console entry.
    pub frame: usize,
    /// Larger console entries are dropped and counted.
    pub console_entry: usize,
    pub console_entries: usize,
    pub console_bytes: usize,
    pub tests: usize,
    /// Changed variables per script, all scopes together.
    pub variable_changes: usize,
    pub variable_bytes: usize,
    pub requests: usize,
    pub requests_in_flight: usize,
    /// Everything one script sends except console entries: test results,
    /// requests, cookie calls and the final result.
    pub event_bytes: usize,
    /// One response for `pm.sendRequest`.
    pub response: usize,
    /// Response bytes for `pm.sendRequest` held in the application at one time.
    pub response_bytes: usize,
    /// Bytes on their way to the host; new requests wait above this.
    pub queue_bytes: usize,
    /// Cookie and vault calls.
    pub store_calls: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            script: Duration::from_secs(10),
            kill_after: Duration::from_secs(1),
            engine_memory: 512 << 20,
            engine_stack: 12 << 20,
            frame: 32 << 20,
            console_entry: 1 << 20,
            console_entries: 5_000,
            console_bytes: 16 << 20,
            tests: 10_000,
            variable_changes: 10_000,
            variable_bytes: 16 << 20,
            requests: 1_000,
            requests_in_flight: 10,
            event_bytes: 64 << 20,
            response: 50 << 20,
            response_bytes: 64 << 20,
            queue_bytes: 8 << 20,
            store_calls: 10_000,
        }
    }
}
