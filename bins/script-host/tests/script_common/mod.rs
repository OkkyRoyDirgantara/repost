//! Runs scripts in the real program and collects what they do.
#![allow(dead_code)] // Each test program uses another part.

pub mod backend;
pub mod client;
pub mod collection;
pub mod engine;
#[cfg(target_os = "macos")]
pub mod footprint;
pub mod golden;
pub mod server;

use api_core::json;
use api_scripts::{
    Answer, Before, Limits, LogLevel, OwnerKind, PathElement, Phase, Ready, ResponseBody,
    ScriptError, ScriptEvent, ScriptEventKind, ScriptHosts, ScriptJob, ScriptResponse, ScriptRun,
    ScriptScopes, ScriptSet, ScriptSummary, SentRequest, TestOutcome, Trust, TrustedScripts,
    VariableAction, VariableChange, VariableTable,
};
use backend::TestBackend;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub fn program() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_script-host"))
}

pub fn hosts() -> ScriptHosts {
    ScriptHosts::with_program(tokio::runtime::Handle::current(), program().to_owned())
}

/// A collection, folder or request: its kind, its name, and its events as in a collection file.
pub type Step<'a> = (OwnerKind, &'a str, serde_json::Value);

/// The scripts on the way from a collection to a request.
pub fn path(steps: &[Step<'_>]) -> TrustedScripts {
    let docs: Vec<_> = steps
        .iter()
        .map(|(_, _, events)| {
            json::parse(&serde_json::json!({ "event": events }).to_string()).unwrap()
        })
        .collect();
    let mut path = Vec::new();
    for ((kind, name, _), doc) in steps.iter().zip(&docs) {
        path.push(PathElement {
            kind: *kind,
            id: name,
            name,
            doc,
            trust: Trust::Trusted,
        });
    }
    ScriptSet::of_path(&path).approve().unwrap()
}

/// An event of a collection file.
pub fn event(phase: Phase, code: &str) -> serde_json::Value {
    serde_json::json!({ "listen": phase.listen(), "script": { "exec": code } })
}

/// Scripts of one request, in the order of the list.
pub fn scripts(list: &[(Phase, &str)]) -> TrustedScripts {
    let events = list
        .iter()
        .map(|(phase, code)| event(*phase, code))
        .collect();
    path(&[(OwnerKind::Request, "Request", events)])
}

pub struct Bench {
    pub hosts: ScriptHosts,
    pub limits: Limits,
    pub backend: Arc<TestBackend>,
    pub scopes: ScriptScopes,
    /// The item.
    pub item: String,
    /// What Post-response scripts see as the request that went out.
    pub sent: SentRequest,
    pub cancel: CancellationToken,
    /// Sees each event when it arrives.
    pub on_event: Option<OnEvent>,
}

type OnEvent = Arc<dyn Fn(&ScriptEvent) + Send + Sync>;

/// Everything that one send gave.
#[derive(Debug)]
pub struct Outcome {
    pub events: Vec<ScriptEvent>,
    /// `None` when the request was not sent.
    pub ready: Option<Box<Ready>>,
    pub summary: ScriptSummary,
    pub time: Duration,
}

pub fn response(body: ResponseBody) -> ScriptResponse {
    ScriptResponse {
        status: 200,
        reason: "OK".into(),
        headers: vec![("Content-Type".into(), "application/json".into())],
        received: body.len(),
        body,
        time: Duration::from_millis(12),
        url: "http://main.test/a".into(),
    }
}

impl Bench {
    pub fn new() -> Self {
        Self {
            hosts: hosts(),
            limits: Limits::default(),
            backend: Arc::new(TestBackend {
                allowed: vec!["main.test".into()],
                ..TestBackend::default()
            }),
            scopes: ScriptScopes::new(
                Some(VariableTable::default()),
                Some(VariableTable::default()),
                VariableTable::default(),
            ),
            item: r#"{"name":"Request","request":{"method":"GET","url":"http://main.test/a","header":[]}}"#.into(),
            sent: SentRequest {
                method: "GET".into(),
                url: "http://main.test/a".into(),
                ..SentRequest::default()
            },
            cancel: CancellationToken::new(),
            on_event: None,
        }
    }

    pub async fn pre(&self, code: &str) -> Outcome {
        self.send(&[(Phase::PreRequest, code)], Answer::Failed)
            .await
    }

    pub async fn test(&self, code: &str) -> Outcome {
        self.with_body(code, ResponseBody::Memory("{\"a\":[1,2]}".into()))
            .await
    }

    pub async fn with_body(&self, code: &str, body: ResponseBody) -> Outcome {
        self.send(
            &[(Phase::PostResponse, code)],
            Answer::Response(response(body)),
        )
        .await
    }

    /// One send with these scripts, which gets this answer.
    pub async fn send(&self, list: &[(Phase, &str)], answer: Answer) -> Outcome {
        self.run(scripts(list), answer).await
    }

    pub async fn run(&self, scripts: TrustedScripts, answer: Answer) -> Outcome {
        let (events, mut arrived) = mpsc::channel::<ScriptEvent>(256);
        let job = ScriptJob {
            scripts,
            scopes: self.scopes.clone(),
            limits: self.limits.clone(),
        };
        let (hosts, backend, cancel) = (
            self.hosts.clone(),
            self.backend.clone(),
            self.cancel.clone(),
        );
        let item = json::parse(&self.item).unwrap();
        let sent = self.sent.clone();
        let start = Instant::now();
        let run = async move {
            let mut run = ScriptRun::new(job, hosts, backend, events, cancel);
            let ready = match run.before(item).await {
                Before::Send(ready) => {
                    run.after(sent, answer).await;
                    Some(ready)
                }
                Before::Skip | Before::Cancelled => None,
            };
            (ready, run.finish())
        };
        let collect = async {
            let mut events = Vec::new();
            while let Some(event) = arrived.recv().await {
                if let Some(on_event) = &self.on_event {
                    on_event(&event);
                }
                events.push(event);
            }
            events
        };
        let ((ready, summary), events) = tokio::join!(run, collect);
        Outcome {
            events,
            ready,
            summary,
            time: start.elapsed(),
        }
    }
}

impl Outcome {
    pub fn find<T>(&self, get: impl Fn(&ScriptEventKind) -> Option<T>) -> Vec<T> {
        self.events
            .iter()
            .filter_map(|event| get(&event.kind))
            .collect()
    }

    /// The request that would be sent, as JSON.
    pub fn request(&self) -> serde_json::Value {
        let item = json::to_string(&self.ready.as_ref().unwrap().item);
        serde_json::from_str::<serde_json::Value>(&item).unwrap()["request"].take()
    }

    /// The changes for the database, each as `scope key = value` or `scope key unset`.
    pub fn changes(&self) -> Vec<String> {
        let show = |change: &VariableChange| {
            let (scope, key) = (format!("{:?}", change.scope).to_lowercase(), &change.key);
            match &change.action {
                VariableAction::Set {
                    value,
                    secret: None,
                } => format!("{scope} {key} = {}", value.json()),
                VariableAction::Set {
                    value,
                    secret: Some(on),
                } => {
                    format!("{scope} {key} = {} secret: {on}", value.json())
                }
                VariableAction::Unset => format!("{scope} {key} unset"),
            }
        };
        self.summary.changes.iter().map(show).collect()
    }

    /// Texts of the Console, without notices.
    pub fn logs(&self) -> Vec<String> {
        self.find(|kind| match kind {
            ScriptEventKind::Log(entry) => Some(entry.text.to_string()),
            _ => None,
        })
    }

    pub fn warnings(&self) -> Vec<String> {
        self.find(|kind| match kind {
            ScriptEventKind::Log(entry) if entry.level == LogLevel::Warn => {
                Some(entry.text.to_string())
            }
            _ => None,
        })
    }

    pub fn notices(&self) -> Vec<String> {
        self.find(|kind| match kind {
            ScriptEventKind::Notice(text) => Some(text.clone()),
            _ => None,
        })
    }

    pub fn errors(&self) -> Vec<ScriptError> {
        self.find(|kind| match kind {
            ScriptEventKind::Error(error) => Some(error.clone()),
            _ => None,
        })
    }

    /// The only error, as text.
    pub fn error(&self) -> String {
        let errors = self.errors();
        assert!(
            errors.len() <= 1,
            "{:?}",
            errors.iter().map(ToString::to_string).collect::<Vec<_>>()
        );
        errors.first().map(ToString::to_string).unwrap_or_default()
    }

    /// `name` or `name: message` of each failed test.
    pub fn tests(&self) -> Vec<String> {
        self.find(|kind| match kind {
            ScriptEventKind::Test(test) => Some(match &test.outcome {
                TestOutcome::Passed => format!("ok {}", test.name),
                TestOutcome::Skipped => format!("skipped {}", test.name),
                TestOutcome::Failed { error, message } => {
                    format!("failed {}: {error}: {message}", test.name)
                }
            }),
            _ => None,
        })
    }

    /// Panics with the reason when the script did not end well.
    pub fn fine(self) -> Self {
        let errors: Vec<_> = self.errors().iter().map(ToString::to_string).collect();
        assert!(errors.is_empty(), "{errors:?}");
        assert!(
            self.summary.unavailable.is_none(),
            "{:?}",
            self.summary.unavailable
        );
        self
    }
}
