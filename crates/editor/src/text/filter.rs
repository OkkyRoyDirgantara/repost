//! The part of a JSON body that a JSONPath finds, as a text of its own (FR-RES-05).

use std::io::Write;

use api_core::json;
use api_formats::jsonpath::{JsonPath, SelectError};
use api_formats::pretty::Language;

use super::body::{Body, ViewOptions, format_text};
use super::document::Document;
use super::sink::Sink;
use super::{Cancel, JobError};

/// Bodies up to this size can be filtered. The tree of the JSON takes several times as much.
pub const MAX_FILTERED: u64 = 20 * 1024 * 1024;

/// Result of [`filter`].
#[derive(Debug)]
pub struct Filtered {
    /// What was found, as one list.
    pub document: Document,
    pub found: usize,
}

/// Why there is no result. Never holds text of the body.
#[derive(Debug)]
pub enum FilterError {
    TooLarge,
    NotJson(json::ParseError),
    TooMany,
    Job(JobError),
}

impl From<JobError> for FilterError {
    fn from(error: JobError) -> Self {
        Self::Job(error)
    }
}

impl From<std::io::Error> for FilterError {
    fn from(error: std::io::Error) -> Self {
        Self::Job(error.into())
    }
}

impl std::fmt::Display for FilterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge => f.write_str("Only responses up to 20 MB can be filtered"),
            Self::NotJson(error) => write!(f, "The response is not valid JSON: {error}"),
            Self::TooMany => f.write_str("This finds too many values"),
            Self::Job(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for FilterError {}

/// Finds the values of `path` in a body. Run this on a worker thread.
pub fn filter(
    body: &Body,
    path: &JsonPath,
    options: &ViewOptions,
    cancel: &Cancel,
) -> Result<Filtered, FilterError> {
    let check = || match cancel.is_cancelled() {
        true => Err(FilterError::Job(JobError::Cancelled)),
        false => Ok(()),
    };
    check()?;
    if body.len() > MAX_FILTERED {
        return Err(FilterError::TooLarge);
    }
    let text = body.text(options, cancel)?;
    let bytes = text.read(0..text.len())?;
    let root = json::parse(&String::from_utf8_lossy(&bytes)).map_err(FilterError::NotJson)?;
    drop(bytes);
    check()?;
    let values = path
        .select(&root, &|| cancel.is_cancelled())
        .map_err(|error| match error {
            SelectError::Stopped => FilterError::Job(JobError::Cancelled),
            SelectError::TooMany => FilterError::TooMany,
        })?;
    let found = values.len();
    // On one line first: only the formatter knows the folds and the lines.
    let mut sink = Sink::new(options.memory_limit, &options.temp_dir);
    sink.write_all(b"[")?;
    for (index, value) in values.into_iter().enumerate() {
        check()?;
        if index > 0 {
            sink.write_all(b",")?;
        }
        sink.write_all(json::to_string(value).as_bytes())?;
        // A value can be found again inside another one, many times.
        if sink.written() > options.max_output {
            return Err(FilterError::Job(JobError::TooLarge));
        }
    }
    sink.write_all(b"]")?;
    drop(root);
    let text = sink.finish()?;
    Ok(Filtered {
        document: format_text(&text, Language::Json, options, cancel)?,
        found,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::text::Source;

    fn run(text: &[u8], path: &str) -> Result<(String, usize), String> {
        let body = Body::new(
            Source::from_bytes(text),
            Some("application/json; charset=utf-8"),
        );
        let options = ViewOptions {
            indent: 2,
            max_output: 1_000,
            ..ViewOptions::new(std::env::temp_dir())
        };
        let path = JsonPath::parse(path).unwrap();
        filter(&body, &path, &options, &Cancel::new())
            .map(|done| (done.document.text(0..done.document.len()), done.found))
            .map_err(|error| error.to_string())
    }

    #[test]
    fn what_is_found_is_a_formatted_list() {
        let text = br#"{"items": [{"id": 1.0, "n": "a"}, {"id": 12345678901234567890}]}"#;
        assert_eq!(
            run(text, "$.items[*].id"),
            Ok(("[\n  1.0,\n  12345678901234567890\n]".to_owned(), 2))
        );
        assert_eq!(run(text, "$.items[5]"), Ok(("[]".to_owned(), 0)));
        // A mark at the start is not a part of the JSON.
        assert_eq!(run(b"\xef\xbb\xbf[1]", "$[0]").unwrap().1, 1);
    }

    #[test]
    fn a_reason_is_given_when_nothing_can_be_found() {
        let broken = run(b"{\"token\": hunter2}", "$.token").unwrap_err();
        assert_eq!(
            broken,
            "The response is not valid JSON: Unexpected 'h' at line 1, column 11"
        );
        // Every level contains all the levels below it.
        let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
        assert_eq!(
            run(deep.as_bytes(), "$..*").unwrap_err(),
            "The formatted text is too large"
        );
    }

    #[test]
    fn the_limits_hold() {
        let options = ViewOptions::new(std::env::temp_dir());
        let path = JsonPath::parse("$").unwrap();
        let large = Body::new(
            Source::from_vec(vec![b' '; usize::try_from(MAX_FILTERED).unwrap() + 1]),
            Some("application/json"),
        );
        let result = filter(&large, &path, &options, &Cancel::new());
        assert!(matches!(result, Err(FilterError::TooLarge)));
        let cancel = Cancel::new();
        cancel.cancel();
        let small = Body::new(Source::from_bytes(b"[]"), Some("application/json"));
        let result = filter(&small, &path, &options, &cancel);
        assert!(matches!(result, Err(FilterError::Job(JobError::Cancelled))));
    }

    /// `cargo test --release -p api-editor --lib -- --ignored --nocapture the_time_of_20_mb`
    #[test]
    #[ignore = "a measurement"]
    fn the_time_of_20_mb() {
        let mut text = String::from("{\"items\": [");
        let mut id = 0;
        while text.len() < usize::try_from(MAX_FILTERED).unwrap() - 200 {
            if id > 0 {
                text.push(',');
            }
            text.push_str(&format!(
                r#"{{"id": {id}, "name": "Item {id}", "price": {}.5, "tags": ["a", "b"], "in": {{"stock": {}}}}}"#,
                id % 900,
                id % 7 == 0,
            ));
            id += 1;
        }
        text.push_str("]}");
        let body = Body::new(
            Source::from_vec(text.into_bytes()),
            Some("application/json"),
        );
        println!("{} bytes, {id} items", body.len());
        let options = ViewOptions::new(std::env::temp_dir());
        for path in [
            "$.items[5].name",
            "$.items[*].name",
            "$.items[?@.price > 800 && @.in.stock == true]",
            "$..name",
            "$.items[?search(@.name, '99$')].id",
            "$",
        ] {
            let read = JsonPath::parse(path).unwrap();
            let start = std::time::Instant::now();
            let done = filter(&body, &read, &options, &Cancel::new()).unwrap();
            println!("{path}: {} in {:?}", done.found, start.elapsed());
        }
    }
}
