//! Reader for teleport-javascript 1.0.0, which carries the arguments of `console.log`.
//!
//! It is Flatted plus one extra last entry: a list of tagged texts for values that JSON cannot
//! hold. A reference `_3` points at the third tag.

use crate::flatted::{Budget, Doc, FlattedError, List, Node, Object, Scalar, Text};
use std::borrow::Cow;
use std::fmt;

type Result<T> = std::result::Result<T, FlattedError>;

/// One value that a script wrote to the Console.
#[derive(Clone, PartialEq)]
pub enum LogValue {
    Undefined,
    Null,
    Bool(bool),
    /// As text, so that `NaN` and `Infinity` survive.
    Number(String),
    BigInt(String),
    Symbol(String),
    Text(String),
    /// In ISO form.
    Date(String),
    RegExp(String),
    /// `Buffer` and typed arrays: the name of the type, and the elements as in JSON.
    Bytes(&'static str, String),
    List(Vec<LogValue>),
    Object(Vec<(String, LogValue)>),
    /// Each entry is a list of key and value.
    Map(Vec<LogValue>),
    Set(Vec<LogValue>),
    /// A reference back to a parent.
    Circular,
}

/// The kind only: the values belong to a script.
impl fmt::Debug for LogValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Undefined => f.write_str("undefined"),
            Self::Null => f.write_str("null"),
            Self::Bool(_) => f.write_str("bool"),
            Self::Number(_) => f.write_str("number"),
            Self::BigInt(_) => f.write_str("bigint"),
            Self::Symbol(_) => f.write_str("symbol"),
            Self::Text(_) => f.write_str("text"),
            Self::Date(_) => f.write_str("date"),
            Self::RegExp(_) => f.write_str("regexp"),
            Self::Bytes(kind, _) => f.write_str(kind),
            Self::List(items) => write!(f, "list({})", items.len()),
            Self::Object(members) => write!(f, "object({})", members.len()),
            Self::Map(items) => write!(f, "map({})", items.len()),
            Self::Set(items) => write!(f, "set({})", items.len()),
            Self::Circular => f.write_str("circular"),
        }
    }
}

impl LogValue {
    /// Changes every text that came from the script, also names and numbers.
    pub fn map_texts(&mut self, change: &dyn Fn(&str) -> String) {
        match self {
            Self::Undefined | Self::Null | Self::Bool(_) | Self::Circular => {}
            Self::Number(text)
            | Self::BigInt(text)
            | Self::Symbol(text)
            | Self::Text(text)
            | Self::Date(text)
            | Self::RegExp(text)
            | Self::Bytes(_, text) => *text = change(text),
            Self::List(items) | Self::Map(items) | Self::Set(items) => {
                for item in items {
                    item.map_texts(change);
                }
            }
            Self::Object(members) => {
                for (key, value) in members {
                    *key = change(key);
                    value.map_texts(change);
                }
            }
        }
    }
}

/// The arguments of one call as a tree.
pub fn values(text: &str, budget: Budget) -> Result<Vec<LogValue>> {
    let reader = Reader::new(text, budget)?;
    let LogValue::List(args) = reader.build(reader.root()?, &mut Vec::new())? else {
        return Err(FlattedError::BadType);
    };
    Ok(args)
}

/// The arguments of one call as one line of a console.
pub struct Shown {
    pub text: String,
    /// The text goes on.
    pub is_cut: bool,
    /// At least one argument has parts of its own, so there is something to unfold.
    pub has_parts: bool,
}

/// Separates the arguments by spaces, and puts only texts inside of other values in quotes.
/// Stops soon after `limit` bytes.
pub fn display(text: &str, budget: Budget, limit: usize) -> Result<Shown> {
    let reader = Reader::new(text, budget)?;
    let View::List(args) = reader.root()? else {
        return Err(FlattedError::BadType);
    };
    let mut out = String::new();
    let mut open = vec![args.entry()];
    let mut has_parts = false;
    for (i, arg) in args.scalars().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        match reader.view(arg?)? {
            View::Text(text) => push_cut(&mut out, &text, limit),
            view => {
                has_parts |= matches!(
                    view,
                    View::List(_) | View::Object(_) | View::Map(_) | View::Set(_) | View::Bytes(..)
                );
                reader.show(view, &mut out, limit, &mut open)?;
            }
        }
        if out.len() > limit {
            break;
        }
    }
    Ok(Shown {
        is_cut: out.len() > limit,
        text: out,
        has_parts,
    })
}

