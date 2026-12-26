use json_tree::{
    Encoding, ErrorKind, Indent, JsonString, Number, Object, ParseOptions, Value, decode,
    from_bytes, parse, parse_with, to_string, to_writer_string,
};

/// Text that must come back byte for byte in compact form.
fn same(text: &str) {
    let tree = parse(text).unwrap_or_else(|e| panic!("{text}: {e}"));
    assert_eq!(to_string(&tree), text);
}

#[test]
fn keeps_what_serde_json_loses() {
    for text in [
        "1E5",
        "1.0",
        "-0",
        "-0.0",
        "1e400",
        "0.1e-7",
        "1e+5",
        "1234567890123456789012345",
        r#"{"a":1,"a":2}"#,
        r#"{"b":1,"2":1,"1":1,"":0}"#,
        r#""\ud800""#,
        r#""\udc00\ud800""#,
        r#""a\ud83db""#,
        r#""\ud800\\u0041""#,
        r#"{"\ud800":"\udfff"}"#,
        r#"{"$serde_json::private::Number":"1"}"#,
        r#"[null,true,false,[],{},""]"#,
        "\"\u{2028}\u{1F600}\u{0}\""
            .replace('\u{0}', "\\u0000")
            .as_str(),
    ] {
        same(text);
    }
}

