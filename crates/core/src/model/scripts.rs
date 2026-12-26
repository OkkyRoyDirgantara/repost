//! The scripts in the document of a collection, folder or request. What is read here is what the
//! script runner runs (`api_scripts::scripts_of` asks [`script_of`]), so a review of scripts shows all of them.

use std::fmt;

use super::Item;
use crate::json::{self, Object, Value};

/// When a script runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScriptWhen {
    PreRequest,
    PostResponse,
}

impl ScriptWhen {
    pub const ALL: [Self; 2] = [Self::PreRequest, Self::PostResponse];

    /// Its name in the document.
    fn listen(self) -> &'static str {
        match self {
            Self::PreRequest => "prerequest",
            Self::PostResponse => "test",
        }
    }
}

/// A script that is switched on and has content.
#[derive(Clone, PartialEq, Eq)]
pub struct ScriptDoc {
    pub when: ScriptWhen,
    pub text: String,
}

/// Without the text, which can hold a token.
impl fmt::Debug for ScriptDoc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ScriptDoc({:?}, {} bytes)", self.when, self.text.len())
    }
}

/// The scripts of the item itself, in the order of the document. Those of items inside are not
/// among them.
pub fn scripts_of(item: &Value) -> impl Iterator<Item = ScriptDoc> {
    let events = item.get("event").and_then(Value::as_array);
    events.into_iter().flatten().filter_map(script_of)
}

/// The script of one member of `event`, if it runs.
pub fn script_of(event: &Value) -> Option<ScriptDoc> {
    if event.get("disabled").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let listen = event.get("listen").and_then(Value::as_str)?;
    let when = ScriptWhen::ALL
        .into_iter()
        .find(|when| when.listen() == listen)?;
    let text = text_of(event.get("script")?)?;
    (!text.trim().is_empty()).then_some(ScriptDoc { when, text })
}

/// `script` is an object with `exec`, or directly what `exec` can be: lines, or one text.
fn text_of(script: &Value) -> Option<String> {
    let exec = match script {
        // Postman does not run a script that names a file.
        Value::Object(script) if script.get("src").is_some() => return None,
        Value::Object(script) => script.get("exec")?,
        other => other,
    };
    match exec {
        Value::String(text) => Some(text.to_string_lossy().replace("\r\n", "\n")),
        Value::Array(lines) => {
            let line = |line: &Value| match line {
                Value::String(text) => text.to_string_lossy().into_owned(),
                Value::Null => String::new(),
                other => json::to_string(other),
            };
            Some(lines.iter().map(line).collect::<Vec<_>>().join("\n"))
        }
        _ => None,
    }
}

/// A script of this kind that an editor can show: switched on, and written in the document.
fn is_editable(event: &Value, when: ScriptWhen) -> bool {
    let is_kind = event.get("listen").and_then(Value::as_str) == Some(when.listen());
    let is_off = event.get("disabled").and_then(Value::as_bool) == Some(true);
    let is_elsewhere = event.get("script").is_some_and(|s| s.get("src").is_some());
    is_kind && !is_off && !is_elsewhere
}

/// Puts the text where the document has it: as lines or as one text, as it was before.
fn put_text(event: &mut Object, text: &str) {
    let lines = |text: &str| Value::Array(text.split('\n').map(Value::string).collect());
    match event.get_mut("script") {
        Some(Value::Object(script)) => {
            let value = match script.get("exec") {
                Some(Value::String(_)) => Value::string(text),
                _ => lines(text),
            };
            script.set("exec", value);
        }
        Some(script @ Value::String(_)) => *script = Value::string(text),
        Some(script @ Value::Array(_)) => *script = lines(text),
        _ => {
            let mut script = Object::new();
            script.set("type", Value::string("text/javascript"));
            script.set("exec", lines(text));
            event.set("script", Value::Object(script));
        }
    }
}