/// A value whose parts are not read yet.
enum View<'d> {
    Undefined,
    Null,
    Bool(bool),
    Number(Cow<'d, str>),
    BigInt(String),
    Symbol(String),
    Text(Cow<'d, str>),
    Date(String),
    RegExp(String),
    Bytes(&'static str, String),
    List(List<'d>),
    Object(Object<'d>),
    /// The text of a complete document of its own.
    Map(String),
    Set(String),
}

struct Reader<'a> {
    doc: Doc<'a>,
    has_tags: bool,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str, budget: Budget) -> Result<Self> {
        let doc = Doc::scan(text.as_bytes(), budget)?;
        let last = doc.last_entry();
        let has_tags = last > 0 && matches!(doc.node(last)?, Node::List(_));
        Ok(Self { doc, has_tags })
    }

    fn root(&self) -> Result<View<'_>> {
        Ok(match self.doc.node(0)? {
            // A lone `_0` at the root is a tagged value, not a text.
            Node::Text(text) if self.has_tags && text.decode() == "_0" => self.tagged(0)?,
            node => plain(node),
        })
    }

    fn view<'d>(&'d self, scalar: Scalar<'d>) -> Result<View<'d>> {
        let Scalar::Text(reference) = scalar else {
            self.doc.charge(1, 0)?;
            return Ok(match scalar {
                Scalar::Bool(b) => View::Bool(b),
                Scalar::Number(n) => View::Number(n.into()),
                _ => View::Null,
            });
        };
        match reference.decode().strip_prefix('_') {
            Some(tag) => self.tagged(tag.parse().map_err(|_| FlattedError::BadIndex)?),
            None => Ok(plain(self.doc.node(reference.index()?)?)),
        }
    }

    fn tagged(&self, index: usize) -> Result<View<'_>> {
        let Node::List(tags) = self.doc.node(self.doc.last_entry())? else {
            return Err(FlattedError::BadIndex);
        };
        if !self.has_tags {
            return Err(FlattedError::BadIndex);
        }
        // The steps to the tag are work too, or a long list of tags would take for ever.
        self.doc.charge(1 + index / 64, 0)?;
        let Some(Ok(Scalar::Text(text))) = tags.scalars().nth(index) else {
            return Err(FlattedError::BadIndex);
        };
        self.doc.charge(1, text.len())?;
        let text: Text<'_> = text;
        let text = text.decode();
        let mut chars = text.chars();
        let tag = chars.next().ok_or(FlattedError::BadIndex)?;
        let rest = chars.as_str().to_owned();
        Ok(match tag {
            'u' => View::Undefined,
            'n' => View::Number(rest.into()),
            'b' => View::BigInt(rest),
            's' => View::Symbol(rest),
            'D' => View::Date(rest),
            'R' => View::RegExp(rest),
            'M' => View::Map(rest),
            'S' => View::Set(rest),
            'B' => View::Bytes("Buffer", rest),
            'H' => View::Bytes("Int8Array", rest),
            'I' => View::Bytes("Uint8Array", rest),
            'J' => View::Bytes("Uint8ClampedArray", rest),
            'P' => View::Bytes("Int16Array", rest),
            'Q' => View::Bytes("Uint16Array", rest),
            'F' => View::Bytes("Int32Array", rest),
            'G' => View::Bytes("Uint32Array", rest),
            'K' => View::Bytes("Float32Array", rest),
            'L' => View::Bytes("Float64Array", rest),
            _ => return Err(FlattedError::BadIndex),
        })
    }

    /// Whether to go into an entry: not when it is one of its own parents.
    fn enter(&self, entry: usize, open: &mut Vec<usize>) -> Result<bool> {
        if open.len() >= self.doc.depth() {
            return Err(FlattedError::TooDeep);
        }
        let is_new = !open.contains(&entry);
        if is_new {
            open.push(entry);
        }
        Ok(is_new)
    }

    /// `Map` and `Set` hold a complete document as text, one level further down.
    fn nested(&self, open: &[usize]) -> Result<Budget> {
        let mut budget = self.doc.rest();
        budget.depth = budget.depth.saturating_sub(open.len() + 1);
        if budget.depth == 0 {
            return Err(FlattedError::TooDeep);
        }
        Ok(budget)
    }

    fn build(&self, view: View<'_>, open: &mut Vec<usize>) -> Result<LogValue> {
        Ok(match view {
            View::Undefined => LogValue::Undefined,
            View::Null => LogValue::Null,
            View::Bool(b) => LogValue::Bool(b),
            View::Number(n) => LogValue::Number(n.into_owned()),
            View::BigInt(n) => LogValue::BigInt(n),
            View::Symbol(s) => LogValue::Symbol(s),
            View::Text(s) => LogValue::Text(s.into_owned()),
            View::Date(s) => LogValue::Date(s),
            View::RegExp(s) => LogValue::RegExp(s),
            View::Bytes(kind, items) => LogValue::Bytes(kind, items),
            View::List(list) => {
                if !self.enter(list.entry(), open)? {
                    return Ok(LogValue::Circular);
                }
                let mut out = Vec::new();
                for item in list.scalars() {
                    out.push(self.build(self.view(item?)?, open)?);
                }
                open.pop();
                LogValue::List(out)
            }
            View::Object(object) => {
                if !self.enter(object.entry(), open)? {
                    return Ok(LogValue::Circular);
                }
                let mut out = Vec::new();
                for member in object.scalars() {
                    let (key, value) = member?;
                    self.doc.charge(0, key.len())?;
                    out.push((
                        key.decode().into_owned(),
                        self.build(self.view(value)?, open)?,
                    ));
                }
                open.pop();
                LogValue::Object(out)
            }
            View::Map(text) => LogValue::Map(self.build_nested(&text, open)?),
            View::Set(text) => LogValue::Set(self.build_nested(&text, open)?),
        })
    }

    fn build_nested(&self, text: &str, open: &[usize]) -> Result<Vec<LogValue>> {
        let nested = Reader::new(text, self.nested(open)?)?;
        let value = nested.build(nested.root()?, &mut Vec::new())?;
        self.doc.take(&nested.doc);
        match value {
            LogValue::List(items) => Ok(items),
            _ => Err(FlattedError::BadType),
        }
    }

    fn show(
        &self,
        view: View<'_>,
        out: &mut String,
        limit: usize,
        open: &mut Vec<usize>,
    ) -> Result<()> {
        match view {
            View::Undefined => out.push_str("undefined"),
            View::Null => out.push_str("null"),
            View::Bool(b) => out.push_str(if b { "true" } else { "false" }),
            View::Number(n) => push_cut(out, &n, limit),
            View::BigInt(n) => {
                push_cut(out, &n, limit);
                out.push('n');
            }
            View::Symbol(s) => {
                out.push_str("Symbol(");
                push_cut(out, &s, limit);
                out.push(')');
            }
            View::Text(text) => {
                // Only what is shown is worth the escapes.
                let room = limit.saturating_sub(out.len()) + 1;
                let start = &text[..text.floor_char_boundary(room)];
                out.push_str(&serde_json::Value::from(start).to_string());
            }
            View::Date(s) | View::RegExp(s) => push_cut(out, &s, limit),
            View::Bytes(kind, items) => {
                out.push_str(kind);
                push_cut(out, &items, limit);
            }
            View::List(list) => {
                if !self.enter(list.entry(), open)? {
                    out.push_str("[Circular]");
                    return Ok(());
                }
                self.show_list("[", list, out, limit, open)?;
                open.pop();
            }
            View::Object(object) => {
                if !self.enter(object.entry(), open)? {
                    out.push_str("[Circular]");
                    return Ok(());
                }
                out.push('{');
                for (i, member) in object.scalars().enumerate() {
                    let (key, value) = member?;
                    if i > 0 {
                        out.push_str(", ");
                    }
                    push_cut(out, &key.decode(), limit);
                    out.push_str(": ");
                    self.show(self.view(value)?, out, limit, open)?;
                    if out.len() > limit {
                        return Ok(());
                    }
                }
                out.push('}');
                open.pop();
            }
            View::Map(text) => self.show_nested("Map[", &text, out, limit, open)?,
            View::Set(text) => self.show_nested("Set[", &text, out, limit, open)?,
        }
        Ok(())
    }

    fn show_list(
        &self,
        start: &str,
        list: List<'_>,
        out: &mut String,
        limit: usize,
        open: &mut Vec<usize>,
    ) -> Result<()> {
        out.push_str(start);
        for (i, item) in list.scalars().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            self.show(self.view(item?)?, out, limit, open)?;
            if out.len() > limit {
                return Ok(());
            }
        }
        out.push(']');
        Ok(())
    }

    fn show_nested(
        &self,
        start: &str,
        text: &str,
        out: &mut String,
        limit: usize,
        open: &[usize],
    ) -> Result<()> {
        let nested = Reader::new(text, self.nested(open)?)?;
        let View::List(list) = nested.root()? else {
            return Err(FlattedError::BadType);
        };
        let shown = nested.show_list(start, list, out, limit, &mut vec![list.entry()]);
        self.doc.take(&nested.doc);
        shown
    }
}

