//! What a file or a pasted text is, and how a bad one is refused.

#[cfg(unix)]
use std::io::ErrorKind;

use api_core::error::AppError;
use api_formats::import::{
    CollectionVersion, Content, IMPORT_BROKEN, IMPORT_TOO_LARGE, IMPORT_UNKNOWN, ImportError,
    Limits, Unsupported, from_bytes, from_file, from_text,
};
use api_formats::variables::FileScope;

use crate::{collection, parse, read, v2_0, v2_1, variables};

fn unsupported(text: &str) -> Unsupported {
    match read(text) {
        Err(ImportError::Unsupported(kind)) => kind,
        other => panic!("{text}\n{other:?}"),
    }
}

#[test]
fn a_collection_is_told_by_its_schema() {
    let with = |schema: &str| format!(r#"{{"info":{{"name":"C","schema":"{schema}"}},"item":[]}}"#);
    for (schema, version) in [
        (
            "https://schema.getpostman.com/json/collection/v2.1.0/collection.json",
            "2.1",
        ),
        (
            "http://schema.getpostman.com/json/collection/v2.1.0/",
            "2.1",
        ),
        (
            "https://schema.postman.com/json/collection/v2.1.0/collection.json",
            "2.1",
        ),
        (
            "https://schema.getpostman.com/json/draft-07/collection/v2.1.0/collection.json",
            "2.1",
        ),
        (
            "https://schema.getpostman.com/json/collection/v2.0.0/collection.json",
            "2.0",
        ),
        (
            "https://schema.getpostman.com/json/collection/v2.0.0-rc.1/collection.json",
            "2.0",
        ),
        (
            "https://schema.getpostman.com/collection/v2/collection.json",
            "2.0",
        ),
    ] {
        let expected = match version {
            "2.1" => (CollectionVersion::V2_1, "Collection v2.1"),
            _ => (CollectionVersion::V2_0, "Collection v2.0"),
        };
        let found = read(&with(schema)).unwrap();
        assert_eq!(found.label(), expected.1, "{schema}");
        assert_eq!(found.title(), "C");
        assert_eq!(collection(&with(schema)).version(), expected.0);
    }
    for (schema, kind) in [
        (
            "https://schema.getpostman.com/json/collection/v1.0.0/",
            Unsupported::CollectionV1,
        ),
        (
            "https://schema.getpostman.com/json/collection/v3.0.0/",
            Unsupported::CollectionV3,
        ),
        (
            "https://schema.getpostman.com/json/collection/v2.2.0/collection.json",
            Unsupported::NewerCollection("2.2.0".into()),
        ),
        (
            "https://schema.getpostman.com/json/collection/v4/x",
            Unsupported::NewerCollection("4".into()),
        ),
    ] {
        assert_eq!(unsupported(&with(schema)), kind, "{schema}");
    }
    // Somebody else's address says nothing about the version.
    let error = read(&with(
        "https://postman.com.evil.test/json/collection/v2.1.0/",
    ))
    .unwrap_err();
    assert!(matches!(&error, ImportError::Shape { path, .. } if path == "info.schema"));
}

#[test]
fn the_answers_of_the_postman_api_are_files_too() {
    let inside = v2_1("", "[]");
    let file = collection(&format!(r#"{{"collection":{inside}}}"#));
    assert_eq!(*file.doc(), parse(&inside));

    let environment =
        r#"{"id":"1","name":"E","values":[],"_postman_variable_scope":"environment"}"#;
    let file = variables(&format!(r#"{{"environment":{environment}}}"#));
    assert_eq!(file.into_value(), parse(environment));
    // The API leaves the scope out. Then the member around it tells the kind, also when the
    // environment is empty or a value is held back.
    for rows in ["[]", r#"[{"key":"a","type":"secret","enabled":true}]"#] {
        let inside = format!(r#"{{"id":"1","name":"E","values":{rows},"isPublic":false}}"#);
        let file = variables(&format!(r#"{{"environment":{inside}}}"#));
        assert_eq!(file.scope(), FileScope::Environment);
        assert_eq!(file.into_value(), parse(&inside));
    }
    // A place starts at the top of the file.
    for (text, place) in [
        (
            format!(r#"{{"collection":{}}}"#, v2_1("", "[{},1]")),
            "collection.item[1]",
        ),
        (
            r#"{"environment":{"values":[{},2]}}"#.to_owned(),
            "environment.values[1]",
        ),
    ] {
        let error = read(&text).unwrap_err();
        assert!(
            matches!(&error, ImportError::Shape { path, .. } if path == place),
            "{error}"
        );
    }
    // With another member next to it, it is something else, and nothing is thrown away.
    let text = format!(r#"{{"collection":{inside},"other":1}}"#);
    assert_eq!(read(&text), Err(ImportError::Unknown));
}

#[test]
fn environments_and_globals_are_told_apart() {
    for (scope, label, expected) in [
        ("environment", "Environment", FileScope::Environment),
        ("globals", "Globals", FileScope::Globals),
    ] {
        let text = format!(
            r#"{{"name":"N","values":[{{"key":"a","value":"1"}}],"_postman_variable_scope":"{scope}"}}"#
        );
        let found = read(&text).unwrap();
        assert_eq!((found.label(), &*found.title()), (label, "N"));
        let file = variables(&text);
        assert_eq!((file.scope(), file.rows().len()), (expected, 1));
    }
    // From before 2016, without a scope.
    let old = r#"{"id":"x","name":"Old","values":[{"key":"a","value":"1","type":"text","enabled":true}],"timestamp":1450000000000,"synced":false}"#;
    let file = variables(old);
    assert_eq!(file.scope(), FileScope::Environment);
    assert_eq!(file.into_value(), parse(old));
    // This could be anything.
    for text in [
        r#"{"name":"x","values":[]}"#,
        r#"{"name":"x","values":[1,2]}"#,
        r#"{"name":"x","values":[{"key":"a"}]}"#,
        r#"{"values":[{"key":"a","value":"1"}]}"#,
    ] {
        assert_eq!(read(text), Err(ImportError::Unknown), "{text}");
    }
}

#[test]
fn known_formats_that_cannot_be_imported_are_named() {
    for (text, kind) in [
        (
            r#"{"id":"1","name":"old","order":["2"],"requests":[{"id":"2","url":"x"}]}"#,
            Unsupported::CollectionV1,
        ),
        (
            r#"{"version":1,"collections":[],"environments":[],"headerPresets":[],"globals":[]}"#,
            Unsupported::DataDump,
        ),
        (
            "$kind: collection\nname: Users\n",
            Unsupported::CollectionV3,
        ),
        (
            "# yaml-language-server: $schema=https://schema.postman.com/x\n$kind: http-request\nurl: x\n",
            Unsupported::CollectionV3,
        ),
        (
            r#"{"$kind":"collection","name":"x"}"#,
            Unsupported::CollectionV3,
        ),
        (
            r#"{"openapi":"3.1.0","info":{"title":"x","version":"1"},"paths":{}}"#,
            Unsupported::OpenApi,
        ),
        (
            r#"{"swagger":"2.0","info":{"title":"x"},"paths":{}}"#,
            Unsupported::OpenApi,
        ),
        ("openapi: 3.0.3\ninfo:\n  title: x\n", Unsupported::OpenApi),
        ("---\n# comment\nswagger: \"2.0\"\n", Unsupported::OpenApi),
        (
            r#"{"log":{"version":"1.2","creator":{},"entries":[]}}"#,
            Unsupported::Har,
        ),
        (
            r#"{"_type":"export","__export_format":4,"resources":[]}"#,
            Unsupported::Insomnia,
        ),
        (
            "type: collection.insomnia.rest/5.0\nname: x\n",
            Unsupported::Insomnia,
        ),
    ] {
        let error = read(text).unwrap_err();
        assert_eq!(error, ImportError::Unsupported(kind), "{text}");
        assert!(error.to_string().ends_with('.'));
    }
    let zip = from_bytes(b"PK\x03\x04\x14\x00rest", &Limits::default());
    assert_eq!(zip, Err(ImportError::Unsupported(Unsupported::ZipArchive)));
}

#[test]
fn everything_else_is_not_known() {
    for text in [
        "{}",
        "[]",
        "[{}]",
        "hello",
        "GET https://a.test",
        "<html></html>",
        "name: x\n",
        "curly",
        r#"{"name":"package","version":"1.0.0","scripts":{}}"#,
        r#"{"info":{"title":"x"},"item":[]"#,
    ] {
        match read(text) {
            Err(ImportError::Unknown) => {}
            // `{` at the start has to be JSON.
            Err(ImportError::Json(_)) if text.starts_with('{') => {}
            other => panic!("{text}: {other:?}"),
        }
    }
    for text in ["", "  \r\n\t ", "\u{feff}", "\u{feff} \n"] {
        assert_eq!(read(text), Err(ImportError::Empty), "{text:?}");
        assert_eq!(
            from_bytes(text.as_bytes(), &Limits::default()),
            Err(ImportError::Empty)
        );
    }
}

#[test]
fn broken_json_is_refused_with_line_and_column() {
    let error = read("{\n  \"info\": {\n    \"name\": \"é\" x\n").unwrap_err();
    assert_eq!(error.position(), Some((3, 17)));
    assert_eq!(error.code(), IMPORT_BROKEN);
    let message = error.to_string();
    assert!(message.starts_with("This is not valid JSON. "), "{message}");
    assert!(
        message.contains("line 3") && message.contains("column 17"),
        "{message}"
    );

    // A file of Postman that lost its start or its end is broken, not unknown.
    let whole = v2_1("", "[]");
    for part in [&whole[1..], &whole[..whole.len() - 1]] {
        assert!(matches!(read(part), Err(ImportError::Json(_))), "{part}");
    }
    // Too deep to be read at all.
    let deep = v2_1("", &format!("{}{}", "[".repeat(2_000), "]".repeat(2_000)));
    let error = read(&deep).unwrap_err();
    assert!(error.to_string().contains("1000 levels"), "{error}");
}

#[test]
fn a_wrong_shape_is_refused_with_its_place() {
    let schema =
        r#""schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json""#;
    for (text, place) in [
        (format!(r#"{{"info":{{{schema}}},"item":[]}}"#), "info.name"),
        (
            format!(r#"{{"info":{{"name":7,{schema}}},"item":[]}}"#),
            "info.name",
        ),
        (format!(r#"{{"info":{{"name":"C",{schema}}}}}"#), "item"),
        (v2_1("", "{}"), "item"),
        (v2_1("", "null"), "item"),
        (v2_1("", "[{},null]"), "item[1]"),
        (
            v2_1("", r#"[{},{"item":[{"item":[]},{"item":[{},"x"]}]}]"#),
            "item[1].item[1].item[1]",
        ),
        (
            r#"{"info":{"name":"C"},"item":[]}"#.to_owned(),
            "info.schema",
        ),
        (
            r#"{"name":"E","values":{},"_postman_variable_scope":"environment"}"#.to_owned(),
            "values",
        ),
        (
            r#"{"name":"E","_postman_variable_scope":"environment"}"#.to_owned(),
            "values",
        ),
        (
            r#"{"values":[{},[]],"_postman_variable_scope":"globals"}"#.to_owned(),
            "values[1]",
        ),
        (
            r#"{"values":[],"_postman_variable_scope":"collection"}"#.to_owned(),
            "_postman_variable_scope",
        ),
        (
            r#"{"values":[],"_postman_variable_scope":null}"#.to_owned(),
            "_postman_variable_scope",
        ),
    ] {
        match read(&text) {
            Err(error @ ImportError::Shape { .. }) => {
                assert!(
                    error
                        .to_string()
                        .ends_with(&format!("Look at \"{place}\".")),
                    "{error}"
                );
            }
            other => panic!("{text}\n{other:?}"),
        }
    }
}

#[test]
fn an_environment_without_a_name_is_accepted() {
    let found = read(r#"{"values":[],"_postman_variable_scope":"globals"}"#).unwrap();
    assert_eq!(found.title(), "Untitled");
    // A collection has to have a name, but it can be empty.
    let found = read(&v2_1("", "[]").replace("\"C\"", "\" \"")).unwrap();
    assert_eq!(found.title(), "Untitled");
}

#[test]
fn names_on_the_screen_are_one_line_and_the_real_ones_stay() {
    let text = v2_1("", "[]").replace("\"C\"", r#""a\nb\u202ec""#);
    assert_eq!(read(&text).unwrap().title(), "a bc");
    let mut file = collection(&text);
    assert_eq!(file.name(), "a\nb\u{202e}c");
    file.set_name("Copy");
    assert_eq!(file.name(), "Copy");
    assert_eq!(
        *file.doc(),
        parse(&v2_1("", "[]").replace("\"C\"", "\"Copy\""))
    );
}

#[test]
fn all_encodings_of_real_files_are_read() {
    let text = v2_1("", r#"[{"name":"é 日本 😀"}]"#);
    let utf16 = |big: bool| -> Vec<u8> {
        let bytes = |unit: u16| {
            if big {
                unit.to_be_bytes()
            } else {
                unit.to_le_bytes()
            }
        };
        text.encode_utf16().flat_map(bytes).collect()
    };
    let marked = |mark: &[u8], rest: Vec<u8>| [mark, &rest].concat();
    for bytes in [
        text.clone().into_bytes(),
        marked(b"\xef\xbb\xbf", text.clone().into_bytes()),
        utf16(false),
        utf16(true),
        marked(b"\xff\xfe", utf16(false)),
        marked(b"\xfe\xff", utf16(true)),
    ] {
        let found = from_bytes(&bytes, &Limits::default()).unwrap();
        assert!(!found.replaced_bytes);
        let Content::Collection(file) = found.content else {
            panic!("no collection")
        };
        assert_eq!(*file.doc(), parse(&text));
    }
    // One mark is allowed, two are not.
    let twice = from_bytes(
        &marked(b"\xef\xbb\xbf\xef\xbb\xbf", text.into_bytes()),
        &Limits::default(),
    );
    assert_eq!(twice.unwrap_err().position(), Some((1, 1)));

    // Bytes that are no text are replaced, and the summary can say so.
    let mut bytes = v2_1("", r#"[{"name":"caf#"}]"#).into_bytes();
    let at = bytes.iter().position(|byte| *byte == b'#').unwrap();
    bytes[at] = 0xe9;
    let found = from_bytes(&bytes, &Limits::default()).unwrap();
    assert!(found.replaced_bytes);
}

#[test]
fn limits_stop_a_file_before_it_takes_memory() {
    let items = |count: usize| {
        v2_1(
            "",
            &format!("[{}]", vec![r#"{"name":"a"}"#; count].join(",")),
        )
    };
    let text = items(3);
    let exact = Limits {
        bytes: text.len() as u64,
        values: 11,
        rows: 3,
    };
    assert!(
        from_text(&text, &exact).is_ok(),
        "{:?}",
        from_text(&text, &exact)
    );

    let error = from_text(
        &text,
        &Limits {
            bytes: exact.bytes - 1,
            ..exact
        },
    )
    .unwrap_err();
    assert!(matches!(error, ImportError::TooLarge { limit, .. } if limit == exact.bytes - 1));
    let error = from_text(&text, &Limits { rows: 2, ..exact }).unwrap_err();
    assert_eq!(error, ImportError::TooManyRows { limit: 2 });
    let error = from_text(
        &text,
        &Limits {
            values: 10,
            ..exact
        },
    )
    .unwrap_err();
    assert_eq!(error, ImportError::TooManyValues { limit: 10 });
    assert_eq!(error.code(), IMPORT_TOO_LARGE);

    // Examples and variables become rows too.
    let text = v2_1(r#""variable":[{},{}],"#, r#"[{"response":[{},{}]}]"#);
    let limits = |rows| Limits {
        rows,
        ..Limits::default()
    };
    assert!(from_text(&text, &limits(5)).is_ok());
    assert!(from_text(&text, &limits(4)).is_err());
    let text = r#"{"values":[{},{}],"_postman_variable_scope":"globals"}"#;
    assert!(from_text(text, &limits(2)).is_ok());
    assert!(from_text(text, &limits(1)).is_err());

    // Commas and brackets inside a text are no values, also after an escaped quote.
    let text = v2_1("", r#"[{"name":"\",[{,[{,[{,[{\\"}]"#);
    assert!(
        from_text(
            &text,
            &Limits {
                values: 7,
                ..Limits::default()
            }
        )
        .is_ok()
    );

    let sizes = ImportError::TooLarge {
        bytes: 104_857_601,
        limit: 104_857_600,
    };
    assert_eq!(
        sizes.to_string(),
        "This is too large: 101 MB. Up to 100 MB can be imported at once."
    );
    let rows = ImportError::TooManyRows { limit: 200_000 };
    assert!(
        rows.to_string().contains("more than 200,000 folders"),
        "{rows}"
    );
}

#[test]
fn a_curl_command_is_recognised_where_it_starts() {
    for text in [
        "curl https://a.test/x",
        "  \n$ curl https://a.test/x",
        "curl.exe https://a.test/x",
    ] {
        let found = read(text).unwrap();
        assert_eq!(
            (found.label(), &*found.title()),
            ("cURL command", "https://a.test/x")
        );
    }
    let error = read("curl https://a.test \\\n  -H 'Accept: x").unwrap_err();
    assert_eq!(error.position().map(|(line, _)| line), Some(2), "{error}");
    assert_eq!(error.code(), IMPORT_BROKEN);
}

#[test]
fn the_name_of_a_file_does_not_matter() {
    let folder = tempfile::tempdir().unwrap();
    let write = |name: &str, content: &[u8]| {
        let path = folder.path().join(name);
        std::fs::write(&path, content).unwrap();
        path
    };
    let read = |path: &std::path::Path| from_file(path, &Limits::default());

    let path = write(
        "globals.postman_environment.json",
        v2_0("", "[]").as_bytes(),
    );
    assert_eq!(read(&path).unwrap().label(), "Collection v2.0");
    let path = write(
        "collection.txt",
        br#"{"values":[],"_postman_variable_scope":"environment"}"#,
    );
    assert_eq!(read(&path).unwrap().label(), "Environment");
    let path = write("request.sh", b"curl https://a.test");
    assert_eq!(read(&path).unwrap().label(), "cURL command");
}

#[cfg(unix)]
#[test]
fn only_real_files_are_read() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let folder = tempfile::tempdir().unwrap();
    let at = |name: &str| folder.path().join(name);
    let limits = Limits::default();
    let kind = |name: &str| match from_file(&at(name), &limits) {
        Err(ImportError::Read(kind)) => kind,
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!(kind("missing.json"), ErrorKind::NotFound);
    std::fs::create_dir(at("folder.json")).unwrap();
    assert_eq!(kind("folder.json"), ErrorKind::InvalidInput);

    // A named pipe without a writer would block for ever.
    let made = std::process::Command::new("mkfifo")
        .arg(at("pipe.json"))
        .status()
        .unwrap();
    assert!(made.success());
    assert_eq!(kind("pipe.json"), ErrorKind::InvalidInput);

    std::fs::write(at("a.json"), v2_1("", "[]")).unwrap();
    symlink(at("a.json"), at("link.json")).unwrap();
    // The user chose the link in a dialog, so it is followed.
    assert!(from_file(&at("link.json"), &limits).is_ok());

    let error = from_file(
        &at("a.json"),
        &Limits {
            bytes: 10,
            ..limits
        },
    )
    .unwrap_err();
    // The size of the file, and not only how much was read.
    let size = v2_1("", "[]").len() as u64;
    assert_eq!(
        error,
        ImportError::TooLarge {
            bytes: size,
            limit: 10
        }
    );

    std::fs::set_permissions(at("a.json"), std::fs::Permissions::from_mode(0o000)).unwrap();
    assert_eq!(kind("a.json"), ErrorKind::PermissionDenied);
}

/// The size is checked again after reading: a program can still be writing the file.
#[test]
fn a_file_that_grows_stops_at_the_limit() {
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.json");
    let limits = Limits {
        // No size that the file ever has.
        bytes: 1_000_050,
        ..Limits::default()
    };
    let grew = (0..5_000).any(|_| {
        std::fs::write(&path, "[").unwrap();
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut file = std::fs::File::options().append(true).open(&path).unwrap();
                let block = vec![b' '; 100_000];
                // The end is only there for the case that nobody stops it.
                for _ in 0..1_000 {
                    if done.load(Ordering::SeqCst) {
                        break;
                    }
                    file.write_all(&block).unwrap();
                }
            });
            let grew = match from_file(&path, &limits) {
                // Reading stopped one byte after the limit. Another number means that the file was
                // too large before it was read.
                Err(ImportError::TooLarge { bytes, limit }) => bytes == limit + 1,
                Err(ImportError::Json(_)) => false,
                other => panic!("{other:?}"),
            };
            done.store(true, Ordering::SeqCst);
            grew
        })
    });
    assert!(grew, "no file grew while it was read");
}

#[test]
fn errors_become_messages_of_the_app() {
    let error = AppError::from(read("x").unwrap_err());
    assert_eq!(error.code, IMPORT_UNKNOWN);
    assert!(
        error.message.starts_with("This is not a collection"),
        "{}",
        error.message
    );
}

#[test]
fn debug_output_and_errors_hold_no_values() {
    let auth = r#"{"type":"bearer","bearer":[{"key":"token","value":"SECRET"}]}"#;
    let text = v2_1(
        r#""variable":[{"key":"k","value":"SECRET"}],"#,
        &format!(r#"[{{"request":{{"url":"https://a.test?k=SECRET","auth":{auth}}}}}]"#),
    );
    let environment = r#"{"name":"E","values":[{"key":"k","value":"SECRET"}],"_postman_variable_scope":"environment"}"#;
    let command =
        "curl -u user:SECRET -H 'X: SECRET' 'https://u:SECRET@a.test/x?k=SECRET#SECRET' -d SECRET";
    for text in [text.as_str(), environment, command] {
        let found = read(text).unwrap();
        let output = format!("{found:?} {}", found.title());
        assert!(!output.contains("SECRET"), "{output}");
    }
    // The path of an address can hold a token, and a host can come from a variable.
    let output = format!("{:?}", read("curl https://a.test/botSECRET/x").unwrap());
    assert!(!output.contains("SECRET"), "{output}");
    let hosts = v2_1(
        r#""variable":[{"key":"k","value":"SECRET"}],"#,
        r#"[{"request":"https://{{k}}.test/{{a-{{k}}}}"}]"#,
    );
    let preview = collection(&hosts).preview(&Default::default());
    assert_eq!(preview.used_variables[0].variables[0].name, "a-SECRET");
    assert!(!format!("{preview:?}").contains("SECRET"), "{preview:?}");
    let broken = text.replacen("\"SECRET\"", "\"SECRET\" SECRET", 1);
    let output = format!("{:?} {}", read(&broken), read(&broken).unwrap_err());
    assert!(!output.contains("SECRET"), "{output}");
}