/// True for an event that says nothing but what [`Item::set_script`] writes itself.
fn is_plain(event: &Value) -> bool {
    let only = |object: &Object, names: &[&str]| {
        let mut keys = object.iter().map(|(key, _)| key.as_str());
        keys.all(|key| key.is_some_and(|key| names.contains(&key)))
    };
    let script = event.get("script").and_then(Value::as_object);
    event
        .as_object()
        .is_some_and(|event| only(event, &["listen", "script"]))
        && script.is_none_or(|script| only(script, &["type", "exec"]))
}

impl Item {
    /// The script of this kind as an editor shows it. Several of them, which only an import
    /// can bring, follow each other, so that nothing that runs stays unseen.
    pub fn script(&self, when: ScriptWhen) -> String {
        let events = self.members().get("event").and_then(Value::as_array);
        let texts = events
            .into_iter()
            .flatten()
            .filter(|event| is_editable(event, when))
            .filter_map(script_of);
        texts
            .map(|script| script.text)
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    pub fn has_script(&self, when: ScriptWhen) -> bool {
        !self.script(when).trim().is_empty()
    }

    /// Replaces what [`Item::script`] shows. Scripts that are switched off, and what else the
    /// document says about a script, stay as they are.
    pub fn set_script(&mut self, when: ScriptWhen, text: &str) {
        if self.script(when) == text {
            return;
        }
        let members = self.members_mut();
        if members.get("event").and_then(Value::as_array).is_none() {
            members.set("event", Value::Array(Vec::new()));
        }
        let Some(events) = members.get_mut("event").and_then(Value::as_array_mut) else {
            return;
        };
        // One script holds the whole text from now on.
        let mut is_first = true;
        events.retain(|event| !is_editable(event, when) || std::mem::replace(&mut is_first, false));
        let place = events.iter().position(|event| is_editable(event, when));
        match place {
            Some(place) if text.is_empty() && is_plain(&events[place]) => {
                events.remove(place);
            }
            Some(place) => {
                if let Some(event) = events[place].as_object_mut() {
                    put_text(event, text);
                }
            }
            None if text.is_empty() => {}
            None => {
                let mut event = Object::new();
                event.set("listen", Value::string(when.listen()));
                put_text(&mut event, text);
                events.push(Value::Object(event));
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn item(text: &str) -> Item {
        Item::parse(text).unwrap()
    }

    #[test]
    fn a_new_script_is_written_as_postman_writes_it() {
        let plain = r#"{"name":"A","request":{},"event":[]}"#;
        let mut doc = item(plain);
        assert_eq!(doc.script(ScriptWhen::PostResponse), "");
        doc.set_script(ScriptWhen::PostResponse, "one\n  two");
        assert_eq!(
            doc.to_json(),
            r#"{"name":"A","request":{},"event":[{"listen":"test","script":{"type":"text/javascript","exec":["one","  two"]}}]}"#
        );
        assert_eq!(doc.script(ScriptWhen::PostResponse), "one\n  two");
        assert!(!doc.has_script(ScriptWhen::PreRequest));
        doc.set_script(ScriptWhen::PostResponse, "");
        assert_eq!(doc.to_json(), plain);
    }

    #[test]
    fn a_script_keeps_its_form_and_what_else_it_says() {
        for (before, after) in [
            (
                r#"{"event":[{"listen":"test","script":{"id":"s","exec":"a","packages":{}},"x":1}]}"#,
                r#"{"event":[{"listen":"test","script":{"id":"s","exec":"b\nc","packages":{}},"x":1}]}"#,
            ),
            (
                r#"{"event":[{"listen":"test","script":"a"}]}"#,
                r#"{"event":[{"listen":"test","script":"b\nc"}]}"#,
            ),
            (
                r#"{"event":[{"listen":"test","script":["a"]}]}"#,
                r#"{"event":[{"listen":"test","script":["b","c"]}]}"#,
            ),
        ] {
            let mut doc = item(before);
            assert_eq!(doc.script(ScriptWhen::PostResponse), "a");
            doc.set_script(ScriptWhen::PostResponse, "a");
            assert_eq!(doc.to_json(), before);
            doc.set_script(ScriptWhen::PostResponse, "b\nc");
            assert_eq!(doc.to_json(), after);
            doc.set_script(ScriptWhen::PostResponse, "a");
            assert_eq!(doc.to_json(), before);
        }
        let mut named = item(r#"{"event":[{"listen":"test","script":{"id":"s","exec":["a"]}}]}"#);
        named.set_script(ScriptWhen::PostResponse, "");
        assert_eq!(
            named.to_json(),
            r#"{"event":[{"listen":"test","script":{"id":"s","exec":[""]}}]}"#
        );
    }

    #[test]
    fn several_scripts_become_one_and_one_that_is_off_stays() {
        let mut doc = item(
            r#"{"event":[{"listen":"test","disabled":true,"script":{"exec":["off"]}},{"listen":"test","script":{"exec":["a"]}},{"listen":"prerequest","script":{"exec":["p"]}},{"listen":"test","script":{"exec":["b"]}},{"listen":"test","script":{"src":"x.js"}}]}"#,
        );
        assert_eq!(doc.script(ScriptWhen::PostResponse), "a\n\nb");
        assert_eq!(doc.script(ScriptWhen::PreRequest), "p");
        doc.set_script(ScriptWhen::PostResponse, "c");
        assert_eq!(
            doc.to_json(),
            r#"{"event":[{"listen":"test","disabled":true,"script":{"exec":["off"]}},{"listen":"test","script":{"exec":["c"]}},{"listen":"prerequest","script":{"exec":["p"]}},{"listen":"test","script":{"src":"x.js"}}]}"#
        );
    }

    #[test]
    fn an_event_member_of_another_form_does_not_stop_the_editor() {
        let mut doc = item(r#"{"event":{"listen":"test"}}"#);
        assert_eq!(doc.script(ScriptWhen::PostResponse), "");
        doc.set_script(ScriptWhen::PostResponse, "a");
        assert_eq!(doc.script(ScriptWhen::PostResponse), "a");
        let mut half = item(r#"{"event":[5,null,{"listen":"test"}]}"#);
        half.set_script(ScriptWhen::PostResponse, "a");
        assert_eq!(half.script(ScriptWhen::PostResponse), "a");
    }

    /// The same forms as in the tests of `api_scripts::source`.
    #[test]
    fn reads_every_form_that_the_runner_runs() {
        let doc = json::parse(
            r#"{"event": [
                {"listen": "test", "script": {"id": "s1", "exec": ["a", "b", null, 5]}},
                {"listen": "test", "script": {"exec": "x\r\ny"}},
                {"listen": "prerequest", "script": "direct"},
                {"listen": "prerequest", "script": ["one", "two"]},
                {"listen": "test", "disabled": true, "script": {"exec": ["off"]}},
                {"listen": "test", "script": {"exec": [" ", ""]}},
                {"listen": "test", "script": {"src": "a.js", "exec": ["not run by Postman"]}},
                {"listen": "test"}, {"listen": "other", "script": "x"}, {"script": "x"}, 5, null
            ]}"#,
        )
        .unwrap();
        let found: Vec<_> = scripts_of(&doc)
            .map(|script| (script.when, script.text))
            .collect();
        let expected = [
            (ScriptWhen::PostResponse, "a\nb\n\n5"),
            (ScriptWhen::PostResponse, "x\ny"),
            (ScriptWhen::PreRequest, "direct"),
            (ScriptWhen::PreRequest, "one\ntwo"),
        ];
        assert_eq!(
            found,
            expected
                .map(|(when, text)| (when, text.to_owned()))
                .to_vec()
        );
        for none in [
            "{}",
            "[]",
            r#"{"event": {"listen": "test", "script": "x"}}"#,
        ] {
            assert_eq!(scripts_of(&json::parse(none).unwrap()).count(), 0, "{none}");
        }
        let shown = format!("{:?}", scripts_of(&doc).next().unwrap());
        assert_eq!(shown, "ScriptDoc(PostResponse, 6 bytes)");
    }
}
