//! Reads what the sandbox sends while a script runs. The process may be in the hands of the
//! script, so nothing here is trusted: every value is read into a fixed type, every size is
//! counted while it is read, and a message is never turned into a tree as a whole.

use crate::backend::StoreCall;
use crate::event::{
    ErrorKind, LogLevel, NextRequest, ScriptError, TEST_NAME_LIMIT, TestOutcome, TestResult,
    Visualizer, cut,
};
use crate::limits::Limits;
use crate::scopes::{Mutation, Mutations, VariableAction, VariableValue};
use api_core::json::{self, ParseOptions, Value};
use api_script_proto::flatted::{Budget, Doc, FlattedError, Node};

/// Longer messages of errors are cut. The Console shows no more of one entry either.
const MESSAGE_LIMIT: usize = 64 << 10;
/// Ids that are sent back as they came: numbers or short texts.
const ID_LIMIT: usize = 64;
/// Values in the changed request. As a tree each takes about 40 bytes.
const REQUEST_VALUES: usize = 500_000;
/// Values in one request of `pm.sendRequest`, of which ten can be there at once, or in the
/// arguments of one cookie call.
const CALL_VALUES: usize = 100_000;
const DEPTH: usize = 200;

/// The JSON text of the id of a waiting callback.
pub(crate) type CallId = String;

pub(crate) enum Message {
    Tests(Vec<TestResult>),
    Error(ScriptError),
    /// `pm.execution.skipRequest()`.
    Skip,
    /// `pm.sendRequest`, with the request as JSON. Many can wait, and a text is smaller than a
    /// tree.
    Request(CallId, String),
    Cookies(CallId, StoreCall),
    /// Something that only gets an error as answer: the event to answer with, the id, the error
    /// as JSON.
    NotSupported(&'static str, CallId, &'static str),
    Result(Box<Done>),
    /// Nothing that matters here.
    Other,
}

/// The end of a script.
#[derive(Default)]
pub(crate) struct Done {
    /// The error with which the script ended. It was reported before, as a message of its own.
    pub failure: Option<ScriptError>,
    pub changes: Mutations,
    /// The parts of the request that are different now, see `request::Draft::apply`.
    pub request: Option<Value>,
    pub next_request: Option<NextRequest>,
    pub visualizer: Option<Visualizer>,
}

/// Why the process is stopped after a message.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// It is not in the form of the sandbox.
    Broken,
    TooDeep,
    Results,
    Changes,
    ChangeBytes,
    Requests,
    StoreCalls,
    Bytes,
}

impl Refused {
    /// The text for the user (UI specification section 7.1).
    pub fn text(&self, limits: &Limits) -> String {
        let more = |n: usize, what: &str| format!("more than {n} {what} in one script");
        match self {
            Self::Broken => "the script process ended".into(),
            Self::TooDeep => format!("a value has more than {DEPTH} levels"),
            Self::Results => more(limits.tests, "test results"),
            Self::Changes => more(limits.variable_changes, "variables changed"),
            Self::ChangeBytes => {
                let mb = limits.variable_bytes >> 20;
                format!("variable changes above {mb} MB in one script")
            }
            Self::Requests => more(limits.requests, "requests"),
            Self::StoreCalls => more(limits.store_calls, "cookie or vault calls"),
            Self::Bytes => more(limits.other_bytes >> 20, "MB of results and requests"),
        }
    }
}

impl From<FlattedError> for Refused {
    fn from(error: FlattedError) -> Self {
        match error {
            FlattedError::TooBig => Self::Bytes,
            FlattedError::TooDeep => Self::TooDeep,
            FlattedError::Syntax(_) | FlattedError::BadIndex | FlattedError::BadType => {
                Self::Broken
            }
        }
    }
}

type Result<T> = std::result::Result<T, Refused>;

