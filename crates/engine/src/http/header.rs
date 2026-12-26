//! An ordered list of header fields. It keeps order, letter case and duplicates as typed.

use crate::http::error::{EngineError, ErrorKind, Result, Stage};

/// Who added a field. The preview shows it, and redirects need it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    User,
    /// Added by the Authorization tab. Never sent to another origin.
    Auth,
    Automatic,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    /// Raw bytes. See [`Field::new`] for how text becomes bytes.
    pub value: Vec<u8>,
    pub origin: Origin,
}

/// No values in debug output: they can be secrets.
impl std::fmt::Debug for Field {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: <{} bytes>", self.name, self.value.len())
    }
}

impl Field {
    /// Text is sent as UTF-8, like in curl. (Postman sends Latin-1 when the request has no body
    /// and UTF-8 when it has a text body, and refuses characters beyond Latin-1.)
    pub fn new(name: impl Into<String>, value: &str, origin: Origin) -> Self {
        Self {
            name: name.into(),
            value: value.as_bytes().to_vec(),
            origin,
        }
    }

    /// A field as it was received.
    pub fn received(name: impl Into<String>, value: Vec<u8>) -> Self {
        Self {
            name: name.into(),
            value,
            origin: Origin::Automatic,
        }
    }

    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }

    pub fn text(&self) -> String {
        decode_text(&self.value)
    }
}

/// UTF-8 when it is valid, else Latin-1.
pub fn decode_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|b| char::from(*b)).collect(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeaderList(Vec<Field>);

impl HeaderList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Field> {
        self.0.iter()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn push(&mut self, field: Field) {
        self.0.push(field);
    }

    pub fn push_before_auth(&mut self, field: Field) {
        let at = self.0.iter().position(|f| f.origin == Origin::Auth);
        self.0.insert(at.unwrap_or(self.0.len()), field);
    }

    /// Puts an automatic field before the automatic `Content-Length` and `Cookie` at the end.
    pub fn push_before_length(&mut self, field: Field) {
        let is_tail =
            |f: &Field| f.origin == Origin::Automatic && (f.is("content-length") || f.is("cookie"));
        let tail = self.0.iter().rev().take_while(|f| is_tail(f)).count();
        self.0.insert(self.0.len() - tail, field);
    }

    pub fn contains(&self, name: &str) -> bool {
        self.0.iter().any(|f| f.is(name))
    }

    pub fn get(&self, name: &str) -> Option<&Field> {
        self.0.iter().find(|f| f.is(name))
    }

    pub fn get_text(&self, name: &str) -> Option<String> {
        self.get(name).map(Field::text)
    }

    pub fn remove(&mut self, name: &str) {
        self.0.retain(|f| !f.is(name));
    }

    pub fn retain(&mut self, keep: impl FnMut(&Field) -> bool) {
        self.0.retain(keep);
    }

    /// Replaces the first field of that name in place and drops the others, or appends.
    pub fn set(&mut self, field: Field) {
        let Some(first) = self.0.iter().position(|f| f.is(&field.name)) else {
            self.0.push(field);
            return;
        };
        let name = field.name.clone();
        self.0[first].value = field.value;
        self.0[first].origin = field.origin;
        let mut index = 0;
        self.0.retain(|f| {
            index += 1;
            index - 1 == first || !f.is(&name)
        });
    }

    /// CR, LF or NUL would let a variable add a header or a second request. A name must be a
    /// token (RFC 9110), otherwise the server reads another name than the one shown.
    pub fn check(&self) -> Result<()> {
        for field in &self.0 {
            if field.name.is_empty() || !field.name.bytes().all(is_token) {
                return Err(EngineError::new(
                    Stage::Prepare,
                    ErrorKind::InvalidInput,
                    format!("Invalid header name {:?}", field.name),
                ));
            }
            let problem = if field.value.iter().any(|b| matches!(b, b'\r' | b'\n' | 0)) {
                "a line break or a NUL character"
            } else if field
                .value
                .iter()
                .any(|b| *b != b'\t' && b.is_ascii_control())
            {
                "a control character"
            } else {
                continue;
            };
            return Err(EngineError::new(
                Stage::Prepare,
                ErrorKind::InvalidInput,
                format!("The value of header \"{}\" contains {problem}", field.name),
            ));
        }
        Ok(())
    }
}

impl FromIterator<Field> for HeaderList {
    fn from_iter<T: IntoIterator<Item = Field>>(iter: T) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl<'a> IntoIterator for &'a HeaderList {
    type Item = &'a Field;
    type IntoIter = std::slice::Iter<'a, Field>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

pub fn is_token(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

pub fn check_method(method: &str) -> Result<()> {
    if method.is_empty() || !method.bytes().all(is_token) {
        return Err(EngineError::new(
            Stage::Prepare,
            ErrorKind::InvalidInput,
            format!("Invalid method {method:?}"),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn set_replaces_in_place() {
        let mut list: HeaderList = [("A", "1"), ("b", "2"), ("a", "3"), ("C", "4")]
            .into_iter()
            .map(|(n, v)| Field::new(n, v, Origin::User))
            .collect();
        list.set(Field::new("a", "9", Origin::Automatic));
        let names: Vec<_> = list.iter().map(|f| (f.name.as_str(), f.text())).collect();
        assert_eq!(
            names,
            [("A", "9".into()), ("b", "2".into()), ("C", "4".into())]
        );
    }

    #[test]
    fn refuses_injection() {
        for (name, value) in [
            ("X", "a\r\nY: b"),
            ("X", "a\0"),
            ("X: y", "a"),
            ("X ", "a"),
            ("", ""),
            ("X", "\u{1b}"),
        ] {
            let list: HeaderList = [Field::new(name, value, Origin::User)]
                .into_iter()
                .collect();
            assert!(list.check().is_err());
        }
    }
}
