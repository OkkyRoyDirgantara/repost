//! Reads an expression.

use std::ops::Range;

use api_core::json::{Number, Value};

use super::{
    Comparison, JsonPath, Logical, Matches, Operand, PathError, Pattern, Query, Segment, Selector,
    regex,
};

type Result<T> = std::result::Result<T, PathError>;

/// Brackets inside brackets.
const MAX_DEPTH: usize = 50;
/// Whole numbers up to here are the same for everyone who reads JSON.
const MAX_INDEX: i64 = (1 << 53) - 1;

pub(super) fn path(text: &str) -> Result<JsonPath> {
    let mut parser = Parser {
        text,
        at: 0,
        depth: 0,
    };
    if !parser.take("$") {
        return Err(parser.wrong("A path starts with $"));
    }
    let segments = parser.segments()?;
    if parser.at < text.len() {
        return Err(parser.after_segment());
    }
    Ok(JsonPath { segments })
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    depth: usize,
}

/// One part of a condition, before it is known what it is used for.
enum Primary {
    Literal(Value),
    Query(Query),
    Value(Operand),
    Logical(Logical),
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn take(&mut self, wanted: &str) -> bool {
        let found = self.rest().starts_with(wanted);
        if found {
            self.at += wanted.len();
        }
        found
    }

    fn take_while(&mut self, accept: impl Fn(char) -> bool) -> &str {
        let start = self.at;
        let len = self.rest().find(|c| !accept(c));
        self.at = len.map_or(self.text.len(), |len| start + len);
        &self.text[start..self.at]
    }

    fn blanks(&mut self) {
        self.take_while(|c| matches!(c, ' ' | '\t' | '\n' | '\r'));
    }

    fn error(&self, at: Range<usize>, message: impl Into<String>) -> PathError {
        PathError {
            message: message.into(),
            at,
        }
    }

    /// The character here is wrong, or the text ends too early.
    fn wrong(&self, message: impl Into<String>) -> PathError {
        let len = self.peek().map_or(0, char::len_utf8);
        self.error(self.at..self.at + len, message)
    }

    fn expected(&self, what: &str) -> PathError {
        self.wrong(match self.peek() {
            Some(c) => format!("Expected {what}, found {c}"),
            None => format!("Expected {what} at the end"),
        })
    }

    fn after_segment(&self) -> PathError {
        self.wrong(match self.peek() {
            Some(c) if c.is_whitespace() => "Unexpected space".to_owned(),
            Some(c) => format!("Unexpected {c}. A name with such a character needs ['…']"),
            None => "The path ends too early".to_owned(),
        })
    }

    fn deeper<T>(&mut self, read: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.depth == MAX_DEPTH {
            return Err(self.wrong("Too many brackets inside each other"));
        }
        self.depth += 1;
        let result = read(self);
        self.depth -= 1;
        result
    }

    fn segments(&mut self) -> Result<Vec<Segment>> {
        let mut segments = Vec::new();
        loop {
            let before = self.at;
            self.blanks();
            if self.take("..") {
                segments.push(Segment::Descendant(if self.peek() == Some('[') {
                    self.brackets()?
                } else {
                    vec![self.after_dot()?]
                }));
            } else if self.take(".") {
                segments.push(Segment::Child(vec![self.after_dot()?]));
            } else if self.peek() == Some('[') {
                segments.push(Segment::Child(self.brackets()?));
            } else {
                self.at = before;
                return Ok(segments);
            }
        }
    }

    fn after_dot(&mut self) -> Result<Selector> {
        if self.take("*") {
            return Ok(Selector::Wildcard);
        }
        let first = |c: char| c.is_ascii_alphabetic() || c == '_' || !c.is_ascii();
        if !self.peek().is_some_and(first) {
            return Err(self.expected("a name or * after the dot"));
        }
        let name = self.take_while(|c| first(c) || c.is_ascii_digit());
        Ok(Selector::Name(name.into()))
    }

    fn brackets(&mut self) -> Result<Vec<Selector>> {
        self.deeper(|parser| {
            parser.take("[");
            let mut selectors = Vec::new();
            loop {
                parser.blanks();
                selectors.push(parser.selector()?);
                parser.blanks();
                if parser.take("]") {
                    return Ok(selectors);
                }
                if !parser.take(",") {
                    return Err(parser.expected("] or a comma"));
                }
            }
        })
    }

    fn selector(&mut self) -> Result<Selector> {
        match self.peek() {
            Some('\'' | '"') => Ok(Selector::Name(self.string()?.into())),
            Some('*') => {
                self.take("*");
                Ok(Selector::Wildcard)
            }
            Some('?') => {
                self.take("?");
                self.blanks();
                Ok(Selector::Filter(self.any()?))
            }
            Some(':' | '-' | '0'..='9') => self.index_or_slice(),
            _ => Err(self.expected("a name in quotes, a number, * or ?")),
        }
    }

