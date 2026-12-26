//! Generated trees and generated damage.

use crate::json::{Indent, JsonString, Number, Object, Value, parse, to_string, to_writer_string};
use proptest::prelude::*;

fn number() -> impl Strategy<Value = Value> {
    prop_oneof![
        "-?(0|[1-9][0-9]{0,30})(\\.[0-9]{1,20})?([eE][+-]?[0-9]{1,4})?",
        any::<f64>()
            .prop_filter("finite", |f| f.is_finite())
            .prop_map(|f| format!("{f:e}")),
        any::<i64>().prop_map(|i| i.to_string()),
    ]
    .prop_map(|text| Value::Number(Number::parse(&text).expect("generated text is a number")))
}

/// Any sequence of UTF-16 units, so lone surrogates and pairs are common.
fn string() -> impl Strategy<Value = JsonString> {
    let unit = prop_oneof![
        3 => 0x20u16..0x7F,
        1 => 0u16..0x20,
        1 => 0xD800u16..0xE000,
        1 => any::<u16>(),
    ];
    let odd = prop::collection::vec(unit, 0..12).prop_map(|units| {
        let escaped: String = units.iter().map(|u| format!("\\u{u:04X}")).collect();
        match parse(&format!("\"{escaped}\"")) {
            Ok(Value::String(s)) => {
                assert_eq!(s.encode_utf16(), units);
                s
            }
            other => panic!("{other:?}"),
        }
    });
    prop_oneof![
        3 => ".{0,40}".prop_map(JsonString::from),
        1 => odd,
        1 => prop::sample::select(vec!["a", "b", "item", "", "1", "$secret"]).prop_map(JsonString::from),
    ]
}

fn tree() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        number(),
        string().prop_map(Value::String),
    ];
    leaf.prop_recursive(6, 80, 8, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..8).prop_map(Value::Array),
            prop::collection::vec((string(), inner), 0..8)
                .prop_map(|m| Value::Object(m.into_iter().collect::<Object>())),
        ]
    })
}

fn to_serde(value: &Value) -> Option<serde_json::Value> {
    Some(match value {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => (*b).into(),
        Value::Number(n) => serde_json::from_str(n.as_str()).ok()?,
        Value::String(s) => s.as_str()?.into(),
        Value::Array(a) => a.iter().map(to_serde).collect::<Option<Vec<_>>>()?.into(),
        Value::Object(o) => {
            let mut map = serde_json::Map::new();
            for (k, v) in o.iter() {
                map.insert(k.as_str()?.to_owned(), to_serde(v)?);
            }
            map.into()
        }
    })
}

proptest! {
    // `CASES=100000` runs the long version of the spike. Failures are not written to a file.
    #![proptest_config(ProptestConfig {
        cases: std::env::var("CASES").ok().and_then(|n| n.parse().ok()).unwrap_or(4_000),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn write_then_read_gives_the_same_tree(tree in tree(), spaces in 0u8..5) {
        for indent in [Indent::Compact, Indent::Tab, Indent::Spaces(spaces)] {
            let text = to_writer_string(&tree, indent);
            let again = parse(&text).map_err(|e| TestCaseError::fail(format!("{e}: {text}")))?;
            prop_assert_eq!(&again, &tree);
            prop_assert_eq!(to_writer_string(&again, indent), text);
        }
    }

    /// Where `serde_json` can represent the tree, both must agree on it.
    #[test]
    fn agrees_with_serde_json(tree in tree()) {
        if let Some(expected) = to_serde(&tree) {
            let text = to_string(&tree);
            let theirs: serde_json::Value = serde_json::from_str(&text)
                .map_err(|e| TestCaseError::fail(format!("{e}: {text}")))?;
            prop_assert_eq!(theirs, expected);
        }
    }

    /// Damage valid text: no panic, and never accept what serde_json refuses
    /// unless the reason is one of the known differences.
    #[test]
    fn damaged_text_is_judged_like_serde_json(
        tree in tree(),
        edits in prop::collection::vec((any::<prop::sample::Index>(), "[\\[\\]{}:,\"\\\\0-9eE.+\\- \\tntu/a\u{0}]", any::<bool>()), 1..4),
    ) {
        let mut chars: Vec<char> = to_string(&tree).chars().collect();
        for (at, with, insert) in edits {
            let c = with.chars().next().unwrap_or(' ');
            let i = at.index(chars.len());
            if insert { chars.insert(i, c) } else { chars[i] = c }
        }
        let text: String = chars.into_iter().collect();
        let ours = parse(&text);
        let theirs = serde_json::from_str::<serde_json::Value>(&text);
        match (&ours, &theirs) {
            (Ok(_), Ok(_)) | (Err(_), Err(_)) => {}
            (Err(e), Ok(_)) => prop_assert!(false, "we refuse {text}: {e}"),
            (Ok(tree), Err(e)) => prop_assert!(to_serde(tree).is_none(), "we accept {text}: {e}"),
        }
        if let Err(e) = ours {
            prop_assert!(e.offset <= text.len());
        }
    }

    #[test]
    fn random_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..200)) {
        let _ = crate::json::from_bytes(&bytes);
    }
}
