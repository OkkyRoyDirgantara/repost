//! What the scripts of one send can do, from the first event to the last.
#![cfg(any(target_os = "macos", windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod script_common;

use api_scripts::Phase::{PostResponse, PreRequest};
use api_scripts::{
    Answer, LogLevel, LogValue, NextRequest, OwnerKind, ScriptEventKind, ScriptVariable, SentBody,
    SentHeader, SentRequest, VariableTable, VariableValue,
};
use script_common::{Bench, Outcome, event, path};
use serde_json::json;

fn variable(key: &str, json: &str) -> ScriptVariable {
    ScriptVariable {
        key: key.into(),
        value: VariableValue::from_json(json).unwrap(),
        enabled: true,
        secret: false,
        locked: false,
    }
}

fn table(rows: Vec<ScriptVariable>) -> VariableTable {
    VariableTable {
        id: "table-1".into(),
        name: "Table".into(),
        rows,
    }
}

/// One word for each event, with the name of the collection, folder or request.
fn steps(outcome: &Outcome) -> Vec<String> {
    let step = |event: &api_scripts::ScriptEvent| {
        let what = match &event.kind {
            ScriptEventKind::Started => "started".into(),
            ScriptEventKind::Log(entry) => format!("log {}", entry.text),
            ScriptEventKind::Notice(text) => format!("notice {text}"),
            ScriptEventKind::Test(test) => format!("test {}", test.name),
            ScriptEventKind::Error(error) => format!("error {error}"),
            ScriptEventKind::Variables(list) => format!("{} variables", list.len()),
            ScriptEventKind::RequestChanged => "request".into(),
            ScriptEventKind::Skipped => "skipped".into(),
            ScriptEventKind::NextRequest(next) => format!("{next:?}"),
            ScriptEventKind::Visualizer(_) => "visualizer".into(),
            ScriptEventKind::Finished { failed, .. } => format!("finished, failed: {failed}"),
            other => format!("{other:?}"),
        };
        format!(
            "{} {}: {what}",
            event.script.owner.name,
            event.script.phase.label()
        )
    };
    outcome.events.iter().map(step).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn scripts_run_from_outside_to_inside_in_one_process() {
    let log = |phase| {
        event(
            phase,
            "console.log(typeof shared, pm.info.eventName); shared = 1;",
        )
    };
    let pair = || json!([log(PreRequest), log(PostResponse)]);
    let mut disabled = event(PreRequest, "console.log('never')");
    disabled["disabled"] = json!(true);
    let scripts = path(&[
        (OwnerKind::Collection, "Collection", pair()),
        (
            OwnerKind::Folder,
            "Outer",
            json!([
                disabled,
                event(PreRequest, " \n\t"),
                event(PreRequest, "throw new Error('one')"),
                log(PreRequest)
            ]),
        ),
        (OwnerKind::Folder, "Inner", pair()),
        (OwnerKind::Request, "Request", pair()),
    ]);
    let outcome = Bench::new().run(scripts, Answer::Failed).await;
    let mut want = Vec::new();
    let mut run = |name: &str, phase: &str, inside: &[&str], failed: bool| {
        want.push(format!("{name} {phase}: started"));
        want.extend(inside.iter().map(|what| format!("{name} {phase}: {what}")));
        want.push(format!("{name} {phase}: finished, failed: {failed}"));
    };
    // A failed script does not stop the ones after it.
    run(
        "Collection",
        "Pre-request",
        &["log undefined prerequest"],
        false,
    );
    run("Outer", "Pre-request", &["error Error: one"], true);
    run("Outer", "Pre-request", &["log number prerequest"], false);
    run("Inner", "Pre-request", &["log number prerequest"], false);
    run("Request", "Pre-request", &["log number prerequest"], false);
    run("Collection", "Post-response", &["log number test"], false);
    run("Inner", "Post-response", &["log number test"], false);
    run("Request", "Post-response", &["log number test"], false);
    assert_eq!(steps(&outcome), want);
    assert_eq!((outcome.summary.errors, outcome.summary.failed), (1, 0));
    // Nothing is left for the next send.
    let next = Bench::new().pre("console.log(typeof shared)").await.fine();
    assert_eq!(next.logs(), ["undefined"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn events_arrive_in_the_order_of_the_script() {
    let code = "
        console.log('a');
        pm.test('one', () => {});
        console.warn('b');
        pm.environment.set('x', 1);
        pm.request.method = 'POST';
        setTimeout(() => { console.log('c'); pm.test('two', () => {}); pm.execution.setNextRequest('Other'); }, 5);
        throw new Error('middle');";
    let outcome = Bench::new().pre(code).await;
    let want = [
        "started",
        "log a",
        "test one",
        "log b",
        "error Error: middle",
        "log c",
        "test two",
        "1 variables",
        "request",
        "Named",
        "finished, failed: true",
    ];
    assert_eq!(
        steps(&outcome),
        want.map(|what| format!("Request Pre-request: {what}"))
    );
    assert_eq!(
        outcome.summary.next_request,
        Some(NextRequest::Named("Other".into()))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn log_entries_have_a_level_a_text_and_parts() {
    let code = "
        console.log('plain', 1, null, undefined, true);
        console.info({ a: [1, 'x'], m: new Map([[1, 'y']]) }, new Date(0));
        console.debug(NaN, 1e21, 5n, Symbol('s'), /r/g);
        console.warn('w'); console.error(new Error('e')); console.clear();
        console.log('x'.repeat(100000));";
    let outcome = Bench::new().pre(code).await.fine();
    let entries = outcome.find(|kind| match kind {
        ScriptEventKind::Log(entry) => Some(entry.clone()),
        _ => None,
    });
    let levels: Vec<LogLevel> = entries.iter().map(|entry| entry.level).collect();
    use LogLevel::{Clear, Debug, Error, Info, Log, Warn};
    assert_eq!(levels, [Log, Info, Debug, Warn, Error, Clear, Log]);
    assert_eq!(&*entries[0].text, "plain 1 null undefined true");
    assert!(!entries[0].can_unfold());
    assert_eq!(
        &*entries[1].text,
        r#"{a: [1, "x"], m: Map[[1, "y"]]} 1970-01-01T00:00:00.000Z"#
    );
    let text = |text: &str| LogValue::Text(text.into());
    let number = |text: &str| LogValue::Number(text.into());
    let map = LogValue::Map(vec![LogValue::List(vec![number("1"), text("y")])]);
    let parts = vec![
        ("a".into(), LogValue::List(vec![number("1"), text("x")])),
        ("m".into(), map),
    ];
    assert_eq!(
        entries[1].values(),
        [
            LogValue::Object(parts),
            LogValue::Date("1970-01-01T00:00:00.000Z".into())
        ]
    );
    assert_eq!(&*entries[2].text, "NaN 1e+21 5n Symbol(s) /r/g");
    assert_eq!(&*entries[5].text, "");
    assert!(entries[6].is_cut && entries[6].text.len() == api_scripts::LOG_TEXT_LIMIT);
    assert_eq!(entries[6].values(), [text(&"x".repeat(100_000))]);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_results_are_counted() {
    let code = "
        pm.test('fine', () => pm.response.to.have.status(200));
        pm.test('wrong', () => pm.expect(pm.response.json().a).to.eql([1]));
        pm.test('broken', () => { nothing(); });
        pm.test.skip('later', () => {});
        pm.test('waits', (done) => setTimeout(done, 5));
        pm.test('says so', (done) => setTimeout(() => done(new Error('late')), 5));
        pm.test('throws nothing special', () => { throw 'text'; });
        tests['old'] = true; tests['old and bad'] = false;";
    let outcome = Bench::new().test(code).await.fine();
    let mut tests = outcome.tests();
    tests.sort();
    assert_eq!(
        tests,
        [
            "failed broken: ReferenceError: nothing is not defined",
            "failed old and bad: AssertionError: expected false to be truthy",
            "failed says so: Error: late",
            "failed throws nothing special: Error: text",
            "failed wrong: AssertionError: expected [ 1, 2 ] to deeply equal [ 1 ]",
            "ok fine",
            "ok old",
            "ok waits",
            "skipped later",
        ]
    );
    let summary = &outcome.summary;
    assert_eq!(
        (
            summary.passed,
            summary.failed,
            summary.skipped,
            summary.errors
        ),
        (3, 5, 1, 0)
    );
    // Postman does not wait for the promise of a test: the test passes, the script has an error.
    let outcome = Bench::new()
        .test("pm.test('t', async () => { throw new Error('late'); });")
        .await;
    assert_eq!(
        (outcome.tests(), outcome.error()),
        (vec!["ok t".into()], "Error: late".into())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn errors_name_their_place_in_the_script() {
    let bench = Bench::new();
    let own_class = "\nclass Mine extends Error { constructor (m) { super(m); this.name = 'Mine'; } }\nthrow new Mine('m');";
    for (code, want, line, column) in [
        (
            "foo();",
            "ReferenceError: foo is not defined",
            Some(1),
            Some(1),
        ),
        (
            "\n\n  foo();",
            "ReferenceError: foo is not defined",
            Some(3),
            Some(3),
        ),
        (
            "\r\n\r\nfoo();",
            "ReferenceError: foo is not defined",
            Some(3),
            Some(1),
        ),
        (
            "function a() {\n  null.x;\n}\na();",
            "TypeError: cannot read property 'x' of null",
            Some(2),
            None,
        ),
        (
            "const x = 1;\npm.expect(1).to.equal(2);",
            "AssertionError: expected 1 to equal 2",
            Some(2),
            None,
        ),
        (
            "\nJSON.parse('{');",
            "JSONError: Unexpected end of input at 1:2",
            Some(2),
            None,
        ),
        (
            "setTimeout(() => {\n  foo();\n}, 1);",
            "ReferenceError: foo is not defined",
            Some(2),
            Some(3),
        ),
        (
            "\nPromise.reject(new Error('lost'));",
            "Error: lost",
            Some(2),
            None,
        ),
        (
            "\nawait Promise.reject(new Error('awaited'));",
            "Error: awaited",
            Some(2),
            None,
        ),
        (
            "\nthrow Object.assign(new Error('one'), { message: 'two' });",
            "Error: two",
            Some(2),
            None,
        ),
        (own_class, "Mine: m", Some(2), None),
        // Code that does not even start.
        (
            "let a = ;",
            "SyntaxError: unexpected token in expression: ';'",
            Some(1),
            None,
        ),
        (
            "console.log(1);\nlet b = 1;\nlet b = 2;",
            "SyntaxError: ",
            Some(3),
            None,
        ),
        ("console.log('x'\n\n", "SyntaxError: ", Some(3), None),
        ("if (true) {\n  foo();\n", "SyntaxError: ", Some(3), None),
        ("\n} }", "SyntaxError: ", Some(2), None),
        // The code of `eval` has lines of its own.
        (
            "const x = 1;\neval('\\n\\nlet a = ;');",
            "SyntaxError: ",
            Some(2),
            None,
        ),
        // Values that are no errors know no place.
        ("\nthrow 'text'", "Error: text", None, None),
        ("\nthrow { code: 5 }", "Error: {\"code\":5}", None, None),
        ("\nthrow [1, 2]", "Error: [1,2]", None, None),
        ("\nthrow Symbol('s')", "Error: Symbol(s)", None, None),
        ("\nthrow 5n", "Error: 5", None, None),
    ] {
        let outcome = bench.pre(code).await;
        let error = outcome
            .errors()
            .pop()
            .unwrap_or_else(|| panic!("no error: {code}"));
        assert!(error.to_string().starts_with(want), "{code}: {error}");
        assert_eq!(error.line, line, "{code}: {error}");
        if column.is_some() {
            assert_eq!(error.column, column, "{code}: {error}");
        }
        assert_eq!(outcome.summary.errors, 1, "{code}");
    }
    // As in Postman, these count as no error at all.
    for code in ["throw undefined", "throw null", "throw 0", "throw ''"] {
        assert_eq!(bench.pre(code).await.error(), "", "{code}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skipped_request_ends_everything() {
    let skip = "pm.environment.set('before', 1); pm.execution.skipRequest(); console.log('never'); pm.test('never', () => {});";
    let steps_of = |at: usize| {
        let step = |i: usize, name| {
            let code = if i == at { skip } else { "console.log('ran')" };
            (
                OwnerKind::Folder,
                name,
                json!([
                    event(PreRequest, code),
                    event(PostResponse, "console.log('never')")
                ]),
            )
        };
        path(&[step(0, "one"), step(1, "two"), step(2, "three")])
    };
    for at in 0..3 {
        let outcome = Bench::new().run(steps_of(at), Answer::Failed).await;
        assert!(outcome.ready.is_none(), "{at}");
        assert_eq!(outcome.logs(), vec!["ran"; at], "{at}");
        assert_eq!(outcome.error(), "");
        assert!(outcome.tests().is_empty());
        // What came before it counts.
        assert_eq!(outcome.changes(), ["environment before = 1"]);
        let last = steps(&outcome).split_off(3 * at);
        let kinds: Vec<&str> = last
            .iter()
            .map(|step| step.rsplit_once("request: ").unwrap().1)
            .collect();
        assert_eq!(
            kinds,
            [
                "started",
                "skipped",
                "1 variables",
                "finished, failed: false"
            ]
        );
    }
    // After the response there is nothing left to skip.
    let outcome = Bench::new()
        .test("pm.execution.skipRequest(); console.log('never')")
        .await;
    assert_eq!(
        outcome.error(),
        "TypeError: pm.execution.skipRequest is not a function"
    );
    assert!(outcome.logs().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_request() {
    let bench = Bench::new();
    let next = async |code: &str| bench.test(code).await.fine().summary.next_request;
    assert_eq!(
        next("pm.execution.setNextRequest('Login')").await,
        Some(NextRequest::Named("Login".into()))
    );
    assert_eq!(
        next("postman.setNextRequest('Old')").await,
        Some(NextRequest::Named("Old".into()))
    );
    assert_eq!(
        next("pm.execution.setNextRequest(null)").await,
        Some(NextRequest::Stop)
    );
    assert_eq!(next("console.log(1)").await, None);
    // The last script decides.
    let list = [
        (PreRequest, "pm.execution.setNextRequest('first')"),
        (PostResponse, "pm.execution.setNextRequest('second')"),
        (PostResponse, "1"),
    ];
    let outcome = bench.send(&list, Answer::Failed).await.fine();
    assert_eq!(
        outcome.summary.next_request,
        Some(NextRequest::Named("second".into()))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_visualizer() {
    let bench = Bench::new();
    let shown = async |code: &str| {
        let summary = bench.test(code).await.fine().summary;
        summary.visualizer.map(|v| (v.html.clone(), v.data.clone()))
    };
    let code = "pm.visualizer.set('<ul>{{#each rows}}<li>{{@index}} {{this}}</li>{{/each}}</ul>{{{raw}}}', { rows: ['a', '<b>'], raw: '<i>' });";
    let html = "<ul><li>0 a</li><li>1 &lt;b&gt;</li></ul><i>";
    assert_eq!(
        shown(code).await,
        Some((
            Ok(html.into()),
            r#"{"rows":["a","<b>"],"raw":"<i>"}"#.into()
        ))
    );
    // Functions do not arrive in the data, as in Postman.
    let code =
        "pm.visualizer.set('{{#if f}}yes{{else}}no{{/if}}', { f: () => 1, d: new Date(0) });";
    assert_eq!(
        shown(code).await,
        Some((
            Ok("no".into()),
            r#"{"d":"1970-01-01T00:00:00.000Z"}"#.into()
        ))
    );
    let (html, data) = shown("pm.visualizer.set('{{#each', { a: 1 })")
        .await
        .unwrap();
    assert!(html.unwrap_err().starts_with("Parse error on line 1"));
    assert_eq!(data, r#"{"a":1}"#);
    assert_eq!(
        shown("pm.visualizer.set('x', {}); pm.visualizer.clear();").await,
        None
    );
    // A template can't reach the engine through the prototype of a value.
    let code = "pm.visualizer.set('[{{constructor.constructor}}{{__proto__}}]', {});";
    assert_eq!(shown(code).await.unwrap().0, Ok("[]".into()));
    let list = [
        (PreRequest, "pm.visualizer.set('before', {})"),
        (PostResponse, "pm.visualizer.set('after', {})"),
        (PostResponse, "1"),
    ];
    let summary = bench.send(&list, Answer::Failed).await.fine().summary;
    assert_eq!(summary.visualizer.unwrap().html, Ok("after".into()));
}

#[tokio::test(flavor = "multi_thread")]
async fn variables_of_every_scope() {
    let mut bench = Bench::new();
    bench.scopes.environment = Some(table(vec![
        variable("name", r#""environment""#),
        variable("e", "[1]"),
    ]));
    bench.scopes.collection = Some(table(vec![
        variable("name", r#""collection""#),
        variable("c", r#"{"a":1}"#),
    ]));
    bench.scopes.globals = table(vec![variable("name", r#""globals""#), variable("g", "5")]);
    let list = [
        (PreRequest, "
            console.log(pm.variables.get('name'), pm.collectionVariables.get('name'), pm.globals.get('name'), pm.environment.name);
            pm.variables.set('name', 'local');
            pm.environment.set('e', { b: 2 });
            pm.collectionVariables.unset('c');
            pm.globals.set('token', 'abc', { secret: true });"),
        (PreRequest, "console.log(pm.variables.get('name'), pm.environment.get('e'), pm.variables.get('c'), pm.variables.replaceIn('{{name}}-{{g}}-{{token}}'))"),
        (PostResponse, "console.log(pm.variables.get('name')); pm.variables.unset('name'); pm.environment.set('e', 'last');"),
        (PostResponse, "console.log(pm.variables.get('name'))"),
    ];
    let outcome = bench.send(&list, Answer::Failed).await.fine();
    assert_eq!(
        outcome.logs(),
        [
            "environment collection globals Table",
            "local {b: 2} undefined local-5-••••",
            "local",
            "environment"
        ]
    );
    // One change for each variable, and none for those that last for this send only.
    assert_eq!(
        outcome.changes(),
        [
            r#"environment e = "last""#,
            "collection c unset",
            r#"globals token = "abc" secret: true"#
        ]
    );
    let vars = &outcome.ready.as_ref().unwrap().scopes;
    assert_eq!(
        (vars.local[0].key.as_str(), vars.local[0].value.as_str()),
        ("name", "local")
    );
    assert_eq!(outcome.ready.as_ref().unwrap().secrets, ["abc"]);
    let texts: Vec<&str> = vars
        .environment
        .iter()
        .map(|row| row.value.as_str())
        .collect();
    assert_eq!(texts, ["environment", "[object Object]"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_an_environment_its_changes_last_for_the_send() {
    let mut bench = Bench::new();
    bench.scopes.environment = None;
    let list = [
        (
            PreRequest,
            "pm.environment.set('x', 1); pm.globals.set('y', 2)",
        ),
        (
            PreRequest,
            "console.log(pm.environment.get('x'), pm.environment.name)",
        ),
    ];
    let outcome = bench.send(&list, Answer::Failed).await.fine();
    assert_eq!(outcome.logs(), ["1 undefined"]);
    assert_eq!(outcome.changes(), ["globals y = 2"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_script_keeps_the_changes_from_before() {
    let outcome = Bench::new()
        .pre("pm.environment.set('a', 1); throw new Error('x')")
        .await;
    assert_eq!(outcome.changes(), ["environment a = 1"]);
    // They are lost when the process has to be stopped, and the next script gets a new one.
    let mut bench = Bench::new();
    bench.limits.script = std::time::Duration::from_millis(300);
    let list = [
        (PreRequest, "pm.environment.set('first', 1)"),
        (PreRequest, "pm.environment.set('lost', 1); while (true);"),
        (
            PreRequest,
            "pm.environment.set('third', pm.environment.get('first'))",
        ),
    ];
    let outcome = bench.send(&list, Answer::Failed).await;
    assert_eq!(outcome.error(), "Error: sandbox not responding");
    assert_eq!(
        outcome.changes(),
        ["environment first = 1", "environment third = 1"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_of_the_request() {
    let mut bench = Bench::new();
    bench.item = json!({
        "name": "Request", "x-item": 1,
        "request": {
            "method": "GET", "x-request": 2,
            "url": { "raw": "http://main.test/:id/b?q=1", "protocol": "http", "host": ["main", "test"], "path": [":id", "b"],
                "query": [{ "key": "q", "value": "1", "x-row": 3 }], "variable": [{ "key": "id", "value": "7" }], "x-url": 4 },
            "header": [{ "key": "A", "value": "1", "x-row": 5 }, { "key": "Off", "value": "2", "disabled": true }],
            "body": { "mode": "raw", "raw": "old", "options": { "raw": { "language": "json" } }, "x-body": 6 },
        },
    }).to_string();
    // Reading changes nothing.
    let outcome = bench
        .pre("pm.request.url.toString(); pm.request.headers.get('A'); pm.request.toJSON();")
        .await
        .fine();
    assert!(
        !steps(&outcome).iter().any(|step| step.ends_with("request")),
        "{:?}",
        steps(&outcome)
    );
    assert_eq!(
        outcome.request(),
        serde_json::from_str::<serde_json::Value>(&bench.item).unwrap()["request"]
    );

    let list = [
        (
            PreRequest,
            "pm.request.headers.upsert({ key: 'A', value: '{{v}}' }); pm.request.headers.add({ key: 'B', value: 'b' }); pm.request.method = 'POST';",
        ),
        (
            PreRequest,
            "console.log(pm.request.method, pm.request.headers.get('B')); pm.request.addQueryParams('z=9'); pm.request.body.raw = 'new';",
        ),
    ];
    let outcome = bench.send(&list, Answer::Failed).await.fine();
    assert_eq!(outcome.logs(), ["POST b"]);
    let request = outcome.request();
    assert_eq!(
        (&request["method"], &request["x-request"]),
        (&json!("POST"), &json!(2))
    );
    assert_eq!(
        request["header"][0],
        json!({ "key": "A", "value": "{{v}}", "x-row": 5 })
    );
    assert_eq!(request["header"][1]["disabled"], json!(true));
    assert_eq!(request["header"][2]["key"], json!("B"));
    assert_eq!(request["url"]["query"][0]["x-row"], json!(3));
    assert_eq!(request["url"]["query"][1]["key"], json!("z"));
    assert_eq!(request["url"]["x-url"], json!(4));
    assert_eq!(
        (&request["body"]["raw"], &request["body"]["x-body"]),
        (&json!("new"), &json!(6))
    );
    assert_eq!(
        request["body"]["options"],
        json!({ "raw": { "language": "json" } })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn scripts_can_not_choose_files() {
    let mut bench = Bench::new();
    bench.item = json!({ "request": { "method": "POST", "url": "http://main.test/",
        "body": { "mode": "formdata", "formdata": [{ "key": "own", "type": "file", "src": "/chosen/by/user.txt" }] } } }).to_string();
    let warning = "uploading files from scripts is not allowed";
    let outcome = bench.pre("pm.request.body.formdata.add({ key: 'x', type: 'file', src: '/etc/passwd' }); pm.request.body.formdata.add({ key: 't', value: 'v', type: 'text' });").await.fine();
    assert_eq!(outcome.warnings(), [warning]);
    let rows = &outcome.request()["body"]["formdata"];
    assert_eq!(
        (
            rows[0]["src"].as_str(),
            rows[1]["key"].as_str(),
            rows.as_array().unwrap().len()
        ),
        (Some("/chosen/by/user.txt"), Some("t"), 2)
    );
    let outcome = bench
        .pre("pm.request.body = { mode: 'file', file: { src: '/etc/passwd' } };")
        .await
        .fine();
    assert_eq!(outcome.warnings(), [warning]);
    assert!(!outcome.request().to_string().contains("passwd"));
}

#[tokio::test(flavor = "multi_thread")]
async fn post_response_scripts_see_what_was_sent() {
    let mut bench = Bench::new();
    bench.item = json!({ "request": { "method": "POST", "url": "http://main.test/{{x}}", "header": [{ "key": "Own", "value": "{{x}}" }],
        "body": { "mode": "raw", "raw": "{{$guid}}" } } }).to_string();
    let header = |name: &str, value: &str, is_own| SentHeader {
        name: name.into(),
        value: value.into(),
        is_own,
    };
    bench.sent = SentRequest {
        method: "POST".into(),
        url: "http://main.test/filled".into(),
        headers: vec![
            header("Own", "filled", true),
            header("Accept", "*/*", false),
        ],
        body: SentBody::Text("the guid".into()),
    };
    let list = [
        (
            PostResponse,
            "console.log(pm.request.url.toString(), pm.request.headers.toObject(), pm.request.body.raw, pm.request.method); pm.request.method = 'PUT';",
        ),
        (PostResponse, "console.log(pm.request.method)"),
    ];
    let outcome = bench.send(&list, Answer::Failed).await.fine();
    assert_eq!(
        outcome.logs(),
        [
            r#"http://main.test/filled {own: "filled", accept: "*/*"} the guid POST"#,
            "PUT"
        ]
    );
    // It is too late to change the request itself.
    assert_eq!(outcome.request()["method"], json!("POST"));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_not_supported_says_so() {
    let bench = Bench::new();
    for (code, want) in [
        (
            "await pm.vault.get('x')",
            "Error: pm.vault is not supported yet",
        ),
        (
            "await pm.vault.set('x', 1)",
            "Error: pm.vault is not supported yet",
        ),
        (
            "await pm.execution.runRequest('id')",
            "Error: pm.execution.runRequest is not supported",
        ),
        (
            "await pm.datasets('id').executeQuery('x')",
            "Error: pm.datasets is not supported",
        ),
        ("pm.message.data", "Error: pm.message is not supported"),
        ("pm.mock.x = 1", "Error: pm.mock is not supported"),
        ("pm.state()", "Error: pm.state is not supported"),
        (
            "pm.require('npm:lodash@4')",
            "Error: pm.require is not supported",
        ),
        (
            "pm.require('@team/package')",
            "Error: pm.require is not supported",
        ),
    ] {
        assert_eq!(bench.test(code).await.error(), want, "{code}");
    }
    // A script that asks first finds nothing, as in Postman for an HTTP request.
    let code = "console.log(typeof pm.message, typeof pm.mock, typeof pm.state, pm.message ? 1 : 2, pm.message == null, Object.keys(pm).includes('mock'))";
    assert_eq!(
        bench.test(code).await.fine().logs(),
        ["undefined undefined undefined 2 true false"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn methods_without_locale_support_give_one_notice_each() {
    let code = "for (let i = 0; i < 3; i++) { new Date(0).toLocaleDateString('de'); (1.5).toLocaleString('de'); 'a'.localeCompare('b'); }";
    let outcome = Bench::new()
        .send(
            &[(PreRequest, code), (PreRequest, code), (PreRequest, "1")],
            Answer::Failed,
        )
        .await
        .fine();
    let text = |name: &str| {
        format!("{name}() has no locale support here, so its result can differ from Postman's")
    };
    let once = [
        "Date.toLocaleDateString",
        "Number.toLocaleString",
        "String.localeCompare",
    ]
    .map(text);
    assert_eq!(outcome.notices(), [once.clone(), once].concat());
}

#[tokio::test(flavor = "multi_thread")]
async fn secrets_are_hidden_in_everything_that_is_shown() {
    let mut bench = Bench::new();
    let mut secret = variable("password", r#""pa55word-1""#);
    secret.secret = true;
    bench.scopes.environment = Some(table(vec![secret]));
    let code = "
        const p = pm.environment.get('password');
        console.log(p, { p, [p]: [p] }); console.error('x' + p + 'x');
        pm.test('name ' + p, () => { throw new Error('message ' + p); });
        pm.environment.set('copy', p);
        pm.request.headers.add({ key: 'X', value: p });
        pm.execution.setNextRequest(p);
        pm.visualizer.set('{{#if}} ' + p + ' {{/', {});
        const e = new Error('thrown ' + p); e.name = 'E' + p; throw e;";
    let outcome = bench.pre(code).await;
    assert_eq!(
        outcome.logs(),
        [r#"•••• {p: "••••", ••••: ["••••"]}"#, "x••••x"]
    );
    assert_eq!(outcome.tests(), ["failed name ••••: Error: message ••••"]);
    assert_eq!(outcome.error(), "E••••: thrown ••••");
    let failed = outcome.summary.visualizer.as_ref().unwrap();
    let failed = failed.html.as_ref().unwrap_err();
    assert!(
        failed.contains("••••") && !failed.contains("pa55word"),
        "{failed}"
    );
    // The script works with the real value.
    assert_eq!(outcome.changes(), [r#"environment copy = "pa55word-1""#]);
    assert_eq!(outcome.request()["header"][0]["value"], json!("pa55word-1"));
    for event in &outcome.events {
        assert!(!format!("{event:?}").contains("pa55word"), "{event:?}");
    }
    assert!(!format!("{:?}{:?}", outcome.ready, outcome.summary).contains("pa55word"));
}

#[tokio::test(flavor = "multi_thread")]
async fn stored_secrets_of_the_auth_block() {
    let mut bench = Bench::new();
    let secrets = [("id-1".to_owned(), "t0ken-value".to_owned())].into();
    bench.backend = std::sync::Arc::new(script_common::backend::TestBackend {
        secrets,
        ..Default::default()
    });
    let marker = json!({ "$secret": "id-1" });
    bench.item = json!({ "request": { "method": "GET", "url": "http://main.test/", "auth": { "type": "bearer", "bearer": [{ "key": "token", "value": marker, "type": "string" }] } } }).to_string();
    let read = "console.log(pm.request.auth.bearer.get('token') === 't0ken-value', pm.request.auth.bearer.get('token'));";
    let outcome = bench.pre(read).await.fine();
    assert_eq!(outcome.logs(), ["true ••••"]);
    assert_eq!(outcome.ready.as_ref().unwrap().secrets, ["t0ken-value"]);
    // A change of another part of the block leaves the marker in its place.
    let code = "pm.request.auth.bearer.add({ key: 'extra', value: 'x', type: 'string' });";
    let request = bench.pre(code).await.fine().request();
    assert_eq!(request["auth"]["bearer"][0]["value"], marker);
    assert_eq!(request["auth"]["bearer"][1]["key"], json!("extra"));
}