    fn index_or_slice(&mut self) -> Result<Selector> {
        let start = self.integer()?;
        let after = self.at;
        self.blanks();
        if !self.take(":") {
            self.at = after;
            return match start {
                Some(index) => Ok(Selector::Index(index)),
                None => Err(self.expected("a number")),
            };
        }
        self.blanks();
        let end = self.integer()?;
        self.blanks();
        let mut step = None;
        if self.take(":") {
            self.blanks();
            step = self.integer()?;
        }
        Ok(Selector::Slice {
            start,
            end,
            step: step.unwrap_or(1),
        })
    }

    /// A whole number, or nothing.
    fn integer(&mut self) -> Result<Option<i64>> {
        let start = self.at;
        let minus = self.take("-");
        let digits = self.take_while(|c| c.is_ascii_digit());
        let zero = digits.starts_with('0');
        let (len, value) = (digits.len(), digits.parse::<i64>());
        if len == 0 && !minus {
            return Ok(None);
        }
        let range = start..self.at;
        if len == 0 || zero && (minus || len > 1) {
            return Err(self.error(range, "Not a whole number"));
        }
        match value {
            Ok(value) if value <= MAX_INDEX => Ok(Some(if minus { -value } else { value })),
            _ => Err(self.error(range, "The number is too large")),
        }
    }

    fn string(&mut self) -> Result<String> {
        let start = self.at;
        let Some(quote) = self.peek() else {
            return Err(self.expected("a quoted text"));
        };
        self.at += 1;
        let mut out = String::new();
        loop {
            let before = self.at;
            let Some(c) = self.peek() else {
                return Err(self.error(start..self.at, "The quoted text has no end"));
            };
            self.at += c.len_utf8();
            match c {
                c if c == quote => return Ok(out),
                '\\' => out.push(self.escaped(before, quote)?),
                c if c < ' ' => {
                    return Err(self.error(before..self.at, "Write this character as an escape"));
                }
                c => out.push(c),
            }
        }
    }

    /// What stands after a backslash, which is at `start`.
    fn escaped(&mut self, start: usize, quote: char) -> Result<char> {
        let c = self.peek();
        self.at += c.map_or(0, char::len_utf8);
        let found = match c {
            Some('b') => Some('\u{8}'),
            Some('f') => Some('\u{c}'),
            Some('n') => Some('\n'),
            Some('r') => Some('\r'),
            Some('t') => Some('\t'),
            Some(c @ ('/' | '\\')) => Some(c),
            Some(c) if c == quote => Some(c),
            Some('u') => self.unicode(),
            _ => None,
        };
        found.ok_or_else(|| self.error(start..self.at, "Unknown escape in the quoted text"))
    }

