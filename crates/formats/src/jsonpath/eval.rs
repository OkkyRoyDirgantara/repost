//! Finds the values of an expression.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;

use api_core::json::{JsonString, Number, Object, Value};
use regex::Regex;

use super::{
    Comparison, Logical, MAX_FOUND, Matches, Operand, Pattern, Query, Segment, SelectError,
    Selector, regex,
};

type Result<T> = std::result::Result<T, SelectError>;

/// So many expressions of the document are kept.
const MAX_REGEXES: usize = 100;

pub(super) struct Eval<'v, 's> {
    root: &'v Value,
    stop: &'s dyn Fn() -> bool,
    steps: Cell<u32>,
    regexes: RefCell<HashMap<(bool, String), Option<Regex>>>,
}

/// The children of a value.
enum Children<'v> {
    None,
    Items(std::slice::Iter<'v, Value>),
    Members(Box<dyn Iterator<Item = &'v (JsonString, Value)> + 'v>),
}

impl<'v> Children<'v> {
    fn of(value: &'v Value) -> Self {
        match value {
            Value::Array(items) => Self::Items(items.iter()),
            Value::Object(object) => Self::Members(Box::new(object.iter())),
            _ => Self::None,
        }
    }
}

impl<'v> Iterator for Children<'v> {
    type Item = &'v Value;

    fn next(&mut self) -> Option<&'v Value> {
        match self {
            Self::None => None,
            Self::Items(items) => items.next(),
            Self::Members(members) => members.next().map(|(_, value)| value),
        }
    }
}

/// The value of an operand. `None` is the "Nothing" of the RFC.
type Found<'v> = Option<Cow<'v, Value>>;

impl<'v, 's> Eval<'v, 's> {
    pub(super) fn new(root: &'v Value, stop: &'s dyn Fn() -> bool) -> Self {
        Self {
            root,
            stop,
            steps: Cell::new(0),
            regexes: RefCell::default(),
        }
    }