/// What the scripts of one send may still use.
#[derive(Clone, Debug)]
pub(crate) struct Room {
    pub log_entries: usize,
    pub log_bytes: usize,
    /// Test results and errors.
    pub results: usize,
    pub changes: usize,
    pub change_bytes: usize,
    pub requests: usize,
    pub store_calls: usize,
    /// Bytes of all other messages. What a message holds is counted when it is more than the
    /// message itself, because a text can be sent once and used many times.
    pub bytes: usize,
    /// The part of the current message that was counted with it.
    covered: usize,
}

impl Room {
    pub fn new(limits: &Limits) -> Self {
        Self {
            log_entries: limits.log_entries,
            log_bytes: limits.log_bytes,
            results: limits.tests,
            changes: limits.variable_changes,
            change_bytes: limits.variable_bytes,
            requests: limits.requests,
            store_calls: limits.store_calls,
            bytes: limits.other_bytes,
            covered: 0,
        }
    }

    /// Whether another log entry of this size fits.
    pub fn log(&mut self, bytes: usize) -> bool {
        let entries = self.log_entries.checked_sub(1);
        let bytes = self.log_bytes.checked_sub(bytes);
        let (Some(entries), Some(bytes)) = (entries, bytes) else {
            return false;
        };
        (self.log_entries, self.log_bytes) = (entries, bytes);
        true
    }

    fn message(&mut self, bytes: usize) -> Result<()> {
        self.covered = 0;
        self.keep(bytes)?;
        self.covered = bytes;
        Ok(())
    }

    /// The largest text that still fits.
    fn left(&self) -> usize {
        self.bytes.saturating_add(self.covered)
    }

    fn keep(&mut self, bytes: usize) -> Result<()> {
        let covered = bytes.min(self.covered);
        self.covered -= covered;
        take(&mut self.bytes, bytes - covered, Refused::Bytes)
    }
}

fn take(from: &mut usize, amount: usize, otherwise: Refused) -> Result<()> {
    *from = from.checked_sub(amount).ok_or(otherwise)?;
    Ok(())
}

fn text(node: Node<'_>, limit: usize) -> String {
    let text = match node {
        Node::Text(text) => {
            // Decoding all of a long text to keep its start would be wasted.
            if text.len() > limit.saturating_mul(6) {
                return cut(text.start(limit), limit.saturating_sub(4));
            }
            text.decode().into_owned()
        }
        Node::Number(number) => number.to_owned(),
        Node::Bool(on) => on.to_string(),
        Node::Null => String::new(),
        Node::List(_) | Node::Object(_) => "[object]".into(),
    };
    cut(text, limit)
}

fn id(node: Node<'_>) -> Result<CallId> {
    match node {
        Node::Text(_) | Node::Number(_) => node.json(ID_LIMIT).map_err(|_| Refused::Broken),
        _ => Err(Refused::Broken),
    }
}

/// The JSON text of a value, if it fits.
fn json_text(node: Node<'_>, values: usize, room: &mut Room) -> Result<String> {
    let text = node.json_values(room.left(), values)?;
    room.keep(text.len())?;
    Ok(text)
}

pub(crate) fn tree(text: &str) -> Option<Value> {
    let options = ParseOptions {
        max_depth: DEPTH,
        ..ParseOptions::default()
    };
    json::parse_with(text, options).ok()
}

/// A line or a column. They start at 1.
fn position(node: Node<'_>) -> Option<u32> {
    match node {
        Node::Number(text) => text.parse().ok().filter(|n| *n > 0),
        _ => None,
    }
}

/// Name and message. `place` is where in the script it happened: line and column.
fn error(error: Node<'_>, place: Node<'_>) -> Result<ScriptError> {
    let (name, message) = match error {
        Node::Object(error) => {
            let name = text(error.get("name")?, 256);
            (name, text(error.get("message")?, MESSAGE_LIMIT))
        }
        // `throw 'text'`: the sandbox passes the value on.
        other => ("Error".to_owned(), text(other, MESSAGE_LIMIT)),
    };
    Ok(ScriptError {
        kind: ErrorKind::Script,
        name,
        message,
        line: position(place.get("line")?),
        column: position(place.get("column")?),
    })
}

