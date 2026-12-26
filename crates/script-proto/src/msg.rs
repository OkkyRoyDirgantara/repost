//! The messages of the sandbox and of the tools, as JSON.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Exit code of the program when all of its memory together reached the limit.
pub const EXIT_MEMORY: i32 = 66;

/// Exit code of the program when the engine did not stop at its time limit.
pub const EXIT_LATE: i32 = 67;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Init {
    pub mode: Mode,
    /// Engine heap limit in bytes.
    pub memory_limit: usize,
    /// Engine stack limit in bytes; the engine ignores values above 16 MiB.
    pub stack_limit: usize,
    /// Options for the sandbox's `initialize` event. `None` when the caller
    /// sends the event itself (upstream test adapter).
    #[serde(default)]
    pub initialize: Option<Value>,
    /// Use the native replacements for slow JavaScript.
    #[serde(default = "yes")]
    pub native: bool,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Sandbox,
    Codegen,
    /// Runs a file that finds the proxy of an address.
    Pac,
}

/// What the program itself reads of an `Execute` frame. The engine reads the rest, which goes to
/// the sandbox: `id`, `event`, `context` and `options`.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Execute {
    /// Time for the script. The engine is stopped 500 ms later.
    pub timeout_ms: u64,
    /// The bytes sent in `BodyChunk` frames become `context.response.stream`.
    #[serde(default)]
    pub has_body: bool,
    /// Bytes for the engine. The first script can lower the limit of [`Init`], because a process
    /// can start before the settings of its send are known. Later ones only raise it. 0: no change.
    #[serde(default)]
    pub memory_limit: usize,
}

/// What the program itself reads of a `Reply` frame, the answer to something the sandbox asked
/// for. The engine reads `event`, for example `execution.response.<id>`, and `args`.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    /// The bytes sent in `BodyChunk` frames become `stream` of the third argument.
    #[serde(default)]
    pub has_body: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ready {
    pub boot_us: u64,
    pub heap_bytes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fault {
    pub reason: FaultReason,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FaultReason {
    /// The interrupt handler ended a script that did not stop in time.
    Interrupted,
    OutOfMemory,
    /// An error of the engine that scripts cannot catch.
    Engine,
    /// The host could not start or got a frame it does not understand.
    Host,
}
