//! Helpers for the measuring programs: run one piece of code, read memory use.

use crate::{
    host::{Host, HostError},
    limits::Limits,
    run::{Job, Runner, ScriptResult},
};
use script_proto::msg;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

pub struct Probe {
    pub program: PathBuf,
    pub limits: Limits,
    /// Native crypto and Buffer helpers in the host.
    pub native: bool,
}

pub struct Outcome {
    pub result: ScriptResult,
    pub time: Duration,
    /// Text of all console entries of the script.
    pub console: Vec<String>,
    pub tests: Vec<Value>,
}

impl Outcome {
    pub fn error(&self) -> String {
        self.result.error.as_ref().and_then(|e| e.get("message")).map(|m| m.as_str().map_or_else(|| m.to_string(), Into::into)).unwrap_or_default()
    }
}

impl Probe {
    /// Takes the host program from the first argument, or from next to this one.
    pub fn from_args() -> std::io::Result<Self> {
        let program = match std::env::args().nth(1) {
            Some(p) => PathBuf::from(p),
            None => std::env::current_exe()?.with_file_name("script-host"),
        };
        Ok(Self { program: program.canonicalize()?, limits: Limits::default(), native: std::env::var_os("NO_NATIVE").is_none() })
    }

    pub fn host(&self) -> Result<Host, HostError> {
        let l = &self.limits;
        let init = msg::Init { mode: msg::Mode::Sandbox, memory_limit: l.engine_memory, stack_limit: l.engine_stack, initialize: Some(json!({})), native: self.native };
        let mut h = Host::start(&self.program, &init, l)?;
        h.wait_ready(Duration::from_secs(10))?;
        Ok(h)
    }

    pub fn runner(&self) -> Runner {
        Runner::new(self.limits.clone())
    }

    /// Runs `code` as a test script. `body` becomes the response.
    pub fn run(&self, runner: &mut Runner, host: &mut Host, code: &str, body: Option<&[u8]>, globals: Value) -> Outcome {
        let mut context = json!({
            "_variables": { "values": [] },
            "environment": { "values": [] },
            "globals": globals,
            "collectionVariables": { "values": [] },
            "data": {},
            "request": { "url": "http://127.0.0.1/", "method": "GET" },
            "cookies": [],
        });
        if let Some(b) = body {
            context["response"] = json!({ "id": crate::uuid(), "code": 200, "status": "OK", "header": [{ "key": "content-type", "value": "application/json" }], "responseTime": 1, "downloadedBytes": b.len() });
        }
        let event = json!({ "listen": "test", "script": { "id": "probe", "type": "text/javascript", "exec": [code] } });
        let from = runner.log.len();
        let start = Instant::now();
        let job = Job { event: &event, label: Some("probe"), context, legacy: json!({ "_itemId": "i", "_itemName": "n", "_itemPath": ["c", "n"], "_eventItemName": "n" }), cursor: json!({}), body };
        let result = runner.run(host, job);
        let time = start.elapsed();
        let new = &runner.log[from..];
        Outcome {
            result,
            time,
            console: new.iter().filter(|e| e["t"] == "console").map(|e| e["shown"].as_str().unwrap_or_default().to_owned()).collect(),
            tests: new.iter().filter(|e| e["t"] == "assertion").flat_map(|e| e["list"].as_array().cloned().unwrap_or_default()).collect(),
        }
    }
}

/// (current, highest) memory of a process, counted the way Activity Monitor does.
pub fn footprint(pid: u32) -> (u64, u64) {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: the buffer has the size of the requested flavour, and all-zero is a valid value.
    let info = unsafe {
        let r = libc::proc_pid_rusage(pid as i32, libc::RUSAGE_INFO_V4, info.as_mut_ptr().cast());
        if r != 0 {
            return (0, 0);
        }
        info.assume_init()
    };
    (info.ri_phys_footprint, info.ri_lifetime_max_phys_footprint)
}

pub fn mb(bytes: u64) -> f64 {
    bytes as f64 / (1 << 20) as f64
}