    fn unicode(&mut self) -> Option<char> {
        let first = self.hex()?;
        if !(0xd800..0xdc00).contains(&first) {
            return char::from_u32(first);
        }
        if !self.take("\\u") {
            return None;
        }
        let second = self.hex()?;
        if !(0xdc00..0xe000).contains(&second) {
            return None;
        }
        char::from_u32(0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00))
    }

    fn hex(&mut self) -> Option<u32> {
        let digits = self.rest().get(..4)?;
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(digits, 16).ok()?;
        self.at += 4;
        Some(value)
    }

    // ---- conditions ----

    fn any(&mut self) -> Result<Logical> {
        let mut all = vec![self.all()?];
        loop {
            self.blanks();
            if !self.take("||") {
                break;
            }
            self.blanks();
            all.push(self.all()?);
        }
        Ok(match all.len() {
            1 => all.remove(0),
            _ => Logical::Any(all),
        })
    }

    fn all(&mut self) -> Result<Logical> {
        let mut all = vec![self.condition()?];
        loop {
            self.blanks();
            if !self.take("&&") {
                break;
            }
            self.blanks();
            all.push(self.condition()?);
        }
        Ok(match all.len() {
            1 => all.remove(0),
            _ => Logical::All(all),
        })
    }

    fn condition(&mut self) -> Result<Logical> {
        let negated = self.take("!");
        if negated {
            self.blanks();
        }
        let condition = if self.take("(") {
            let inner = self.deeper(|parser| {
                parser.blanks();
                parser.any()
            })?;
            self.blanks();
            if !self.take(")") {
                return Err(self.expected(")"));
            }
            inner
        } else {
            let start = self.at;
            let left = self.primary()?;
            let end = self.at;
            self.blanks();
            match self.comparison().filter(|_| !negated) {
                Some(comparison) => {
                    let left = self.comparable(left, start..end)?;
                    self.blanks();
                    let start = self.at;
                    let right = self.primary()?;
                    let right = self.comparable(right, start..self.at)?;
                    Logical::Compare(left, comparison, right)
                }
                None => self.test(left, start..end)?,
            }
        };
        Ok(if negated {
            Logical::Not(Box::new(condition))
        } else {
            condition
        })
    }

    fn comparison(&mut self) -> Option<Comparison> {
        // The longer ones first.
        let all = [
            ("==", Comparison::Equal),
            ("!=", Comparison::NotEqual),
            ("<=", Comparison::LessOrEqual),
            (">=", Comparison::GreaterOrEqual),
            ("<", Comparison::Less),
            (">", Comparison::Greater),
        ];
        all.into_iter()
            .find_map(|(text, comparison)| self.take(text).then_some(comparison))
    }

    /// Something that is a condition by itself.
    fn test(&self, primary: Primary, at: Range<usize>) -> Result<Logical> {
        match primary {
            Primary::Query(query) => Ok(Logical::Exists(query)),
            Primary::Logical(logical) => Ok(logical),
            Primary::Literal(_) | Primary::Value(_) => {
                Err(self.error(at, "Compare this with something, for example == 1"))
            }
        }
    }

    /// Something that has one value.
    fn comparable(&self, primary: Primary, at: Range<usize>) -> Result<Operand> {
        match primary {
            Primary::Literal(value) => Ok(Operand::Literal(value)),
            Primary::Value(operand) => Ok(operand),
            Primary::Query(query) if query.is_single() => Ok(Operand::Query(query)),
            Primary::Query(_) => Err(self.error(
                at,
                "This can find several values. Use one name or number at each step",
            )),
            Primary::Logical(_) => {
                Err(self.error(at, "This is true or false already, and can't be compared"))
            }
        }
    }

    fn primary(&mut self) -> Result<Primary> {
        match self.peek() {
            Some('@' | '$') => {
                let from_root = self.take("$") || !self.take("@");
                let segments = self.segments()?;
                Ok(Primary::Query(Query {
                    from_root,
                    segments,
                }))
            }
            Some('\'' | '"') => Ok(Primary::Literal(Value::string(self.string()?))),
            Some('-' | '0'..='9') => {
                let start = self.at;
                let number = self
                    .take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E'));
                match Number::parse(number) {
                    Some(number) => Ok(Primary::Literal(Value::Number(number))),
                    None => Err(self.error(start..self.at, "Not a number")),
                }
            }
            Some('a'..='z') => self.word(),
            _ => Err(self.expected("a value or a path with @")),
        }
    }

    /// `true`, `false`, `null` or a function.
    fn word(&mut self) -> Result<Primary> {
        let start = self.at;
        let name = self
            .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            .to_owned();
        let range = start..self.at;
        if self.take("(") {
            return self.function(&name, range);
        }
        match &*name {
            "true" => Ok(Primary::Literal(Value::Bool(true))),
            "false" => Ok(Primary::Literal(Value::Bool(false))),
            "null" => Ok(Primary::Literal(Value::Null)),
            _ => Err(self.error(range, "Text needs quotes, and a path starts with @ or $")),
        }
    }

    fn function(&mut self, name: &str, at: Range<usize>) -> Result<Primary> {
        let wanted = match name {
            "length" | "count" | "value" => 1,
            "match" | "search" => 2,
            _ => {
                let known = "length, count, value, match and search";
                return Err(self.error(at, format!("Unknown function. There are {known}")));
            }
        };
        let mut arguments = self.deeper(Self::arguments)?;
        if arguments.len() != wanted {
            let values = if wanted == 1 { "value" } else { "values" };
            let message = format!("{name}() takes {wanted} {values}");
            return Err(self.error(at.start..self.at, message));
        }
        let (last, last_at) = arguments.remove(wanted - 1);
        if wanted == 1 {
            let operand = match (name, last) {
                ("length", last) => Operand::Length(Box::new(self.comparable(last, last_at)?)),
                ("count", Primary::Query(query)) => Operand::Count(query),
                ("value", Primary::Query(query)) => Operand::ValueOf(query),
                _ => {
                    let message = format!("{name}() takes a path, for example @.items");
                    return Err(self.error(last_at, message));
                }
            };
            return Ok(Primary::Value(operand));
        }
        let (text, text_at) = arguments.remove(0);
        let text = self.comparable(text, text_at)?;
        let whole = name == "match";
        let pattern = match self.comparable(last, last_at.clone())? {
            Operand::Literal(Value::String(pattern)) => {
                let made = regex(&pattern.to_string_lossy(), whole);
                Pattern::Written(
                    made.map_err(|_| self.error(last_at, "The regular expression is not valid"))?,
                )
            }
            other => Pattern::Found(other),
        };
        Ok(Primary::Logical(Logical::Matches(Box::new(Matches {
            text,
            pattern,
            whole,
        }))))
    }

    /// All up to the closing bracket, each with its place.
    fn arguments(&mut self) -> Result<Vec<(Primary, Range<usize>)>> {
        let mut arguments = Vec::new();
        self.blanks();
        if self.take(")") {
            return Ok(arguments);
        }
        loop {
            self.blanks();
            let start = self.at;
            let argument = self.primary()?;
            arguments.push((argument, start..self.at));
            self.blanks();
            if self.take(")") {
                return Ok(arguments);
            }
            if !self.take(",") {
                return Err(self.expected(") or a comma"));
            }
        }
    }
}
