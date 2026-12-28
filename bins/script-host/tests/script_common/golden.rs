//! Compares the sends of a recorded collection with what postman-runtime 7.57.0 did: every event
//! in its order, what arrived at the server, and the variables afterwards. The recordings come
//! from `tools/script-tests`.

use super::backend::{Jar, TestBackend};
use super::collection::{self, Done, SendEvent, Tables};
use super::engine;
use super::server::EchoServer;
use api_core::json;
use api_script_proto::flatted::Budget;
use api_script_proto::teleport;
use api_scripts::{
    LOG_TEXT_LIMIT, Limits, LogLevel, LogValue, NextRequest, PathElement, ScriptEventKind,
    ScriptHosts, ScriptVariable, TestOutcome, VariableTable,
};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub fn data(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/script-tests/data")
        .join(file)
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The names of all recordings with a list of known differences.
pub fn recordings() -> Vec<String> {
    recordings_in(&data(""))
}

pub fn recordings_in(folder: &Path) -> Vec<String> {
    let files = fs::read_dir(folder)
        .unwrap()
        .map(|file| file.unwrap().file_name());
    let names =
        files.filter_map(|file| Some(file.to_str()?.strip_suffix(".record.json")?.to_owned()));
    let mut names: Vec<String> = names.collect();
    names.sort();
    names
}

/// The words in place of the port, of random ids and of the marks between parts of a form.
fn general(text: &str, port: &str) -> String {
    let is_id = |text: &[u8]| {
        text.len() == 36
            && text.iter().enumerate().all(|(i, b)| match i {
                8 | 13 | 18 | 23 => *b == b'-',
                14 => *b == b'4',
                _ => b.is_ascii_digit() || (b'a'..=b'f').contains(b),
            })
    };
    let mark = "-".repeat(26);
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(next) = rest.chars().next() {
        let is_place = out.ends_with([':', '"']);
        if is_place
            && rest
                .strip_prefix(port)
                .is_some_and(|r| !r.starts_with(|c: char| c.is_alphanumeric()))
        {
            out.push_str("PORT");
            rest = &rest[port.len()..];
        } else if rest.len() >= 36 && is_id(&rest.as_bytes()[..36]) {
            out.push_str("UUID");
            rest = &rest[36..];
        } else if let Some(digits) = rest.strip_prefix(&mark)
            && digits.len() >= 24
            && digits.as_bytes()[..24].iter().all(u8::is_ascii_digit)
        {
            out.push_str("BOUNDARY");
            rest = &digits[24..];
        } else {
            out.push(next);
            rest = &rest[next.len_utf8()..];
        }
    }
    out
}

/// A log entry with its types, which the text for display does not show.
fn typed(value: &LogValue) -> Value {
    let list = |items: &[LogValue]| items.iter().map(typed).collect::<Vec<_>>();
    match value {
        LogValue::Undefined => json!("undefined"),
        LogValue::Null => Value::Null,
        LogValue::Bool(on) => json!(on),
        LogValue::Number(text) => json!(["number", text]),
        LogValue::BigInt(text) => json!(["bigint", text]),
        LogValue::Symbol(text) => json!(["symbol", text]),
        LogValue::Text(text) => json!(["text", text]),
        LogValue::Date(text) => json!(["date", text]),
        LogValue::RegExp(text) => json!(["regexp", text]),
        LogValue::Bytes(kind, text) => json!([kind, text]),
        LogValue::List(items) => json!(["list", list(items)]),
        LogValue::Map(items) => json!(["map", list(items)]),
        LogValue::Set(items) => json!(["set", list(items)]),
        LogValue::Object(members) => {
            json!([
                "object",
                members
                    .iter()
                    .map(|(key, value)| json!([key, typed(value)]))
                    .collect::<Vec<_>>()
            ])
        }
        LogValue::Circular => json!("circular"),
    }
}

/// What is compared of a send. `typed` belongs to the event with the same number.
#[derive(Default)]
struct Lists {
    events: Vec<Value>,
    typed: Vec<Option<Value>>,
    arrived: Vec<Value>,
    environment: Vec<Value>,
    collection: Vec<Value>,
    globals: Vec<Value>,
}

fn member(of: &Value, name: &str) -> Vec<Value> {
    of[name]
        .as_array()
        .unwrap_or_else(|| panic!("no list `{name}`"))
        .clone()
}

fn as_text(value: &Value) -> Value {
    match value {
        Value::String(_) => value.clone(),
        Value::Null => json!(""),
        other => json!(other.to_string()),
    }
}

/// The value that a name has. The order of rows and rows that are off do not matter.
fn effective(rows: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for row in rows.iter().filter(|row| row.get(2).is_none()) {
        out.retain(|old| old[0] != row[0]);
        out.push(row.clone());
    }
    out.sort_by_key(|row| row[0].to_string());
    out
}

fn recorded(send: &Value) -> Lists {
    let mut lists = Lists {
        arrived: member(send, "arrived"),
        environment: effective(&member(send, "environment")),
        collection: effective(&member(send, "collection")),
        globals: effective(&member(send, "globals")),
        ..Lists::default()
    };
    for mut event in member(send, "events") {
        let mut values = None;
        match event[0].as_str().unwrap() {
            "log" => {
                // The runtime writes some entries itself, as plain text.
                let text = event[2].as_str().unwrap().to_owned();
                if let Ok(args) = teleport::values(&text, Budget::default()) {
                    values = Some(args.iter().map(typed).collect());
                    let shown =
                        teleport::display(&text, Budget::default(), LOG_TEXT_LIMIT).unwrap();
                    assert!(!shown.is_cut, "a recording is no place for long texts");
                    event[2] = json!(shown.text);
                }
            }
            "error" => (event[1], event[2]) = (as_text(&event[1]), as_text(&event[2])),
            "test" if event.get(4).is_some() => event[4] = as_text(&event[4]),
            _ => {}
        }
        lists.events.push(event);
        lists.typed.push(values);
    }
    lists
}

fn ours(done: &Done, tables: &Tables, arrived: Vec<Value>) -> Lists {
    let rows = |table: &VariableTable| {
        let row = |row: &ScriptVariable| {
            let value: Value = serde_json::from_str(row.value.json()).unwrap();
            if row.enabled {
                json!([row.key, value])
            } else {
                json!([row.key, value, "disabled"])
            }
        };
        effective(&table.rows.iter().map(row).collect::<Vec<_>>())
    };
    let mut lists = Lists {
        arrived,
        environment: rows(&tables.environment),
        collection: rows(&tables.collection),
        globals: rows(&tables.globals),
        ..Lists::default()
    };
    let mut next = None;
    for event in &done.events {
        let mut values = None;
        let event = match event {
            SendEvent::Request(event) => event.clone(),
            SendEvent::Script(event) => match &event.kind {
                ScriptEventKind::Started => {
                    json!([
                        "started",
                        format!(
                            "{} {}",
                            event.script.owner.name,
                            event.script.phase.listen()
                        )
                    ])
                }
                ScriptEventKind::Log(entry) => {
                    let level = match entry.level {
                        LogLevel::Log => "log",
                        LogLevel::Info => "info",
                        LogLevel::Debug => "debug",
                        LogLevel::Warn => "warn",
                        LogLevel::Error => "error",
                        LogLevel::Clear => "clear",
                    };
                    values = entry
                        .can_unfold()
                        .then(|| entry.values().iter().map(typed).collect());
                    json!(["log", level, *entry.text])
                }
                ScriptEventKind::Notice(text) => json!(["notice", text]),
                ScriptEventKind::Test(test) => match &test.outcome {
                    TestOutcome::Passed => json!(["test", test.name, "passed"]),
                    TestOutcome::Skipped => json!(["test", test.name, "skipped"]),
                    TestOutcome::Failed { error, message } => {
                        json!(["test", test.name, "failed", error, message])
                    }
                },
                ScriptEventKind::Error(error) => json!(["error", error.name, error.message]),
                ScriptEventKind::NextRequest(name) => {
                    next = Some(match name {
                        NextRequest::Named(name) => json!(name),
                        NextRequest::Stop => Value::Null,
                    });
                    continue;
                }
                ScriptEventKind::Finished { failed, .. } => {
                    let mut event = vec![
                        json!("finished"),
                        json!(if *failed { "failed" } else { "fine" }),
                    ];
                    event.extend(next.take());
                    Value::Array(event)
                }
                // Compared by what they do.
                ScriptEventKind::Variables(_) | ScriptEventKind::RequestChanged => continue,
                ScriptEventKind::Skipped | ScriptEventKind::Visualizer(_) => continue,
                other => json!(["other", format!("{other:?}")]),
            },
        };
        lists.events.push(event);
        lists.typed.push(values);
    }
    if done.is_skipped {
        lists.events.push(json!(["skipped"]));
    }
    if let Some(visualizer) = &done.summary.visualizer {
        let html = match &visualizer.html {
            Ok(html) => html.clone(),
            Err(error) => format!("error: {error}"),
        };
        let data: Value = serde_json::from_str(&visualizer.data).unwrap();
        lists.events.push(json!(["visualizer", html, data]));
    }
    lists.typed.resize(lists.events.len(), None);
    lists
}

/// The parts that are different, each with the items of both sides, and calls `same` for each
/// pair that is equal.
fn differences(
    a: &[Value],
    b: &[Value],
    mut same: impl FnMut(usize, usize),
) -> Vec<(Vec<Value>, Vec<Value>)> {
    // Lengths of the longest common list from each pair of places.
    let mut common = vec![vec![0u16; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            common[i][j] = match a[i] == b[j] {
                true => common[i + 1][j + 1] + 1,
                false => common[i + 1][j].max(common[i][j + 1]),
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    let mut open = (Vec::new(), Vec::new());
    loop {
        let is_same = i < a.len() && j < b.len() && a[i] == b[j];
        if (is_same || (i == a.len() && j == b.len())) && open != Default::default() {
            out.push(std::mem::take(&mut open));
        }
        if is_same {
            same(i, j);
            (i, j) = (i + 1, j + 1);
        } else if i < a.len() && (j == b.len() || common[i + 1][j] >= common[i][j + 1]) {
            open.0.push(a[i].clone());
            i += 1;
        } else if j < b.len() {
            open.1.push(b[j].clone());
            j += 1;
        } else {
            return out;
        }
    }
}

/// Answers that are a tenth of a second apart overtake each other on a busy computer. Their place
/// among the other events stays.
fn answers_in_any_order(events: &mut [Value]) {
    let is_answer = |event: &Value| event[0] == "request";
    for run in events.chunk_by_mut(|a, b| is_answer(a) && is_answer(b)) {
        run.sort_by_key(Value::to_string);
    }
}

/// Only Postman sends this header: a random id.
fn remove_token(arrived: &mut Value) {
    if let Some(headers) = arrived["headers"].as_array_mut() {
        headers.retain(|header| header[0] != "Postman-Token");
    }
}

/// What a script may take. The recordings have scripts that never end. Windows tries for two
/// seconds before it says that nobody listens at a port, and one script asks three times.
const LIMIT: Duration = Duration::from_secs(if cfg!(windows) { 10 } else { 5 });

/// Who runs the scripts in their order and sends the requests. Each has its own list of
/// differences.
pub enum Client {
    /// The client of these tests, with its cookies.
    Small(Arc<Mutex<Jar>>),
    /// The application.
    Engine(api_engine::Engine),
}

impl Client {
    async fn send(
        &self,
        path: &[PathElement<'_>],
        tables: &mut Tables,
        hosts: &ScriptHosts,
        server: &EchoServer,
    ) -> Done {
        match self {
            Self::Small(jar) => {
                let make = |on_request| TestBackend {
                    jar: jar.clone(),
                    allowed: vec!["127.0.0.1".into(), "main.test".into()],
                    on_request: Some(on_request),
                    ..TestBackend::default()
                };
                let limits = Limits {
                    script: LIMIT,
                    ..Limits::default()
                };
                collection::send(path, tables, hosts, make, &limits).await
            }
            Self::Engine(engine) => {
                engine::send_recorded(engine, server, path, tables, hosts, LIMIT).await
            }
        }
    }

    fn is_engine(&self) -> bool {
        matches!(self, Self::Engine(_))
    }
}

/// The engine does not say what stands behind `#`, because that is not sent. Scripts see it.
fn remove_hash(event: &mut Value) {
    if event[0] == "request"
        && let Some((address, _)) = event[2].as_str().and_then(|text| text.split_once('#'))
    {
        event[2] = json!(address);
    }
}

/// A collection that was sent on this side, too.
pub struct Compared {
    pub sends: usize,
    pub events: usize,
    /// Each with the name of the request, the part, and the items of both sides.
    pub differences: Vec<Value>,
}

/// Sends every request of `<name>.collection.json` and compares it with `<name>.record.json`.
pub async fn differences_of(
    folder: &Path,
    name: &str,
    client: &Client,
    server: &EchoServer,
) -> Compared {
    let port = server.port().to_string();
    let file = |end: &str| read(&folder.join(format!("{name}.{end}.json")));
    let doc = json::parse(&file("collection")).unwrap();
    let record: Value = serde_json::from_str(&file("record")).unwrap();
    assert_eq!(record["runtime"], "7.57.0");

    let environment = json::parse(&read(&data("environment.json"))).unwrap();
    let globals = json!({ "values": [{ "key": "port", "value": port }] });
    let globals = json::parse(&globals.to_string()).unwrap();
    let mut tables = Tables {
        environment: collection::table(&environment, "values"),
        collection: collection::table(&doc, "variable"),
        globals: collection::table(&globals, "values"),
    };
    let hosts = super::hosts();
    let agent = format!("{}/{}", api_core::app::APP_NAME, env!("CARGO_PKG_VERSION"));

    let paths = collection::requests(&doc);
    let sends = member(&record, "sends");
    assert_eq!(paths.len(), sends.len());
    let mut found = Vec::new();
    let mut events = 0;
    for (path, send) in paths.iter().zip(&sends) {
        let request = path.last().unwrap().name;
        assert_eq!(send["request"], request);
        let done = client.send(path, &mut tables, &hosts, server).await;
        let general = |list: Vec<Value>| -> Vec<Value> {
            let text = general(&json!(list).to_string(), &port);
            serde_json::from_str(&text.replace(&agent, "PostmanRuntime/7.57.0")).unwrap()
        };
        // Requests that start together arrive in any order.
        let sorted = |mut list: Vec<Value>| {
            list.sort_by_key(Value::to_string);
            list
        };
        let (mut theirs, mut ours) = (recorded(send), ours(&done, &tables, server.take_log()));
        if client.is_engine() {
            theirs.arrived.iter_mut().for_each(remove_token);
            theirs.events.iter_mut().for_each(remove_hash);
        }
        if request == "at the same time" {
            answers_in_any_order(&mut theirs.events);
            answers_in_any_order(&mut ours.events);
        }
        theirs.arrived = sorted(theirs.arrived);
        ours.arrived = sorted(general(ours.arrived));
        let typed = general(
            ours.typed
                .into_iter()
                .map(|t| t.unwrap_or_default())
                .collect(),
        );
        events += theirs.events.len();
        let mut add =
            |part: &str, a: &[Value], b: Vec<Value>, same: &mut dyn FnMut(usize, usize)| {
                for (postman, ours) in differences(a, &general(b), same) {
                    found.push(
                        json!({ "send": request, "part": part, "postman": postman, "ours": ours }),
                    );
                }
            };
        add("events", &theirs.events, ours.events, &mut |i, j| {
            if let (Some(theirs), false) = (&theirs.typed[i], typed[j].is_null()) {
                assert_eq!(*theirs, typed[j], "types in a log entry of {request:?}");
            }
        });
        add("arrived", &theirs.arrived, ours.arrived, &mut |_, _| {});
        add(
            "environment",
            &theirs.environment,
            ours.environment,
            &mut |_, _| {},
        );
        add(
            "collection",
            &theirs.collection,
            ours.collection,
            &mut |_, _| {},
        );
        add("globals", &theirs.globals, ours.globals, &mut |_, _| {});
    }

    Compared {
        sends: sends.len(),
        events,
        differences: found,
    }
}

/// Known differences are in a file with a reason for each. A new one and one that is gone both
/// fail, and then the list as it is now is written to a file.
///
/// Some scripts show which of two timers or answers came first, and a busy computer mixes them
/// up now and then. What really differs does so each time.
pub async fn compare(name: &str, client: impl Fn() -> Client) {
    for attempt in 1..=3 {
        match compare_once(name, &client(), &EchoServer::start()).await {
            Ok(()) => return,
            Err(why) if attempt == 3 => panic!("{why}"),
            Err(why) => println!("attempt {attempt}: {why}"),
        }
    }
}

async fn compare_once(name: &str, client: &Client, server: &EchoServer) -> Result<(), String> {
    // Those of the scripts are the same for both. The engine can have more.
    let mut files = vec![format!("{name}.differences.json")];
    if client.is_engine() {
        files.push(format!("{name}.engine.differences.json"));
    }
    let mut known: Vec<Value> = Vec::new();
    for file in files.iter().map(|file| data(file)).filter(|f| f.exists()) {
        known.extend(serde_json::from_str::<Vec<Value>>(&read(&file)).unwrap());
    }
    let Compared {
        sends,
        events,
        differences: mut found,
    } = differences_of(&data(""), name, client, server).await;

    // The reasons of the differences that are still the same.
    let without_why = |known: &Value| {
        let mut known = known.clone();
        known.as_object_mut().unwrap().remove("why");
        known
    };
    let mut open: Vec<&Value> = known.iter().collect();
    let mut news = 0;
    for difference in &mut found {
        let at = open
            .iter()
            .position(|known| without_why(known) == *difference);
        let why = at.map_or(json!(""), |at| open.remove(at)["why"].clone());
        news += usize::from(why.as_str().is_none_or(str::is_empty));
        difference["why"] = why;
    }
    println!(
        "{name}: {sends} sends, {events} events, {} known differences",
        found.len() - news
    );
    if news > 0 || !open.is_empty() {
        for new in found.iter().filter(|difference| difference["why"] == "") {
            println!("new: {new}");
        }
        for gone in &open {
            println!("gone: {gone}");
        }
        let lines: Vec<String> = found.iter().map(|d| format!(" {d}")).collect();
        let now = Path::new(env!("CARGO_TARGET_TMPDIR")).join(files.last().unwrap());
        fs::write(&now, format!("[\n{}\n]\n", lines.join(",\n"))).unwrap();
        return Err(format!(
            "{news} new differences and {} that are gone; the list is now in {}",
            open.len(),
            now.display()
        ));
    }
    Ok(())
}
