//! JSONPath against the compliance suite of RFC 9535, and what the suite does not ask.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::Cell;

use api_core::json::{self, Value};
use api_formats::jsonpath::{JsonPath, SelectError};
use proptest::prelude::*;

fn found(path: &str, document: &Value) -> Vec<String> {
    let path = JsonPath::parse(path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let values = path.select(document, &|| false).unwrap();
    values.into_iter().map(json::to_string).collect()
}

fn find(path: &str, document: &str) -> Vec<String> {
    found(path, &json::parse(document).unwrap())
}

/// The message, and the part of the text that it is about.
fn problem(path: &str) -> (String, &str) {
    match JsonPath::parse(path) {
        Ok(_) => panic!("{path} was read"),
        Err(error) => (error.message, &path[error.at]),
    }
}

/// Spaces in the brackets of `@[ 0 ] == 1`. The RFC allows them in every other place, and what is
/// meant is clear, so they are read here too.
const ALSO_READ: [&str; 2] = [
    "whitespace, filter, space inside a singular index segment is invalid",
    "whitespace, filter, space inside a singular name segment is invalid",
];

#[test]
fn the_compliance_suite_passes() {
    let suite = json::parse(include_str!("jsonpath-cts/cts.json")).unwrap();
    let tests = suite.get("tests").and_then(Value::as_array).unwrap();
    assert_eq!(tests.len(), 753);
    let mut wrong = Vec::new();
    for test in tests {
        let text = |key: &str| test.get(key).and_then(Value::as_str).unwrap();
        let (name, selector) = (text("name"), text("selector"));
        if test.get("invalid_selector").is_some() {
            if JsonPath::parse(selector).is_ok() != ALSO_READ.contains(&name) {
                wrong.push(format!("{name}: {selector} is judged differently"));
            }
            continue;
        }
        let path = match JsonPath::parse(selector) {
            Ok(path) => path,
            Err(error) => {
                wrong.push(format!("{name}: {selector}: {error}"));
                continue;
            }
        };
        let document = test.get("document").unwrap();
        let values = path.select(document, &|| false).unwrap();
        let values = Value::Array(values.into_iter().cloned().collect());
        // Where the order of members is open, there are several right answers.
        let right = match test.get("results") {
            Some(results) => results.as_array().unwrap().contains(&values),
            None => test.get("result") == Some(&values),
        };
        if !right {
            wrong.push(format!("{name}: {selector}: {}", json::to_string(&values)));
        }
    }
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn numbers_keep_their_text_and_are_compared_exactly() {
    let document = r#"[{"id": 9007199254740993, "n": 1.0}, {"id": 9007199254740992, "n": 1E0}]"#;
    assert_eq!(
        find("$[?@.id == 9007199254740993].id", document),
        ["9007199254740993"]
    );
    assert_eq!(find("$[?@.n == 1].n", document), ["1.0", "1E0"]);
    assert_eq!(
        find("$[?@.id > 9007199254740992].id", document),
        ["9007199254740993"]
    );
}

#[test]
fn a_mistake_is_told_with_its_place() {
    let cases = [
        ("store.book", "A path starts with $", "s"),
        ("$.", "Expected a name or * after the dot at the end", ""),
        (
            "$.a.[0]",
            "Expected a name or * after the dot, found [",
            "[",
        ),
        (
            "$.first-name",
            "Unexpected -. A name with such a character needs ['…']",
            "-",
        ),
        (
            "$[book]",
            "Expected a name in quotes, a number, * or ?, found b",
            "b",
        ),
        ("$['book]", "The quoted text has no end", "'book]"),
        ("$[0", "Expected ] or a comma at the end", ""),
        ("$[01]", "Not a whole number", "01"),
        ("$[?@.a = 1]", "Expected ] or a comma, found =", "="),
        (
            "$[?@.a == abc]",
            "Text needs quotes, and a path starts with @ or $",
            "abc",
        ),
        (
            "$[?@.* == 1]",
            "This can find several values. Use one name or number at each step",
            "@.*",
        ),
        (
            "$[?length(@.a)]",
            "Compare this with something, for example == 1",
            "length(@.a)",
        ),
        (
            "$[?size(@) > 1]",
            "Unknown function. There are length, count, value, match and search",
            "size",
        ),
        ("$[?match(@.a)]", "match() takes 2 values", "match(@.a)"),
        (
            "$[?count(1) > 1]",
            "count() takes a path, for example @.items",
            "1",
        ),
        (
            "$[?match(@.a, '(')]",
            "The regular expression is not valid",
            "'('",
        ),
        (
            "$[?match(@.a, 'b') == true]",
            "This is true or false already, and can't be compared",
            "match(@.a, 'b')",
        ),
        ("$.é.", "Expected a name or * after the dot at the end", ""),
    ];
    for (path, message, part) in cases {
        assert_eq!(problem(path), (message.to_owned(), part), "{path}");
    }
    let deep = format!("$[?{}@.a{}]", "(".repeat(100), ")".repeat(100));
    assert_eq!(problem(&deep).0, "Too many brackets inside each other");
}

#[test]
fn more_than_the_rfc_asks_of_a_regular_expression() {
    let document = r#"["a1", "b", "A2"]"#;
    assert_eq!(find(r"$[?match(@, '[a-z]\\d')]", document), [r#""a1""#]);
    assert_eq!(
        find(r"$[?search(@, '(?i)a')]", document),
        [r#""a1""#, r#""A2""#]
    );
    // These are ordinary characters in a class.
    assert_eq!(
        find("$[?match(@, '[a&&b~~]+')]", r#"["a&&b", "~", "c"]"#),
        [r#""a&&b""#, r#""~""#]
    );
}

#[test]
fn a_search_can_be_stopped() {
    let row = format!("[{}]", vec!["1"; 1_000].join(","));
    let document = json::parse(&format!("[{}]", vec![row; 200].join(","))).unwrap();
    // Every value is compared with all the others.
    let path = JsonPath::parse("$..[?count($..*) > 1]").unwrap();
    let asked = Cell::new(0);
    let stop = || {
        asked.set(asked.get() + 1);
        asked.get() > 10
    };
    assert_eq!(path.select(&document, &stop), Err(SelectError::Stopped));
    assert_eq!(asked.get(), 11);
}

#[test]
fn a_search_does_not_grow_without_an_end() {
    let document = json::parse(&format!("[{}]", vec!["1"; 2_000].join(","))).unwrap();
    let all = vec!["*"; 3_000].join(",");
    let path = JsonPath::parse(&format!("$[{all}]")).unwrap();
    assert_eq!(path.select(&document, &|| false), Err(SelectError::TooMany));
}

#[test]
fn the_deepest_document_is_no_problem() {
    let depth = json::DEFAULT_MAX_DEPTH - 1;
    let document = format!("{}1{}", "[".repeat(depth), "]".repeat(depth));
    assert_eq!(find("$..[?@ == 1]", &document), ["1"]);
    assert_eq!(find("$[?@ == $[0]]", &document).len(), 1);
}

proptest! {
    #[test]
    fn no_text_makes_it_panic(text in "\\$[\\[\\].*?@'\"a-c0-2:, ()=<>!&|\\\\u-]{0,30}") {
        if let Err(error) = JsonPath::parse(&text) {
            // The place can be shown.
            prop_assert!(text.get(error.at).is_some());
        } else {
            let document = json::parse(r#"{"a": [0, 1, {"b": "a"}], "b": {"c": 2}}"#).unwrap();
            let path = JsonPath::parse(&text).unwrap();
            let _ = path.select(&document, &|| false);
        }
    }

    /// A slice finds what the same slice finds in a list that is built step by step.
    #[test]
    fn slices_are_like_those_of_python(len in 0_i64..8, start in -10_i64..10, end in -10_i64..10, step in -4_i64..5) {
        let items: Vec<String> = (0..len).map(|n| n.to_string()).collect();
        let document = format!("[{}]", items.join(","));
        let clamp = |at: i64, low: i64, high: i64| (if at < 0 { at + len } else { at }).clamp(low, high);
        let mut wanted = Vec::new();
        if step != 0 {
            let (low, high) = if step > 0 { (0, len) } else { (-1, len - 1) };
            let (mut at, end) = (clamp(start, low, high), clamp(end, low, high));
            while if step > 0 { at < end } else { at > end } {
                wanted.push(at.to_string());
                at += step;
            }
        }
        prop_assert_eq!(find(&format!("$[{start}:{end}:{step}]"), &document), wanted);
    }
}