fn tests(list: Node<'_>, room: &mut Room) -> Result<Vec<TestResult>> {
    let mut out = Vec::new();
    for test in list.list()?.items() {
        take(&mut room.results, 1, Refused::Results)?;
        let test = test?;
        let failure = test.get("error")?;
        let name = text(test.get("name")?, TEST_NAME_LIMIT);
        room.keep(name.len())?;
        let outcome = if test.get("skipped")?.is_true() {
            TestOutcome::Skipped
        } else if test.get("passed")?.is_true() && failure.is_null() {
            TestOutcome::Passed
        } else {
            let failure = error(failure, Node::Null)?;
            room.keep(failure.name.len() + failure.message.len())?;
            TestOutcome::Failed {
                error: failure.name,
                message: failure.message,
            }
        };
        out.push(TestResult { name, outcome });
    }
    Ok(out)
}

/// The changes of one scope: a serialised `MutationTracker` of the SDK. Entries that were merged
/// come first, then the rest in order.
fn mutations(tracker: Node<'_>, room: &mut Room) -> Result<Vec<Mutation>> {
    let mut out = Vec::new();
    let mut add = |entry: Node<'_>| -> Result<()> {
        // `[key]` removes, `[key, value]` and `[key, value, {secret}]` set. A script can put
        // other things into the list of the sandbox.
        let Node::List(entry) = entry else {
            return Ok(());
        };
        let mut parts = [Node::Null; 3];
        let mut len = 0;
        for part in entry.items() {
            // Another kind of change, for a newer version of the SDK.
            let Some(place) = parts.get_mut(len) else {
                return Ok(());
            };
            *place = part?;
            len += 1;
        }
        let [key, value, meta] = parts;
        let key = match key {
            Node::Text(key) => key.decode().into_owned(),
            Node::Number(key) => key.to_owned(),
            _ => return Ok(()),
        };
        take(&mut room.changes, 1, Refused::Changes)?;
        take(&mut room.change_bytes, key.len(), Refused::ChangeBytes)?;
        let action = if len < 2 {
            VariableAction::Unset
        } else {
            let json = match value.json(room.change_bytes) {
                Err(FlattedError::TooBig) => return Err(Refused::ChangeBytes),
                other => other?,
            };
            room.change_bytes -= json.len();
            VariableAction::Set {
                value: VariableValue::trusted_json(json),
                secret: match meta.get("secret")? {
                    Node::Bool(on) => Some(on),
                    _ => None,
                },
            }
        };
        out.push(Mutation {
            key: key.into(),
            action,
        });
        Ok(())
    };
    if let Node::Object(compacted) = tracker.get("compacted")? {
        for member in compacted.members() {
            add(member?.1)?;
        }
    }
    if let Node::List(stream) = tracker.get("stream")? {
        for entry in stream.items() {
            add(entry?)?;
        }
    }
    Ok(out)
}

fn result(failure: Node<'_>, execution: Node<'_>, room: &mut Room) -> Result<Done> {
    let mut changes = |scope: &str| -> Result<Vec<Mutation>> {
        mutations(execution.get(scope)?.get("mutations")?, room)
    };
    let changes = Mutations {
        local: changes("_variables")?,
        environment: changes("environment")?,
        collection: changes("collectionVariables")?,
        globals: changes("globals")?,
    };
    let request = match execution.get("request")? {
        Node::Object(request) => {
            let text = json_text(Node::Object(request), REQUEST_VALUES, room)?;
            // Written by our own reader, so only the depth can be wrong.
            Some(tree(&text).ok_or(Refused::TooDeep)?)
        }
        _ => None,
    };
    let returned = execution.get("return")?;
    let next_request = match returned.get("nextRequest")? {
        // Left out when the script did not call it. `null` is written as such.
        Node::Null if !has(returned, "nextRequest")? => None,
        Node::Null => Some(NextRequest::Stop),
        name => Some(NextRequest::Named(text(name, TEST_NAME_LIMIT))),
    };
    let shown = returned.get("visualizer")?;
    let visualizer = if let Node::Object(_) = shown {
        let html = match shown.get("html")? {
            Node::Text(html) => {
                room.keep(html.len())?;
                Ok(html.decode().into_owned())
            }
            _ => Err(text(shown.get("error")?, MESSAGE_LIMIT)),
        };
        let data = json_text(shown.get("data")?, usize::MAX, room)?;
        Some(Visualizer { html, data })
    } else {
        None
    };
    Ok(Done {
        failure: match failure {
            Node::Null => None,
            failure => Some(error(failure, Node::Null)?),
        },
        changes,
        request,
        next_request,
        visualizer,
    })
}

