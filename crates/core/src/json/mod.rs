//! Lossless JSON tree for Postman documents.
//!
//! Compared with `serde_json::Value` it keeps the exact number text (`1E5`,
//! `1.0`, 25 digits), duplicate keys, key order and lone surrogates
//! (`"\ud800"`). It accepts exactly what `JSON.parse` accepts, plus what
//! Postman's `liquid-json` adds: one leading byte order mark.
//!
//! Only the escape form inside strings is not kept: `"\u00e9\/"` is written
//! back as `"é/"`, the same as `JSON.stringify` does.
//!
//! Files are read with [`from_bytes`]: UTF-8 with or without a mark, and
//! UTF-16 with or without a mark. Invalid UTF-8 becomes U+FFFD and is reported
//! by [`decode`]. Nesting is limited to [`DEFAULT_MAX_DEPTH`] levels.

mod decode;
mod parse;
mod string;
mod value;
mod write;

#[cfg(test)]
mod tests;

pub use decode::{Decoded, Encoding, decode};
pub use parse::{DEFAULT_MAX_DEPTH, ErrorKind, ParseError, ParseOptions, parse, parse_with};
pub use string::JsonString;
pub use value::{Number, Object, Value};
pub use write::{Indent, object_to_writer_string, to_string, to_writer_string};

/// Decode bytes of a file and parse them in one step.
pub fn from_bytes(bytes: &[u8]) -> Result<Value, ParseError> {
    let decoded = decode(bytes);
    let options = ParseOptions {
        // Only one mark is allowed, and `decode` may have removed it already.
        allow_mark: !decoded.had_mark,
        ..ParseOptions::default()
    };
    parse_with(&decoded.text, options)
}
