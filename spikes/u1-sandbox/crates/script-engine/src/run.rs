//! Runs one script in a host and answers what the sandbox asks for.

use crate::{
    cookies::Jar,
    gate::Gate,
    host::{Host, HostError, Incoming},
    http,
    limits::Limits,
    scopes::{Changes, Scopes},
};
use script_proto::{Kind, flatted, msg, teleport};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::Ordering,
        mpsc::RecvTimeoutError,
    },
    time::{Duration, Instant},
};

/// Exit code of `script-host` when the whole process reached its memory limit.
const EXIT_MEMORY: i32 = 66;

/// Everything a run reports, in order. A list is enough for the spike; the
/// application would pass these on to the Console and Test Results.
pub type Log = Vec<Value>;

pub struct Job<'a> {
    pub event: &'a Value,
    pub label: Option<&'a str>,
    pub context: Value,
    pub legacy: Value,
    pub cursor: Value,
    /// Bytes of the response, sent apart from the JSON.
    pub body: Option<&'a [u8]>,
}

#[derive(Clone, Debug, Default)]
pub struct ScriptResult {
    pub error: Option<Value>,
    pub skipped: bool,
    pub local: Changes,
    pub environment: Changes,
    pub collection: Changes,
    pub globals: Changes,
    pub request: Option<Value>,
    pub next_request: Option<Value>,
    pub visualizer: Option<Value>,
    pub is_async: bool,
    /// The process was stopped or broke; it must not run another script.
    pub host_lost: bool,
}

/// Access of scripts to cookies: the main request's host plus the allowed list.
#[derive(Clone, Debug, Default)]
pub struct CookieRules {
    pub main_host: String,
    pub allowed: Vec<String>,
}

impl CookieRules {
    pub fn allows(&self, domain: &str) -> bool {
        domain == self.main_host || self.allowed.iter().any(|d| d == domain)
    }
}

pub struct Runner {
    pub limits: Limits,
    pub jar: Arc<Mutex<Jar>>,
    pub rules: CookieRules,
    pub log: Log,
}

struct Counters {
    tests: usize,
    requests: usize,
    event_bytes: usize,
    store_calls: usize,
    in_flight: usize,
}

fn short_error(e: &Value) -> Value {
    match e {
        Value::Null => Value::Null,
        Value::Object(o) => json!({ "name": o.get("name"), "message": o.get("message") }),
        v => json!({ "name": "Error", "message": v }),
    }
}

/// `pm.sendRequest` must not read files. Returns the files that were removed.
fn remove_files(request: &mut Value) -> bool {
    let Some(body) = request.get_mut("body").filter(|b| b.is_object()) else { return false };
    match body.get("mode").and_then(Value::as_str).map(str::to_ascii_lowercase).as_deref() {
        Some("file") => {
            *body = Value::Null;
            true
        }
        Some("formdata") => {
            let Some(rows) = body.get_mut("formdata").and_then(Value::as_array_mut) else { return false };
            let before = rows.len();
            rows.retain(|r| !r.get("type").and_then(Value::as_str).is_some_and(|t| t.eq_ignore_ascii_case("file")));
            rows.len() != before
        }
        _ => false,
    }
}

impl Runner {
    pub fn new(limits: Limits) -> Self {
        Self { limits, jar: Arc::default(), rules: CookieRules::default(), log: Vec::new() }
    }