    pub(super) fn run(&self, segments: &[Segment]) -> Result<Vec<&'v Value>> {
        if (self.stop)() {
            return Err(SelectError::Stopped);
        }
        self.walk(self.root, segments)
    }

    fn step(&self) -> Result<()> {
        let steps = self.steps.get().wrapping_add(1);
        self.steps.set(steps);
        if steps.is_multiple_of(4_096) && (self.stop)() {
            return Err(SelectError::Stopped);
        }
        Ok(())
    }

    fn walk(&self, start: &'v Value, segments: &[Segment]) -> Result<Vec<&'v Value>> {
        let mut now = vec![start];
        for segment in segments {
            let mut next = Vec::new();
            for value in now {
                match segment {
                    Segment::Child(selectors) => self.select(value, selectors, &mut next)?,
                    Segment::Descendant(selectors) => {
                        self.descend(value, selectors, &mut next)?;
                    }
                }
            }
            now = next;
        }
        Ok(now)
    }

    /// The value and everything in it, a value always before what it contains.
    fn descend(
        &self,
        value: &'v Value,
        selectors: &[Selector],
        out: &mut Vec<&'v Value>,
    ) -> Result<()> {
        self.select(value, selectors, out)?;
        let mut open = vec![Children::of(value)];
        while let Some(children) = open.last_mut() {
            match children.next() {
                Some(child) => {
                    self.step()?;
                    if matches!(child, Value::Array(_) | Value::Object(_)) {
                        self.select(child, selectors, out)?;
                        open.push(Children::of(child));
                    }
                }
                None => {
                    open.pop();
                }
            }
        }
        Ok(())
    }

    fn select(
        &self,
        value: &'v Value,
        selectors: &[Selector],
        out: &mut Vec<&'v Value>,
    ) -> Result<()> {
        for selector in selectors {
            self.step()?;
            match selector {
                Selector::Name(name) => out.extend(value.get(name)),
                Selector::Index(index) => out.extend(item(value, *index)),
                Selector::Wildcard => {
                    for child in Children::of(value) {
                        self.step()?;
                        out.push(child);
                    }
                }
                Selector::Slice { start, end, step } => {
                    if let Value::Array(items) = value {
                        self.slice(items, (*start, *end, *step), out)?;
                    }
                }
                Selector::Filter(filter) => {
                    for child in Children::of(value) {
                        self.step()?;
                        if self.is_true(filter, child)? {
                            out.push(child);
                        }
                    }
                }
            }
            if out.len() > MAX_FOUND {
                return Err(SelectError::TooMany);
            }
        }
        Ok(())
    }

    /// RFC 9535, 2.3.4.2.2.
    fn slice(
        &self,
        items: &'v [Value],
        (start, end, step): (Option<i64>, Option<i64>, i64),
        out: &mut Vec<&'v Value>,
    ) -> Result<()> {
        let len = i64::try_from(items.len()).unwrap_or(i64::MAX);
        let from_start = |index: i64| if index < 0 { len + index } else { index };
        let mut push = |at: i64| -> Result<()> {
            self.step()?;
            out.extend(usize::try_from(at).ok().and_then(|at| items.get(at)));
            Ok(())
        };
        if step > 0 {
            let mut at = from_start(start.unwrap_or(0)).clamp(0, len);
            let end = from_start(end.unwrap_or(len)).clamp(0, len);
            while at < end {
                push(at)?;
                at += step;
            }
        } else if step < 0 {
            let mut at = start.map_or(len - 1, from_start).clamp(-1, len - 1);
            let end = end.map_or(-1, from_start).clamp(-1, len - 1);
            while at > end {
                push(at)?;
                at += step;
            }
        }
        Ok(())
    }

    // ---- conditions ----

    fn is_true(&self, logical: &Logical, current: &'v Value) -> Result<bool> {
        match logical {
            Logical::Any(all) => {
                for one in all {
                    if self.is_true(one, current)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Logical::All(all) => {
                for one in all {
                    if !self.is_true(one, current)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Logical::Not(inner) => Ok(!self.is_true(inner, current)?),
            Logical::Exists(query) if query.is_single() => {
                Ok(self.single(query, current)?.is_some())
            }
            Logical::Exists(query) => Ok(!self.query(query, current)?.is_empty()),
            Logical::Compare(left, comparison, right) => {
                let left = self.value(left, current)?;
                let right = self.value(right, current)?;
                self.compare(left.as_deref(), *comparison, right.as_deref())
            }
            Logical::Matches(matches) => self.matches(matches, current),
        }
    }

    fn start(&self, query: &Query, current: &'v Value) -> &'v Value {
        if query.from_root { self.root } else { current }
    }

    fn query(&self, query: &Query, current: &'v Value) -> Result<Vec<&'v Value>> {
        self.walk(self.start(query, current), &query.segments)
    }

    /// The same for a query that finds one value at most, without a list.
    fn single(&self, query: &Query, current: &'v Value) -> Result<Option<&'v Value>> {
        let mut now = self.start(query, current);
        for segment in &query.segments {
            self.step()?;
            let (Segment::Child(selectors) | Segment::Descendant(selectors)) = segment;
            let next = match selectors.first() {
                Some(Selector::Name(name)) => now.get(name),
                Some(Selector::Index(index)) => item(now, *index),
                _ => None,
            };
            match next {
                Some(next) => now = next,
                None => return Ok(None),
            }
        }
        Ok(Some(now))
    }

    fn value<'a>(&self, operand: &'a Operand, current: &'v Value) -> Result<Found<'a>>
    where
        'v: 'a,
    {
        let number = |count: usize| {
            let count = i64::try_from(count).unwrap_or(i64::MAX);
            Some(Cow::Owned(Value::Number(Number::from(count))))
        };
        Ok(match operand {
            Operand::Literal(value) => Some(Cow::Borrowed(value)),
            Operand::Query(query) => self.single(query, current)?.map(Cow::Borrowed),
            Operand::Count(query) => number(self.query(query, current)?.len()),
            Operand::ValueOf(query) => match self.query(query, current)?[..] {
                [value] => Some(Cow::Borrowed(value)),
                _ => None,
            },
            Operand::Length(of) => match self.value(of, current)?.as_deref() {
                Some(Value::String(text)) => number(text_of(text).chars().count()),
                Some(Value::Array(items)) => number(items.len()),
                Some(Value::Object(object)) => number(object.len()),
                _ => None,
            },
        })
    }

    fn matches(&self, matches: &Matches, current: &'v Value) -> Result<bool> {
        let text = self.value(&matches.text, current)?;
        let Some(Value::String(text)) = text.as_deref() else {
            return Ok(false);
        };
        let text = text_of(text);
        let pattern = match &matches.pattern {
            Pattern::Written(regex) => return Ok(regex.is_match(&text)),
            Pattern::Found(operand) => self.value(operand, current)?,
        };
        let Some(Value::String(pattern)) = pattern.as_deref() else {
            return Ok(false);
        };
        let key = (matches.whole, text_of(pattern).into_owned());
        let mut known = self.regexes.borrow_mut();
        if known.len() >= MAX_REGEXES && !known.contains_key(&key) {
            known.clear();
        }
        let made = known
            .entry(key)
            .or_insert_with_key(|(whole, pattern)| regex(pattern, *whole).ok());
        Ok(made.as_ref().is_some_and(|regex| regex.is_match(&text)))
    }

    fn compare(
        &self,
        left: Option<&Value>,
        comparison: Comparison,
        right: Option<&Value>,
    ) -> Result<bool> {
        let equal = || match (left, right) {
            (None, None) => Ok(true),
            (Some(left), Some(right)) => self.equal(left, right),
            _ => Ok(false),
        };
        let order = || match (left, right) {
            (Some(Value::Number(left)), Some(Value::Number(right))) => numbers(left, right),
            (Some(Value::String(left)), Some(Value::String(right))) => {
                Some(text_of(left).cmp(&text_of(right)))
            }
            _ => None,
        };
        Ok(match comparison {
            Comparison::Equal => equal()?,
            Comparison::NotEqual => !equal()?,
            Comparison::Less => order() == Some(Ordering::Less),
            Comparison::Greater => order() == Some(Ordering::Greater),
            Comparison::LessOrEqual => order() == Some(Ordering::Less) || equal()?,
            Comparison::GreaterOrEqual => order() == Some(Ordering::Greater) || equal()?,
        })
    }

    fn equal(&self, left: &Value, right: &Value) -> Result<bool> {
        self.step()?;
        Ok(match (left, right) {
            (Value::Number(left), Value::Number(right)) => {
                numbers(left, right) == Some(Ordering::Equal)
            }
            (Value::Array(left), Value::Array(right)) => {
                if left.len() != right.len() {
                    return Ok(false);
                }
                for (left, right) in left.iter().zip(right) {
                    if !self.equal(left, right)? {
                        return Ok(false);
                    }
                }
                true
            }
            (Value::Object(left), Value::Object(right)) => {
                let (left, right) = (members(left), members(right));
                if left.len() != right.len() {
                    return Ok(false);
                }
                for (name, left) in left {
                    match right.get(&name) {
                        Some(right) if self.equal(left, right)? => {}
                        _ => return Ok(false),
                    }
                }
                true
            }
            (Value::Null, Value::Null) => true,
            (Value::Bool(left), Value::Bool(right)) => left == right,
            (Value::String(left), Value::String(right)) => left == right,
            _ => false,
        })
    }
}

fn item(value: &Value, index: i64) -> Option<&Value> {
    let items = value.as_array()?;
    let at = usize::try_from(index.unsigned_abs()).ok()?;
    if index < 0 {
        items.get(items.len().checked_sub(at)?)
    } else {
        items.get(at)
    }
}

/// The members that count: the last one of each name.
fn members(object: &Object) -> HashMap<Cow<'_, str>, &Value> {
    let members = object.iter();
    members
        .map(|(name, value)| (text_of(name), value))
        .collect()
}

fn text_of(text: &JsonString) -> Cow<'_, str> {
    text.to_string_lossy()
}

fn numbers(left: &Number, right: &Number) -> Option<Ordering> {
    let whole = |number: &Number| number.as_str().parse::<i128>().ok();
    match (whole(left), whole(right)) {
        (Some(left), Some(right)) => Some(left.cmp(&right)),
        _ => left.as_f64().partial_cmp(&right.as_f64()),
    }
}
