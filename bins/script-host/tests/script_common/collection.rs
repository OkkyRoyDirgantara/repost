//! Sends the requests of a collection with the small client of these tests: the scripts on the
//! path, the request with their changes, the answer, and at the end their changes of variables.
//! The engine of the application does the same, see [`super::engine`].

use super::backend::{OnRequest, TestBackend};
use super::client::{self, request_event};
use api_core::dynamic::Generator;
use api_core::json::{self, Value};
use api_core::vars::Resolver;
use api_scripts::{
    Answer, Before, Limits, OwnerKind, PathElement, Ready, ScriptEvent, ScriptHosts, ScriptJob,
    ScriptRun, ScriptScopes, ScriptSet, ScriptSummary, ScriptVariable, SentRequest, Trust,
    VariableAction, VariableChange, VariableScope, VariableTable, VariableValue,
};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// The variables between two sends.
pub struct Tables {
    pub environment: VariableTable,
    pub collection: VariableTable,
    pub globals: VariableTable,
}

/// What happens during a send, in its order.
pub enum SendEvent {
    Script(ScriptEvent),
    /// A request of a script, or the main request, is done.
    Request(serde_json::Value),
}

impl From<ScriptEvent> for SendEvent {
    fn from(event: ScriptEvent) -> Self {
        Self::Script(event)
    }
}

pub struct Done {
    pub events: Vec<SendEvent>,
    pub is_skipped: bool,
    pub summary: ScriptSummary,
}

/// The variables of a collection or environment file.
pub fn table(file: &Value, name: &str) -> VariableTable {
    let text = |of: &Value, name: &str| {
        of.get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let is_on = |row: &Value, name: &str| row.get(name).and_then(Value::as_bool) == Some(true);
    let row = |row: &Value| ScriptVariable {
        key: text(row, "key"),
        value: VariableValue::from_json(&json::to_string(row.get("value").unwrap())).unwrap(),
        enabled: !is_on(row, "disabled"),
        secret: is_on(row, "secret"),
        locked: false,
    };
    let rows = file
        .get(name)
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    VariableTable {
        id: text(file, "id"),
        name: text(file, "name"),
        rows: rows.map(row).collect(),
    }
}

/// The path to each request, in the order of the file.
pub fn requests(collection: &Value) -> Vec<Vec<PathElement<'_>>> {
    fn walk<'a>(folder: &'a Value, path: &[PathElement<'a>], out: &mut Vec<Vec<PathElement<'a>>>) {
        for doc in folder
            .get("item")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let is_folder = doc.get("item").is_some();
            let mut path = path.to_vec();
            path.push(PathElement {
                kind: if is_folder {
                    OwnerKind::Folder
                } else {
                    OwnerKind::Request
                },
                id: doc.get("id").and_then(Value::as_str).unwrap_or_default(),
                name: doc.get("name").and_then(Value::as_str).unwrap_or_default(),
                doc,
                trust: Trust::Trusted,
            });
            if is_folder {
                walk(doc, &path, out);
            } else {
                out.push(path);
            }
        }
    }
    let info = |name: &str| {
        collection
            .get("info")
            .and_then(|info| info.get(name)?.as_str())
    };
    let root = PathElement {
        kind: OwnerKind::Collection,
        id: info("_postman_id").unwrap_or_default(),
        name: info("name").unwrap_or_default(),
        doc: collection,
        trust: Trust::Trusted,
    };
    let mut out = Vec::new();
    walk(collection, &[root], &mut out);
    out
}

impl Tables {
    /// What the Store will do with a change (data model section 6.3), without the difference
    /// between a shared and a local value.
    pub fn apply(&mut self, change: &VariableChange) {
        let rows = match change.scope {
            VariableScope::Environment => &mut self.environment.rows,
            VariableScope::Collection => &mut self.collection.rows,
            VariableScope::Globals => &mut self.globals.rows,
        };
        let is_it = |row: &ScriptVariable| row.enabled && *row.key == *change.key;
        match &change.action {
            VariableAction::Set { value, secret } => {
                match rows.iter_mut().rfind(|row| is_it(row)) {
                    Some(row) => {
                        row.value = value.clone();
                        row.secret = secret.unwrap_or(row.secret);
                    }
                    None => rows.push(ScriptVariable {
                        key: change.key.to_string(),
                        value: value.clone(),
                        enabled: true,
                        secret: secret.unwrap_or(false),
                        locked: false,
                    }),
                }
            }
            VariableAction::Unset => rows.retain(|row| !is_it(row)),
        }
    }
}

/// Sends the main request with the small client. The event is as in a recording.
async fn send_main(
    backend: &TestBackend,
    ready: Ready,
) -> (serde_json::Value, SentRequest, Answer) {
    let item: serde_json::Value = serde_json::from_str(&json::to_string(&ready.item)).unwrap();
    let resolver = Resolver::new(ready.scopes);
    let fill = |text: &str| match resolver.resolve(text, &mut Generator::system()) {
        Ok(resolved) => resolved.text,
        Err(_) => text.to_owned(),
    };
    let sent = client::send(&item, &fill, &backend.jar, u64::MAX).await;
    let event = request_event(&sent);
    let answer = sent.response.map_or(Answer::Failed, Answer::Response);
    (event, sent.request, answer)
}

/// Sends the request at the end of `path`.
pub async fn send(
    path: &[PathElement<'_>],
    tables: &mut Tables,
    hosts: &ScriptHosts,
    make: impl Fn(OnRequest) -> TestBackend,
    limits: &Limits,
) -> Done {
    let (events, mut arrived) = mpsc::channel(1 << 14);
    let tell = events.clone();
    let on_request = move |event| tell.try_send(SendEvent::Request(event)).ok().unwrap();
    let backend = Arc::new(make(Arc::new(on_request)));
    let job = ScriptJob {
        scripts: ScriptSet::of_path(path).approve().unwrap(),
        scopes: ScriptScopes::new(
            Some(tables.environment.clone()),
            Some(tables.collection.clone()),
            tables.globals.clone(),
        ),
        limits: limits.clone(),
    };
    let item = path.last().unwrap().doc.clone();
    let mut run = ScriptRun::new(
        job,
        hosts.clone(),
        backend.clone(),
        events.clone(),
        CancellationToken::new(),
    );
    let is_skipped = match run.before(item).await {
        Before::Send(ready) => {
            let (event, request, answer) = send_main(&backend, *ready).await;
            events.try_send(SendEvent::Request(event)).ok().unwrap();
            run.after(request, answer).await;
            false
        }
        Before::Skip => true,
        Before::Cancelled => panic!("nobody cancelled"),
    };
    let summary = run.finish();
    for change in &summary.changes {
        tables.apply(change);
    }
    drop(events);
    arrived.close();
    let mut events = Vec::new();
    while let Some(event) = arrived.recv().await {
        events.push(event);
    }
    Done {
        events,
        is_skipped,
        summary,
    }
}