    pub fn run(&mut self, host: &mut Host, job: Job<'_>) -> ScriptResult {
        let id = crate::uuid();
        let label = json!(job.label);
        self.log.push(json!({ "t": "beforeScript", "script": label }));
        let mut cursor = job.cursor;
        cursor["execution"] = json!(id);
        let timeout_ms = self.limits.script.as_millis() as u64;
        let message = msg::Execute {
            id: id.clone(),
            event: job.event.clone(),
            context: job.context,
            options: json!({
                "cursor": cursor,
                "timeout": timeout_ms,
                "legacy": job.legacy,
                "variableMutationsOnly": true,
                // Without this `pm.require` is missing and fails as "not a function".
                "resolvedPackages": {},
            }),
            timeout_ms,
            has_body: job.body.is_some(),
        };
        let start = Instant::now();
        let dropped = host.dropped_logs.load(Ordering::Relaxed);
        let sent = job.body.map_or(Ok(()), |b| host.send_body(b)).and_then(|()| host.send_json(Kind::Execute, &message));
        drop(message);
        let l = &self.limits;
        let gate = Gate::new(l.response_bytes, l.response, host.queued.clone(), l.queue_bytes);
        let mut result = match sent {
            Ok(()) => self.serve(host, &gate, &id, &label, start),
            Err(e) => lost(e.to_string()),
        };
        gate.close();
        if result.host_lost {
            host.kill();
        }
        let dropped = host.dropped_logs.load(Ordering::Relaxed) - dropped;
        if dropped > 0 {
            self.log.push(json!({ "t": "dropped", "script": label, "count": dropped, "text": format!("{dropped} log entries dropped") }));
        }
        if let Some(e) = &result.error {
            if result.host_lost {
                self.log.push(json!({ "t": "exception", "script": label, "error": e }));
            }
            result.error = Some(short_error(e));
        }
        self.log.push(json!({ "t": "script", "script": label, "error": result.error, "async": result.is_async }));
        result
    }