fn has(node: Node<'_>, name: &str) -> Result<bool> {
    let Node::Object(object) = node else {
        return Ok(false);
    };
    for member in object.members() {
        if member?.0.decode() == name {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Reads one event. `run` is the id of the running script: what belongs to another one, or to
/// none, does not matter.
pub(crate) fn read(payload: &[u8], run: &str, room: &mut Room) -> Result<Message> {
    room.message(payload.len())?;
    let doc = Doc::scan(payload, Budget::default())?;
    let args = doc.root()?.list()?;
    let mut items = args.items();
    let mut next = || items.next().unwrap_or(Ok(Node::Null));
    let name = match next()? {
        Node::Text(name) if name.len() <= 256 => name.decode(),
        _ => return Err(Refused::Broken),
    };
    let Some(name) = name
        .strip_suffix(run)
        .and_then(|name| name.strip_suffix('.'))
    else {
        return Ok(Message::Other);
    };
    let mut not_supported = |event: &'static str, call: Node<'_>, error: &'static str| {
        take(&mut room.store_calls, 1, Refused::StoreCalls)?;
        Ok(Message::NotSupported(event, id(call)?, error))
    };
    let vault = r#""pm.vault is not supported yet""#;
    let datasets = r#""pm.datasets is not supported""#;
    let run_request = r#"{"name":"Error","message":"pm.execution.runRequest is not supported"}"#;
    match name {
        "execution.assertion" => {
            let _cursor = next()?;
            Ok(Message::Tests(tests(next()?, room)?))
        }
        "execution.error" => {
            take(&mut room.results, 1, Refused::Results)?;
            let _cursor = next()?;
            let failure = next()?;
            Ok(Message::Error(error(failure, next()?)?))
        }
        "execution.skipRequest" => Ok(Message::Skip),
        "execution.request" => {
            take(&mut room.requests, 1, Refused::Requests)?;
            let (_cursor, _run, call) = (next()?, next()?, id(next()?)?);
            Ok(Message::Request(
                call,
                json_text(next()?, CALL_VALUES, room)?,
            ))
        }
        "execution.cookies" => {
            take(&mut room.store_calls, 1, Refused::StoreCalls)?;
            let (call, _action) = (id(next()?)?, next()?);
            let method = text(next()?, 256);
            let args = json_text(next()?, CALL_VALUES, room)?;
            Ok(Message::Cookies(call, StoreCall { method, args }))
        }
        "execution.vault" => not_supported("execution.vault", next()?, vault),
        "execution.datasets" => not_supported("execution.datasets", next()?, datasets),
        "execution.datasets.stream" => {
            not_supported("execution.datasets.stream", next()?, datasets)
        }
        "execution.run_collection_request" => {
            let (_cursor, _run) = (next()?, next()?);
            let event = "execution.run_collection_request_response";
            not_supported(event, next()?, run_request)
        }
        "execution.result" => {
            let failure = next()?;
            Ok(Message::Result(Box::new(result(failure, next()?, room)?)))
        }
        _ => Ok(Message::Other),
    }
}

/// Reads one log entry: its level and the arguments in the text form of teleport-javascript.
/// `None` when it is not one.
pub(crate) fn read_log(payload: &[u8]) -> Option<(LogLevel, String)> {
    let budget = Budget {
        depth: 4,
        entries: 64,
        nodes: 64,
        bytes: 8 << 20,
    };
    let doc = Doc::scan(payload, budget).ok()?;
    let args = doc.root().ok()?.list().ok()?;
    let mut items = args.items().skip(2);
    let level = match items.next()?.ok()?.text()?.decode().as_ref() {
        "log" => LogLevel::Log,
        "info" => LogLevel::Info,
        "debug" => LogLevel::Debug,
        "warn" => LogLevel::Warn,
        "error" => LogLevel::Error,
        "clear" => LogLevel::Clear,
        _ => return None,
    };
    let text = items.next()?.ok()?.text()?.decode().into_owned();
    Some((level, text))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use api_script_proto::flatted;
    use serde_json::json;

    fn room() -> Room {
        Room::new(&Limits {
            tests: 3,
            variable_changes: 5,
            variable_bytes: 100,
            requests: 2,
            store_calls: 2,
            other_bytes: 1000,
            ..Limits::default()
        })
    }

    fn read(message: serde_json::Value) -> Result<Message> {
        super::read(
            flatted::stringify(&message).as_bytes(),
            "run-1",
            &mut room(),
        )
    }

    fn done(execution: serde_json::Value) -> Result<Box<Done>> {
        match read(json!(["execution.result.run-1", null, execution]))? {
            Message::Result(done) => Ok(done),
            _ => panic!(),
        }
    }

    #[test]
    fn results_of_tests() {
        let list = json!([
            { "name": "a", "index": 0, "passed": true, "skipped": false, "error": null },
            { "name": "b", "index": 1, "passed": false, "error": { "type": "Error", "name": "AssertionError", "message": "m" } },
            { "name": "c", "index": 2, "passed": true, "skipped": true, "error": null },
        ]);
        let Ok(Message::Tests(tests)) = read(json!(["execution.assertion.run-1", {}, list])) else {
            panic!()
        };
        let failed = TestOutcome::Failed {
            error: "AssertionError".into(),
            message: "m".into(),
        };
        let outcomes: Vec<_> = tests.into_iter().map(|t| t.outcome).collect();
        assert!(outcomes == [TestOutcome::Passed, failed, TestOutcome::Skipped]);
        let many = json!([
            "execution.assertion.run-1",
            {},
            vec![json!({ "passed": true }); 4]
        ]);
        assert_eq!(read(many).err(), Some(Refused::Results));
    }

    #[test]
    fn one_text_that_is_used_many_times_counts_many_times() {
        let test = json!({ "name": "n".repeat(300), "passed": true });
        let test = |n: usize| json!(["execution.assertion.run-1", {}, vec![test.clone(); n]]);
        assert!(flatted::stringify(&test(3)).len() < 500);
        assert!(read(test(3)).is_ok());
        let mut room = room();
        let message = flatted::stringify(&test(1));
        let mut read = || super::read(message.as_bytes(), "run-1", &mut room).err();
        // The size of the message, not twice of it.
        assert_eq!((read(), read(), read()), (None, None, Some(Refused::Bytes)));
        // Lists of lists of the same text.
        let bomb = r#"[["1",null,"2"],"execution.result.run-1",{"globals":"3"},{"mutations":"4"},{"stream":"5"},["6"],["7","8"],"k",["9","9","9","9"],["10","10","10","10"],["11","11","11","11"],"0123456789"]"#;
        let refused = super::read(bomb.as_bytes(), "run-1", &mut super::tests::room()).err();
        assert_eq!(refused, Some(Refused::ChangeBytes));
    }

    /// A few megabytes that would keep the application busy for minutes.
    #[test]
    fn one_large_object_that_is_used_many_times_costs_little_time() {
        let members: Vec<String> = (0..300_000).map(|i| format!("\"k{i}\":1")).collect();
        let tests = vec!["\"3\""; 9_000].join(",");
        let message = format!(
            r#"[["1",null,"2"],"execution.assertion.run-1",[{tests}],{{{}}}]"#,
            members.join(",")
        );
        let start = std::time::Instant::now();
        let mut room = Room::new(&Limits::default());
        let refused = super::read(message.as_bytes(), "run-1", &mut room).err();
        assert_eq!(refused, Some(Refused::Bytes));
        let time = start.elapsed();
        assert!(time < std::time::Duration::from_secs(3), "{time:?}");
    }

    #[test]
    fn errors_with_a_place() {
        let read = |failure: serde_json::Value, place: serde_json::Value| {
            let message = flatted::stringify(&json!(["execution.error.run-1", {}, failure, place]));
            let mut room = Room::new(&Limits::default());
            match super::read(message.as_bytes(), "run-1", &mut room) {
                Ok(Message::Error(error)) => error,
                _ => panic!(),
            }
        };
        let place = json!({ "line": 3, "column": 7 });
        let error = read(json!({ "name": "TypeError", "message": "x" }), place);
        let found = (error.to_string(), error.line, error.column);
        assert_eq!(found, ("TypeError: x".into(), Some(3), Some(7)));
        let error = read(json!("thrown text"), json!(null));
        assert_eq!(
            (error.to_string().as_str(), error.line),
            ("Error: thrown text", None)
        );
        let error = read(
            json!({ "message": "y".repeat(900_000) }),
            json!({ "line": -1 }),
        );
        assert!(error.message.len() <= MESSAGE_LIMIT + 4 && error.line.is_none());
    }

    #[test]
    fn events_of_others_are_left_out() {
        for name in [
            "execution.error",
            "execution.error.run-2",
            "execution.console",
            "run-1",
            "error",
        ] {
            assert!(
                matches!(read(json!([name, 1, 2])), Ok(Message::Other)),
                "{name}"
            );
        }
        for broken in [
            json!([5]),
            json!({}),
            json!(["execution.request.run-1", {}, "x", {}, {}]),
        ] {
            assert_eq!(
                read(broken.clone()).err(),
                Some(Refused::Broken),
                "{broken}"
            );
        }
        assert!(matches!(read(json!(["execution.vault.run-1", "id", 1])),
            Ok(Message::NotSupported("execution.vault", id, _)) if id == "\"id\""));
    }

    #[test]
    fn changes_of_variables() {
        let done = done(json!({
            "environment": { "mutations": { "autoCompact": true, "compacted": {
                "a": ["a", { "x": [1, null] }], "b": ["b"], "s": ["s", "v", { "secret": true, "type": "secret" }] },
                "stream": [["a", "later"], [5, 1], [null, 1], ["x", 1, {}, 4], "text", 5, { "0": "x" }, []] } },
            "_variables": {},
            "return": { "async": false, "nextRequest": null },
        }))
        .unwrap();
        let list: Vec<_> = done.changes.environment.iter().map(|m| &*m.key).collect();
        assert_eq!(list, ["a", "b", "s", "a", "5"]);
        let set = |json: &str, secret| VariableAction::Set {
            value: VariableValue::from_json(json).unwrap(),
            secret,
        };
        assert_eq!(
            done.changes.environment[0].action,
            set(r#"{"x":[1,null]}"#, None)
        );
        assert_eq!(done.changes.environment[1].action, VariableAction::Unset);
        assert_eq!(done.changes.environment[2].action, set("\"v\"", Some(true)));
        assert_eq!(done.next_request, Some(NextRequest::Stop));
        assert!(done.request.is_none() && done.visualizer.is_none() && done.failure.is_none());
    }

    #[test]
    fn changes_have_limits() {
        let many = |scope: &str, n: usize, text: &str| {
            let list: Vec<_> = (0..n).map(|i| json!([i.to_string(), text])).collect();
            (scope.to_owned(), json!({ "mutations": { "stream": list } }))
        };
        let run =
            |scopes: Vec<(String, serde_json::Value)>| done(scopes.into_iter().collect()).err();
        assert_eq!(run(vec![many("globals", 5, "")]), None);
        // All scopes count together.
        let both = vec![many("globals", 3, ""), many("environment", 3, "")];
        assert_eq!(run(both), Some(Refused::Changes));
        assert_eq!(
            run(vec![many("globals", 2, &"x".repeat(60))]),
            Some(Refused::ChangeBytes)
        );
        assert_eq!(run(vec![many("globals", 1, &"x".repeat(97))]), None);
        assert_eq!(
            run(vec![many("globals", 1, &"x".repeat(98))]),
            Some(Refused::ChangeBytes)
        );
    }

    #[test]
    fn requests_and_visualizer_have_limits() {
        let request = |body: String| json!(["execution.request.run-1", {}, "run-1", 7, { "url": "u", "body": body }]);
        assert!(matches!(read(request("x".into())), Ok(Message::Request(id, _)) if id == "7"));
        assert_eq!(read(request("x".repeat(1000))).err(), Some(Refused::Bytes));
        let mut room = room();
        let mut again = || {
            let message = flatted::stringify(&request("x".into()));
            super::read(message.as_bytes(), "run-1", &mut room).err()
        };
        assert_eq!(
            (again(), again(), again()),
            (None, None, Some(Refused::Requests))
        );
        let shown = |html: String, data: serde_json::Value| {
            done(json!({ "return": { "visualizer": { "html": html, "data": data } } }))
        };
        let fine = shown("<b>".into(), json!([1])).unwrap().visualizer.unwrap();
        assert_eq!(
            (fine.html.as_deref(), fine.data.as_str()),
            (Ok("<b>"), "[1]")
        );
        assert_eq!(
            shown("x".repeat(1001), json!(1)).err(),
            Some(Refused::Bytes)
        );
        assert_eq!(
            shown("x".into(), json!(vec!["x".repeat(200); 9])).err(),
            Some(Refused::Bytes)
        );
        let failed =
            done(json!({ "return": { "visualizer": { "error": "Parse error" } } })).unwrap();
        assert_eq!(failed.visualizer.unwrap().html, Err("Parse error".into()));
        // Few bytes, many values.
        let list = "1,".repeat(CALL_VALUES);
        let wide = format!(r#"[["1",null,null,1,"2"],"execution.request.run-1",[{list}1]]"#);
        let mut room = Room::new(&Limits::default());
        let refused = super::read(wide.as_bytes(), "run-1", &mut room).err();
        assert_eq!(refused, Some(Refused::Bytes));
        let mut deep = json!(1);
        for _ in 0..=DEPTH {
            deep = json!([deep]);
        }
        let message = json!(["execution.result.run-1", null, { "return": { "visualizer": { "data": deep } } }]);
        let refused =
            super::read(flatted::stringify(&message).as_bytes(), "run-1", &mut room).err();
        assert_eq!(refused, Some(Refused::TooDeep));
    }

    #[test]
    fn log_entries() {
        let entry = |level: &str| {
            flatted::stringify(&json!(["execution.console", {}, level, "[[\"1\"],\"x\"]"]))
        };
        let (level, text) = read_log(entry("warn").as_bytes()).unwrap();
        assert_eq!((level, text.as_str()), (LogLevel::Warn, "[[\"1\"],\"x\"]"));
        for broken in [entry("trace").as_bytes(), b"[1]", b"[[1,2,3]]", b""] {
            assert!(read_log(broken).is_none());
        }
        let mut room = Room::new(&Limits {
            log_entries: 2,
            log_bytes: 10,
            ..Limits::default()
        });
        assert!(room.log(4) && !room.log(7) && room.log(6) && !room.log(0));
    }
}
