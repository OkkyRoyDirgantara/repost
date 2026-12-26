//! Runs the scripts of a request and of its parents, as postman-runtime 7.57.0 does around its
//! sandbox: order, variables, changes of the request, `pm.sendRequest`, cookies, and limits.
//!
//! The way of one send: [`ScriptSet::of_path`] collects the scripts, [`ScriptSet::approve`] turns
//! them into [`TrustedScripts`], and [`ScriptRun`] runs them in a process of [`ScriptHosts`].
//! Everything that needs the network or a store goes through [`ScriptBackend`].

use std::hash::{BuildHasher as _, Hasher as _, RandomState};

mod backend;
mod connection;
mod event;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod fuzz;
mod hosts;
pub mod html_window;
mod limits;
pub mod pac;
pub mod process;
mod request;
mod run;
mod sandbox;
mod scopes;
mod serve;
pub mod snippets;
mod source;
mod wire;

pub use backend::{
    BoxFuture, Hide, ResponseBody, ScriptBackend, ScriptCookie, ScriptResponse, SubError,
    SubRequest,
};
pub use event::{
    ErrorKind, LOG_TEXT_LIMIT, LogEntry, LogLevel, LogValue, NextRequest, NotRun, ScriptError,
    ScriptEvent, ScriptEventKind, TEST_NAME_LIMIT, TestOutcome, TestResult, Visualizer, codes,
};
pub use hosts::ScriptHosts;
pub use limits::Limits;
pub use request::{SentBody, SentHeader, SentRequest};
pub use run::{Answer, Before, Ready, ScriptJob, ScriptRun, ScriptSummary};
pub use scopes::{
    ScriptScopes, ScriptVariable, VariableAction, VariableChange, VariableScope, VariableTable,
    VariableValue,
};
pub use source::{
    Owner, OwnerKind, PathElement, Phase, Script, ScriptSet, Trust, TrustedScripts,
    UntrustedScripts, scripts_of,
};

/// Random UUID version 4 in text form.
pub fn uuid() -> String {
    let mut b = [0u8; 16];
    // Without a random source of the system the keys of a new hash map are the next best.
    if getrandom::fill(&mut b).is_err() {
        for part in b.chunks_mut(8) {
            let word = RandomState::new().build_hasher().finish();
            part.copy_from_slice(&word.to_le_bytes());
        }
    }
    b[6] = b[6] & 15 | 64;
    b[8] = b[8] & 63 | 128;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}