    fn serve(&mut self, host: &mut Host, gate: &Arc<Gate>, id: &str, label: &Value, start: Instant) -> ScriptResult {
        let kill_at = start + self.limits.script + self.limits.kill_after;
        let mut n = Counters { tests: 0, requests: 0, event_bytes: 0, store_calls: 0, in_flight: 0 };
        let mut waiting: VecDeque<(Value, Value)> = VecDeque::new();
        let mut skipped = false;
        loop {
            while n.in_flight < self.limits.requests_in_flight && host.queued() < self.limits.queue_bytes {
                let Some((event_id, request)) = waiting.pop_front() else { break };
                n.in_flight += 1;
                self.start_request(host, gate, id, event_id, request);
            }
            let left = kill_at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return lost("sandbox not responding");
            }
            // Waiting requests may start as soon as the host has read more.
            let wait = if waiting.is_empty() { left } else { left.min(Duration::from_millis(20)) };
            let incoming = match host.incoming.recv_timeout(wait) {
                Ok(m) => m,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return lost("the script process ended"),
            };
            let frame = match incoming {
                Incoming::Frame(f) => f,
                Incoming::Note(v) => {
                    self.log.push(v);
                    continue;
                }
                Incoming::Reply(reply, body, reader) => {
                    n.in_flight = n.in_flight.saturating_sub(1);
                    if let Err(e) = reply_with(host, &reply, body.as_deref()) {
                        return lost(e.to_string());
                    }
                    // Only now the bytes count as queued instead of held.
                    drop(reader);
                    continue;
                }
                Incoming::Closed(m) => {
                    return lost(match host.exit_code() {
                        Some(EXIT_MEMORY) => "the script used too much memory".to_owned(),
                        _ => m,
                    });
                }
            };
            match frame.kind {
                Kind::Console => {
                    if !skipped {
                        self.console(label, &frame.payload);
                    }
                    continue;
                }
                Kind::Event => {
                    n.event_bytes += frame.payload.len();
                    if n.event_bytes > self.limits.event_bytes {
                        return lost(format!("more than {} MB of results and requests in one script", self.limits.event_bytes >> 20));
                    }
                }
                Kind::Fault => {
                    let f = serde_json::from_slice::<msg::Fault>(&frame.payload);
                    return lost(f.map_or_else(|e| e.to_string(), |f| f.message));
                }
                Kind::Notice => {
                    self.log.push(json!({ "t": "notice", "script": label, "text": String::from_utf8_lossy(&frame.payload) }));
                    continue;
                }
                k => return lost(format!("unexpected {k:?} frame")),
            }
            let args = match flatted::parse(&frame.payload, flatted::Budget::default()) {
                Ok(Value::Array(a)) if a.first().is_some_and(Value::is_string) => a,
                Ok(_) => return lost("bad event"),
                Err(e) => return lost(format!("bad event: {e}")),
            };
            let name = args[0].as_str().unwrap_or_default();
            // Per-run events end with the id; the general copies are not needed.
            let Some(kind) = name.strip_suffix(id).and_then(|n| n.strip_suffix('.')) else { continue };
            let arg = |i: usize| args.get(i + 1).cloned().unwrap_or(Value::Null);
            let answer = |event: &str, a: Vec<Value>| msg::Reply { event: format!("{event}.{id}"), args: a, has_body: false };
            let outcome = match kind {
                "execution.assertion" => {
                    let list = arg(1);
                    let list = list.as_array().map(Vec::as_slice).unwrap_or(&[]);
                    n.tests += list.len();
                    if n.tests > self.limits.tests {
                        return lost(format!("more than {} test results in one script", self.limits.tests));
                    }
                    if !skipped {
                        let list: Vec<Value> = list
                            .iter()
                            .map(|a| {
                                let mut a = a.clone();
                                a["error"] = short_error(&a["error"]);
                                a
                            })
                            .collect();
                        self.log.push(json!({ "t": "assertion", "script": label, "list": list }));
                    }
                    Ok(())
                }
                "execution.error" => {
                    if !skipped {
                        self.log.push(json!({ "t": "exception", "script": label, "error": short_error(&arg(1)) }));
                    }
                    Ok(())
                }
                "execution.skipRequest" => {
                    skipped = true;
                    Ok(())
                }
                "execution.request" => {
                    n.requests += 1;
                    if n.requests > self.limits.requests {
                        return lost(format!("more than {} requests in one script", self.limits.requests));
                    }
                    let mut request = arg(3);
                    if remove_files(&mut request) {
                        self.log.push(json!({ "t": "console", "script": label, "level": "warn", "text": "uploading files from scripts is not allowed" }));
                    }
                    waiting.push_back((arg(2), request));
                    Ok(())
                }
                "execution.cookies" | "execution.vault" | "execution.datasets" | "execution.datasets.stream" | "execution.run_collection_request" => {
                    n.store_calls += 1;
                    if n.store_calls > self.limits.store_calls {
                        return lost(format!("more than {} cookie or vault calls in one script", self.limits.store_calls));
                    }
                    let reply = match kind {
                        "execution.cookies" => self.cookies(&answer, &args),
                        "execution.vault" => answer(kind, vec![arg(0), json!("pm.vault is not supported yet")]),
                        "execution.run_collection_request" => answer(
                            "execution.run_collection_request_response",
                            vec![arg(2), json!({ "name": "Error", "message": "pm.execution.runRequest is not supported" })],
                        ),
                        _ => answer(kind, vec![arg(0), json!("pm.datasets is not supported")]),
                    };
                    reply_with(host, &reply, None)
                }
                "execution.result" => return self.finish(&args, skipped),
                _ => Ok(()),
            };
            if let Err(e) = outcome {
                return lost(e.to_string());
            }
        }
    }

    fn console(&mut self, label: &Value, payload: &[u8]) {
        let budget = flatted::Budget { depth: 8, nodes: 32, bytes: 2 << 20 };
        // [event, cursor, level, teleport text]; the text is decoded for display only.
        let Ok(Value::Array(a)) = flatted::parse(payload, budget) else { return };
        let (level, text) = (a.get(2).cloned().unwrap_or_default(), a.get(3).cloned().unwrap_or_default());
        let shown = teleport::parse(text.as_str().unwrap_or_default().as_bytes(), flatted::Budget::default())
            .map_or_else(|e| format!("[unreadable log entry: {e}]"), |a| a.to_string());
        self.log.push(json!({ "t": "console", "script": label, "level": level, "text": text, "shown": shown }));
    }

    fn cookies(&self, answer: &dyn Fn(&str, Vec<Value>) -> msg::Reply, args: &[Value]) -> msg::Reply {
        let event_id = args.get(1).cloned().unwrap_or_default();
        let method = args.get(3).and_then(Value::as_str).unwrap_or_default();
        let list = args.get(4).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
        let r = match self.jar.lock() {
            Ok(mut j) => j.call(method, list, |d| self.rules.allows(d)),
            Err(_) => Err("CookieStore: no store found".into()),
        };
        answer(
            "execution.cookies",
            match r {
                Ok(v) => vec![event_id, Value::Null, v.unwrap_or_default()],
                Err(e) => vec![event_id, json!(e)],
            },
        )
    }

    fn start_request(&self, host: &Host, gate: &Arc<Gate>, id: &str, event_id: Value, request: Value) {
        let (events, jar) = (host.events.clone(), self.jar.clone());
        let event = format!("execution.response.{id}");
        let mut reader = gate.reader();
        std::thread::spawn(move || {
            // Variables are not filled in requests from scripts; Postman does the same.
            let sent = http::send(&request, &Scopes::default(), &jar, &mut |n| reader.room(n));
            let method = sent.request.get("method").cloned().unwrap_or_default();
            let (reply, body, note) = match sent.response {
                Ok(r) => {
                    let cookies = jar.lock().map(|j| j.list(&sent.host, &sent.path)).unwrap_or_default();
                    let note = json!({ "t": "request", "error": null, "method": method, "code": r.code });
                    let (response, body) = response_json(r);
                    let args = vec![event_id, Value::Null, response, json!({ "cookies": cookies })];
                    (msg::Reply { event, args, has_body: true }, Some(body), note)
                }
                Err(e) => {
                    let note = json!({ "t": "request", "error": short_error(&e), "method": method });
                    (msg::Reply { event, args: vec![event_id, e], has_body: false }, None, note)
                }
            };
            let _ = events.send(Incoming::Note(note));
            let _ = events.send(Incoming::Reply(reply, body, Some(reader)));
        });
    }

    fn finish(&self, args: &[Value], skipped: bool) -> ScriptResult {
        let error = args.get(1).filter(|e| !e.is_null()).cloned();
        let Some(r) = args.get(2).filter(|r| r.is_object()) else {
            return ScriptResult { error, skipped, ..Default::default() };
        };
        let changes = |scope: &str| r.pointer(&format!("/{scope}/mutations")).map(Changes::parse).unwrap_or_default();
        let result = ScriptResult {
            error,
            skipped,
            local: changes("_variables"),
            environment: changes("environment"),
            collection: changes("collectionVariables"),
            globals: changes("globals"),
            request: r.get("request").filter(|v| v.is_object()).cloned(),
            next_request: r.pointer("/return/nextRequest").cloned(),
            visualizer: r.pointer("/return/visualizer").filter(|v| v.is_object()).cloned(),
            is_async: r.pointer("/return/async").and_then(Value::as_bool).unwrap_or(false),
            host_lost: false,
        };
        let all = [&result.local, &result.environment, &result.collection, &result.globals];
        let (count, bytes) = all.iter().fold((0, 0), |(c, b), s| (c + s.0.len(), b + s.bytes()));
        if count > self.limits.variable_changes {
            return lost(format!("more than {} variables changed in one script", self.limits.variable_changes));
        }
        if bytes > self.limits.variable_bytes {
            return lost(format!("variable changes above {} MB in one script", self.limits.variable_bytes >> 20));
        }
        result
    }
}

fn lost(message: impl Into<String>) -> ScriptResult {
    ScriptResult { error: Some(json!({ "name": "Error", "message": message.into() })), host_lost: true, ..Default::default() }
}

fn reply_with(host: &Host, reply: &msg::Reply, body: Option<&[u8]>) -> Result<(), HostError> {
    if let Some(b) = body {
        host.send_body(b)?;
    }
    host.send_json(Kind::Reply, reply)
}

/// The response in the shape the sandbox expects, without its bytes.
pub fn response_json(r: http::Response) -> (Value, Vec<u8>) {
    let header: Vec<Value> = r.headers.iter().map(|(k, v)| json!({ "key": k, "value": v })).collect();
    let json = json!({
        "id": crate::uuid(),
        "code": r.code,
        "status": r.reason,
        "header": header,
        "responseTime": r.time_ms,
        "downloadedBytes": r.body.len(),
    });
    (json, r.body)
}