#[test]
fn escape_form_follows_json_stringify() {
    let tree = parse(r#""\u00e9\/\ud83d\ude00\u0007\b\f\n\r\t\u007f""#).unwrap();
    assert_eq!(to_string(&tree), "\"é/😀\\u0007\\b\\f\\n\\r\\t\u{7f}\"");
}

#[test]
fn accepts_one_mark_only() {
    let mark = "\u{FEFF}";
    assert!(parse(&format!("{mark}{{}}")).is_ok());
    assert!(parse(&format!("{mark}{mark}{{}}")).is_err());
    assert!(from_bytes(b"\xEF\xBB\xBF{}").is_ok());
    assert!(from_bytes(b"\xEF\xBB\xBF\xEF\xBB\xBF{}").is_err());
    // A mark that was decoded as Latin-1 and saved again.
    assert!(from_bytes("\u{EF}\u{BB}\u{BF}{}".as_bytes()).is_ok());
}

#[test]
fn reads_utf16_with_and_without_mark() {
    let text = "{\"é😀\":[1.0]}";
    let le: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let be: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
    for (mark, body, encoding) in [
        (&[0xFF, 0xFE][..], &le, Encoding::Utf16Le),
        (&[0xFE, 0xFF][..], &be, Encoding::Utf16Be),
        (&[][..], &le, Encoding::Utf16Le),
        (&[][..], &be, Encoding::Utf16Be),
    ] {
        let bytes = [mark, body].concat();
        assert_eq!(decode(&bytes).encoding, encoding);
        assert_eq!(to_string(&from_bytes(&bytes).unwrap()), text);
    }
    // A lone surrogate stored directly in UTF-16.
    let raw: Vec<u8> = [0x22u16, 0xD800, 0x22]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_eq!(to_string(&from_bytes(&raw).unwrap()), r#""\ud800""#);
}

#[test]
fn invalid_utf8_is_replaced_and_reported() {
    let decoded = decode(b"\"a\xFFb\"");
    assert!(decoded.had_invalid_bytes);
    assert_eq!(parse(&decoded.text).unwrap(), Value::string("a\u{FFFD}b"));
}

#[test]
fn errors_name_line_and_column() {
    let cases = [
        ("", ErrorKind::UnexpectedEnd, 1, 1),
        ("{\n  \"é\": 1,\n}", ErrorKind::ExpectedKey('}'), 3, 1),
        ("{\"é\": x}", ErrorKind::UnexpectedCharacter('x'), 1, 7),
        ("[1,]", ErrorKind::UnexpectedCharacter(']'), 1, 4),
        ("[01]", ErrorKind::UnexpectedCharacter('1'), 1, 3),
        ("[1.]", ErrorKind::InvalidNumber, 1, 4),
        ("[-]", ErrorKind::InvalidNumber, 1, 3),
        ("\"\t\"", ErrorKind::ControlCharacterInString, 1, 2),
        ("\"\\x\"", ErrorKind::InvalidEscape, 1, 3),
        ("\"\\ud8\"", ErrorKind::InvalidEscape, 1, 6),
        ("{} {}", ErrorKind::TextAfterEnd, 1, 4),
        ("// c\n{}", ErrorKind::UnexpectedCharacter('/'), 1, 1),
        ("[1", ErrorKind::UnexpectedEnd, 1, 3),
    ];
    for (text, kind, line, column) in cases {
        let error = parse(text).expect_err(text);
        assert_eq!(
            (error.kind, error.line, error.column),
            (kind, line, column),
            "{text}"
        );
    }
}

fn nested(depth: usize) -> String {
    "[".repeat(depth) + &"]".repeat(depth)
}

#[test]
fn depth_limit_is_exact() {
    let options = ParseOptions {
        max_depth: 200,
        ..Default::default()
    };
    assert!(parse_with(&nested(200), options).is_ok());
    let error = parse_with(&nested(201), options).unwrap_err();
    assert_eq!((error.kind, error.column), (ErrorKind::TooDeep(200), 201));
    // An attack file must fail fast and must not use the call stack.
    assert!(parse(&"[".repeat(5_000_000)).is_err());
    assert!(parse(&"{\"a\":".repeat(1_000_000)).is_err());
}

/// Drop, clone and compare are recursive. At the default limit they must fit in
/// half of the 2 MB that threads get, also in a debug build.
#[test]
fn default_depth_is_safe_on_a_small_stack() {
    let work = || {
        let text = "{\"a\":[".repeat(500) + &"]}".repeat(500);
        let tree = parse(&text).unwrap();
        let copy = tree.clone();
        assert!(tree == copy);
        assert_eq!(to_string(&copy), text);
        drop(tree);
    };
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(work)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn object_edits_keep_order_and_duplicates() {
    let mut tree = parse(r#"{"a":1,"b":2,"a":3,"c":4}"#).unwrap();
    let object = tree.as_object_mut().unwrap();
    assert_eq!(object.get("a"), Some(&Value::Number(Number::from(3))));
    object.set("a", Value::Null);
    object.set("d", Value::Bool(true));
    assert_eq!(to_string(&tree), r#"{"a":1,"b":2,"a":null,"c":4,"d":true}"#);
    // Removing must not bring the first duplicate back.
    assert!(tree.as_object_mut().unwrap().remove("a") == Some(Value::Null));
    assert_eq!(to_string(&tree), r#"{"b":2,"c":4,"d":true}"#);
}

#[test]
fn numbers_only_from_valid_text() {
    assert_eq!(Number::parse("1E5").unwrap().as_f64(), 100_000.0);
    for bad in [
        "",
        " 1",
        "1 ",
        "+1",
        "01",
        "1.",
        ".5",
        "NaN",
        "0x10",
        "\u{FEFF}1",
    ] {
        assert!(Number::parse(bad).is_none(), "{bad:?}");
    }
}

#[test]
fn debug_output_never_shows_content() {
    let tree = parse(r#"{"token":"s3cret","n":[12345]}"#).unwrap();
    assert_eq!(format!("{tree:?}"), "Object(2 members)");
    let object = tree.as_object().unwrap();
    assert!(!format!("{:?}", object.iter().collect::<Vec<_>>()).contains("s3cret"));
}

#[test]
fn indented_layout() {
    let tree = parse(r#"{"a":[1,{"b":[]}],"c":{}}"#).unwrap();
    assert_eq!(
        to_writer_string(&tree, Indent::Tab),
        "{\n\t\"a\": [\n\t\t1,\n\t\t{\n\t\t\t\"b\": []\n\t\t}\n\t],\n\t\"c\": {}\n}"
    );
}

#[test]
fn lone_surrogates_are_visible_but_never_panic() {
    let Value::String(s) = parse(r#""x\ud800y\udc00""#).unwrap() else {
        panic!()
    };
    assert_eq!(s.as_str(), None);
    assert_eq!(s.to_string_lossy(), "x\u{FFFD}y\u{FFFD}");
    assert_eq!(s.encode_utf16(), [0x78, 0xD800, 0x79, 0xDC00]);
    assert_ne!(s, JsonString::new("x\u{FFFD}y\u{FFFD}"));
    let mut object = Object::new();
    object.push(s, Value::Null);
    assert_eq!(
        to_string(&Value::Object(object)),
        r#"{"x\ud800y\udc00":null}"#
    );
}