fn plain(node: Node<'_>) -> View<'_> {
    match node {
        Node::Null => View::Null,
        Node::Bool(b) => View::Bool(b),
        Node::Number(n) => View::Number(n.into()),
        Node::Text(text) => View::Text(text.decode()),
        Node::List(list) => View::List(list),
        Node::Object(object) => View::Object(object),
    }
}

/// Adds a text, but not much more than fits.
fn push_cut(out: &mut String, text: &str, limit: usize) {
    let room = limit.saturating_sub(out.len()) + 1;
    out.push_str(&text[..text.ceil_char_boundary(room)]);
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const SMALL: Budget = Budget {
        depth: 20,
        entries: 1000,
        nodes: 1000,
        bytes: 10_000,
    };

    fn show(text: &str) -> Result<String> {
        display(text, SMALL, 1000).map(|shown| shown.text)
    }

    #[test]
    fn values_that_json_cannot_hold() {
        // TeleportJS.stringify([undefined, NaN, 1n, new Date(0), 'a', { b: 'a' }])
        let text = r#"[["_0","_1","_2","_3","1","2"],"a",{"b":"1"},["u","nNaN","b1","D1970-01-01T00:00:00.000Z"]]"#;
        assert_eq!(
            show(text).unwrap(),
            r#"undefined NaN 1n 1970-01-01T00:00:00.000Z a {b: "a"}"#
        );
        assert_eq!(
            values(text, SMALL).unwrap(),
            [
                LogValue::Undefined,
                LogValue::Number("NaN".into()),
                LogValue::BigInt("1".into()),
                LogValue::Date("1970-01-01T00:00:00.000Z".into()),
                LogValue::Text("a".into()),
                LogValue::Object(vec![("b".into(), LogValue::Text("a".into()))]),
            ]
        );
        let text = r#"[["_0","_1"],["M[[\"1\"],[\"2\",1],\"k\"]","S[[1,2]]"]]"#;
        assert_eq!(show(text).unwrap(), r#"Map[["k", 1]] Set[1, 2]"#);
        assert_eq!(
            format!("{:?}", values(text, SMALL).unwrap()),
            "[map(1), set(2)]"
        );
    }

    #[test]
    fn a_long_entry_is_cut() {
        let text = format!(
            r#"[["1","2"],"{}",[{}1]]"#,
            "é".repeat(100),
            "1,".repeat(300)
        );
        let shown = display(&text, SMALL, 50).unwrap();
        assert!(shown.is_cut && !shown.has_parts && shown.text.len() < 60);
        let shown = display(&text, SMALL, 250).unwrap();
        assert!(shown.is_cut && shown.has_parts && shown.text.len() < 260);
        assert!(shown.text.contains("é [1, 1"));
        let shown = display(&text, SMALL, 5000).unwrap();
        assert!(!shown.is_cut && shown.has_parts && shown.text.ends_with("1, 1]"));
        assert!(
            !display(r#"[["1",5,null],"a"]"#, SMALL, 50)
                .unwrap()
                .has_parts
        );
    }

    #[test]
    fn texts_can_be_changed() {
        let text = r#"[["1","2","_0"],"secret",{"secret":5},["ssecret"]]"#;
        let mut all = LogValue::List(values(text, SMALL).unwrap());
        all.map_texts(&|t| t.replace("secret", "*").replace('5', "#"));
        let LogValue::List(all) = all else {
            unreachable!()
        };
        assert_eq!(
            all,
            [
                LogValue::Text("*".into()),
                LogValue::Object(vec![("*".into(), LogValue::Number("#".into()))]),
                LogValue::Symbol("*".into()),
            ]
        );
    }

    #[test]
    fn hostile() {
        for s in [
            "",
            "[",
            "1",
            "[]",
            "[1]",
            r#"[["_9"]]"#,
            r#"[["_x"]]"#,
            r#"[["_0"],["Z1"]]"#,
            r#"[["_0"],[""]]"#,
            r#"[["_0"],["M1"]]"#,
            r#"[["_0"],["M[1]"]]"#,
            r#"[["_0"],[5]]"#,
        ] {
            assert!(show(s).is_err(), "{s}");
            assert!(values(s, SMALL).is_err(), "{s}");
        }
        assert_eq!(show(r#"[["0"]]"#).unwrap(), "[Circular]");
        assert_eq!(values(r#"[["0"]]"#, SMALL).unwrap(), [LogValue::Circular]);
        // Maps inside of maps, each one a text inside of a text.
        let mut text = String::from("[[1]]");
        for _ in 0..6 {
            text = format!(
                r#"[["_0"],[{}]]"#,
                serde_json::Value::from(format!("M{text}"))
            );
        }
        assert!(values(&text, SMALL).is_ok());
        let budget = Budget { depth: 6, ..SMALL };
        assert_eq!(values(&text, budget), Err(FlattedError::TooDeep));
    }

    proptest! {
        #[test]
        fn any_text(text in "[\\[\\]{}\",:0-9_a-dMSnub\\\\ ]{0,60}") {
            for text in [format!("[[\"1\"],{text}]"), format!("[[\"_0\"],[\"{text}\"]]")] {
                let shown = display(&text, SMALL, 100);
                let tree = values(&text, SMALL);
                prop_assert!(tree.is_err() || shown.is_ok(), "{text}");
            }
        }
    }
}
