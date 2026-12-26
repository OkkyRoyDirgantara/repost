use serde::{Deserialize, Serialize};
use serde_json::Value;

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
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Execute {
    pub id: String,
    pub event: Value,
    pub context: Value,
    pub options: Value,
    /// Script limit. The engine is interrupted 500 ms later.
    pub timeout_ms: u64,
    /// The bytes sent in `BodyChunk` frames become `context.response.stream`.
    #[serde(default)]
    pub has_body: bool,
}

/// The part of `Execute` that the host reads itself; the engine parses the rest.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteHead {
    pub timeout_ms: u64,
    #[serde(default)]
    pub has_body: bool,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyHead {
    #[serde(default)]
    pub has_body: bool,
}

/// Answer to something the sandbox asked for: `pm.sendRequest`, cookies, vault.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    /// Full event name, for example `execution.response.<id>`.
    pub event: String,
    pub args: Vec<Value>,
    /// The pending body becomes `stream` of the second argument after the id.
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
