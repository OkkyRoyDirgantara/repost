//! JSONPath as RFC 9535 defines it, for the filter of a response (FR-RES-05).
//!
//! It works on the lossless tree of [`api_core::json`], so a number is shown as the server wrote
//! it. Two whole numbers are compared exactly, also above 2^53. A search can be stopped at any
//! time, because an expression such as `$..[?@..a]` looks at each value many times.
//!
//! The regular expressions of `match()` and `search()` may use more than RFC 9485 asks for, for
//! example `\d`. One that is written in the expression is checked while the expression is read.

mod eval;
mod parse;

use std::fmt;
use std::ops::Range;

use api_core::json::Value;
use regex::Regex;

/// An expression that was understood.
#[derive(Debug, Clone)]
pub struct JsonPath {
    segments: Vec<Segment>,
}

/// Why an expression was not understood, and which bytes of it are meant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathError {
    pub message: String,
    pub at: Range<usize>,
}

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PathError {}

/// Why a search has no result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectError {
    Stopped,
    /// More than [`MAX_FOUND`] values were found on the way.
    TooMany,
}

/// So many values are kept at most.
pub const MAX_FOUND: usize = 5_000_000;

impl JsonPath {
    /// Reads an expression. It has to start with `$`, without spaces around it.
    pub fn parse(text: &str) -> Result<Self, PathError> {
        parse::path(text)
    }

    /// The values that the expression finds, in the order of the RFC. `stop` is asked now and
    /// then whether the answer is still wanted.
    pub fn select<'v>(
        &self,
        root: &'v Value,
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<&'v Value>, SelectError> {
        eval::Eval::new(root, stop).run(&self.segments)
    }
}

#[derive(Debug, Clone)]
enum Segment {
    Child(Vec<Selector>),
    Descendant(Vec<Selector>),
}

#[derive(Debug, Clone)]
enum Selector {
    Name(Box<str>),
    Wildcard,
    Index(i64),
    Slice {
        start: Option<i64>,
        end: Option<i64>,
        step: i64,
    },
    Filter(Logical),
}

#[derive(Debug, Clone)]
enum Logical {
    Any(Vec<Logical>),
    All(Vec<Logical>),
    Not(Box<Logical>),
    /// The query finds something.
    Exists(Query),
    Compare(Operand, Comparison, Operand),
    Matches(Box<Matches>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Comparison {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

/// A query inside a filter.
#[derive(Debug, Clone)]
struct Query {
    /// It starts at the root (`$`), and not at the value that is tested (`@`).
    from_root: bool,
    segments: Vec<Segment>,
}

impl Query {
    /// Whether it can find one value at most, by the way it is written.
    fn is_single(&self) -> bool {
        self.segments.iter().all(|segment| {
            matches!(
                segment,
                Segment::Child(selectors)
                    if matches!(selectors[..], [Selector::Name(_) | Selector::Index(_)])
            )
        })
    }
}

/// Something with one value, or with none.
#[derive(Debug, Clone)]
enum Operand {
    Literal(Value),
    /// [`Query::is_single`].
    Query(Query),
    Length(Box<Operand>),
    Count(Query),
    ValueOf(Query),
}

/// `match()` and `search()`.
#[derive(Debug, Clone)]
struct Matches {
    text: Operand,
    pattern: Pattern,
    /// The whole text has to match, and not only a part of it.
    whole: bool,
}

#[derive(Debug, Clone)]
enum Pattern {
    Written(Regex),
    /// It comes from the document. One that is not valid matches nothing.
    Found(Operand),
}

/// The expression of the `regex` crate for one of RFC 9485.
fn regex(pattern: &str, whole: bool) -> Result<Regex, regex::Error> {
    let mut out = String::with_capacity(pattern.len() + 16);
    out.push_str(if whole { r"\A(?:" } else { "(?:" });
    let mut chars = pattern.chars();
    let mut in_class = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                out.push(c);
                out.extend(chars.next());
            }
            '[' if !in_class => {
                in_class = true;
                out.push(c);
            }
            ']' if in_class => {
                in_class = false;
                out.push(c);
            }
            // These would join two classes.
            '&' | '~' if in_class => out.extend(['\\', c]),
            // Only the whole text has a start and an end.
            '^' | '$' if !in_class => out.extend(['\\', c]),
            '.' if !in_class => out.push_str(r"[^\n\r]"),
            _ => out.push(c),
        }
    }
    out.push_str(if whole { r")\z" } else { ")" });
    regex::RegexBuilder::new(&out).size_limit(1 << 20).build()
}
