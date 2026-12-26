//! What the Export dialog shows, and the file it writes.

use api_core::json;
use api_formats::export::{
    Choices, Export, ExportKind, Holder, SecretKind, file_name, to_text, write_file,
};

use crate::{parse, v2_1};

fn export(text: &str) -> Export {
    Export::new(ExportKind::Collection, parse(text), &[])
}

fn cleared(text: &str) -> String {
    json::to_string(&export(text).into_doc(Choices::default()))
}

/// Kind and place of every secret that is listed.
fn listed(text: &str) -> Vec<(String, String)> {
    let export = export(text);
    let describe = |kind: &SecretKind| match kind {
        SecretKind::Auth {
            auth_type,
            attribute,
        } => format!("{auth_type} {attribute}"),
        SecretKind::Header(name) => format!("header {name}"),
        SecretKind::Cookie(name) => format!("cookie {name}"),
        SecretKind::UrlLogin => "login".to_owned(),
        SecretKind::Field(name) => format!("field {name}"),
        SecretKind::CertificatePassphrase => "passphrase".to_owned(),
        SecretKind::ProxyPassword => "proxy password".to_owned(),
    };
    let secrets = &export.check().secrets.first;
    secrets
        .iter()
        .map(|found| (describe(&found.kind), found.place.path()))
        .collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

const FULL: &str = r#"[{"name":"Users","auth":{"type":"apikey","apikey":[{"key":"key","value":"X-Key"},{"key":"value","value":"S1"}]},"item":[{"name":"Get user","request":{"url":"u","auth":{"type":"basic","basic":[{"key":"username","value":"me"},{"key":"password","value":"S2"}],"bearer":[{"key":"token","value":"{{token}}"}]},"header":[{"key":"authorization","value":"Bearer S3"},{"key":"Cookie","value":"sid=S4"},{"key":"Accept","value":"*/*"}],"certificate":{"name":"c","passphrase":"S5"}},"response":[{"name":"200 OK","originalRequest":{"url":"u","header":[{"key":"Authorization","value":"S6"}],"auth":{"type":"bearer","bearer":[{"key":"token","value":"S7"}]}},"header":[{"key":"Set-Cookie","value":"sid=S8; Path=/; HttpOnly"},{"key":"Date","value":"today"}],"cookie":[{"name":"sid","value":"S9","path":"/"},{"key":"empty","value":""}],"body":"{}"},{"name":"404","body":""}]}]}]"#;

#[test]
fn every_secret_is_listed_with_its_place() {
    let text = v2_1("", FULL);
    assert_eq!(
        listed(&text),
        pairs(&[
            ("apikey value", "item[0].auth.apikey[1].value"),
            (
                "basic password",
                "item[0].item[0].request.auth.basic[1].value"
            ),
            (
                "header authorization",
                "item[0].item[0].request.header[0].value"
            ),
            ("header Cookie", "item[0].item[0].request.header[1].value"),
            (
                "passphrase",
                "item[0].item[0].request.certificate.passphrase"
            ),
            (
                "bearer token",
                "item[0].item[0].response[0].originalRequest.auth.bearer[0].value"
            ),
            (
                "header Authorization",
                "item[0].item[0].response[0].originalRequest.header[0].value"
            ),
            (
                "header Set-Cookie",
                "item[0].item[0].response[0].header[0].value"
            ),
            ("cookie sid", "item[0].item[0].response[0].cookie[0].value"),
        ])
    );
    let export = export(&text);
    let last = &export.check().secrets.first[8].place;
    assert_eq!(
        (last.to_string().as_str(), last.holder()),
        ("Users / Get user / 200 OK", Holder::Example)
    );
    assert_eq!(export.check().example_bodies, 1);
}

#[test]
fn cleared_values_are_gone_and_the_rest_stays() {
    let text = v2_1("", FULL);
    let mut expected = text.clone();
    for secret in [
        "S1",
        "S2",
        "Bearer S3",
        "sid=S4",
        "S5",
        "S6",
        "S7",
        "sid=S8; Path=/; HttpOnly",
        "S9",
    ] {
        expected = expected.replacen(&format!("\"{secret}\""), "\"\"", 1);
    }
    assert_eq!(cleared(&text), expected);

    let keep = Choices {
        keep_found_secrets: true,
        ..Choices::default()
    };
    assert_eq!(json::to_string(&export(&text).into_doc(keep)), text);
    assert!(listed(&expected).is_empty());
}

#[test]
fn only_a_real_value_is_a_secret() {
    let header = |name: &str, value: &str| {
        v2_1(
            "",
            &format!(
                r#"[{{"request":{{"url":"u","header":[{{"key":"{name}","value":{value}}}]}}}}]"#
            ),
        )
    };
    for (name, value) in [
        ("Authorization", r#""""#),
        ("Authorization", "null"),
        ("Authorization", r#""Bearer""#),
        ("Authorization", r#""Bearer {{token}}""#),
        ("Authorization", r#""{{auth}}""#),
        ("Authorization", r#""Basic {{user}}{{pw}}""#),
        ("Cookie", r#""a={{a}}; b=""#),
        ("Set-Cookie", r#""a=; Path=/; Max-Age=0; Secure""#),
        (
            "Set-Cookie",
            r#""a=\"\"; Expires=Thu, 01 Jan 1970 00:00:00 GMT""#,
        ),
        ("X-Request-Id", r#""abc""#),
        ("Accept", r#""*/*""#),
    ] {
        assert!(listed(&header(name, value)).is_empty(), "{name}: {value}");
    }
    for (name, value) in [
        ("Authorization", r#""abc""#),
        ("AUTHORIZATION ", r#""Bearer abc""#),
        ("Authorization", r#""Bearer {{a}}x""#),
        ("Authorization", r#""Custom {{a}}""#),
        ("Authorization", "12345"),
        ("Proxy-Authorization", r#""Basic YTpi""#),
        ("Cookie", r#""a={{a}}; b=c""#),
        ("Cookie", r#""path=/x""#),
        ("set-cookie", r#""a=b""#),
        ("Set-Cookie", r#""justavalue""#),
    ] {
        assert_eq!(listed(&header(name, value)).len(), 1, "{name}: {value}");
    }
}

#[test]
fn headers_in_one_text_are_searched_line_by_line() {
    let text = v2_1(
        "",
        r#"[{"request":{"url":"u","header":"Accept: */*\r\nAuthorization: Bearer S1\r\n//Cookie: a=S2\nX: y\nauthorization:\n S3\n"},"response":[{"header":"Set-Cookie: a=S4\nDate: now"}]}]"#,
    );
    assert_eq!(
        listed(&text),
        pairs(&[
            ("header Authorization", "item[0].request.header (line 2)"),
            ("header Cookie", "item[0].request.header (line 3)"),
            ("header authorization", "item[0].request.header (line 5)"),
            ("header Set-Cookie", "item[0].response[0].header (line 1)"),
        ])
    );
    let expected = text
        .replace("Bearer S1", "")
        .replace("a=S2", "")
        .replace("S3", "")
        .replace("a=S4", "");
    assert_eq!(cleared(&text), expected);
}

/// Only the last of two equal keys counts for Postman, but the first one is in the file too.
#[test]
fn hidden_copies_are_cleared_as_well() {
    let text = v2_1(
        "",
        r#"[{"request":{"url":"u","auth":{"type":"basic","basic":[{"key":"password","value":"S1","value":"S2"}],"basic":[]},"auth":null,"header":[{"key":"Authorization","value":"S3","value":""}]},"request":null}]"#,
    );
    assert_eq!(listed(&text).len(), 3);
    assert!(!cleared(&text).contains("\"S"));

    let text = v2_1(
        r#""variable":[{"key":"a","type":"secret","value":"S1","value":"S2"}],"#,
        "[]",
    );
    assert!(!cleared(&text).contains("\"S"));
}

#[test]
fn old_attributes_in_an_object_are_found_too() {
    let text = v2_1(
        r#""auth":{"type":"basic","basic":{"username":"u","password":"S1"}},"#,
        "[]",
    );
    assert_eq!(
        listed(&text),
        pairs(&[("basic password", "auth.basic.password")])
    );
    assert_eq!(cleared(&text), text.replace("S1", ""));
}

#[test]
fn secret_variables_are_empty_unless_the_user_wants_them() {
    let rows = r#"[{"key":"plain","value":"1"},{"key":"token","value":"S1","type":"secret"},{"key":"empty","value":"","type":"secret"},{"key":"none","type":"secret","value":null},{"key":"name","value":"{{token}}","type":"secret"},{"key":"number","value":5,"type":"secret","enabled":false}]"#;
    let environment =
        format!(r#"{{"name":"E","values":{rows},"_postman_variable_scope":"environment"}}"#);
    let file = v2_1(&format!(r#""variable":{rows},"#), "[]");
    for (kind, text) in [
        (ExportKind::Environment, environment.clone()),
        (
            ExportKind::Globals,
            environment.replace("environment", "globals"),
        ),
        (ExportKind::Collection, file),
    ] {
        // All of them have a local value, except the last one.
        let has_local = [true, true, true, true, true];
        let export = Export::new(kind, parse(&text), &has_local);
        let check = export.check();
        let names: Vec<(String, &str)> = check
            .secret_variables
            .first
            .iter()
            .map(|v| (v.place.path(), &*v.name))
            .collect();
        let list = match kind {
            ExportKind::Collection => "variable",
            _ => "values",
        };
        let expected = [(1, "token"), (4, "name"), (5, "number")];
        assert_eq!(
            names,
            expected.map(|(row, name)| (format!("{list}[{row}]"), name))
        );
        assert_eq!((check.only_local, check.local_and_shared), (2, 3));

        let doc = json::to_string(&export.into_doc(Choices::default()));
        let expected = text
            .replace("\"S1\"", "\"\"")
            .replace(r#""{{token}}""#, "\"\"")
            .replace("\"value\":5", "\"value\":\"\"");
        assert_eq!(doc, expected);

        let all = Choices {
            include_secret_variables: true,
            ..Choices::default()
        };
        let doc = Export::new(kind, parse(&text), &has_local).into_doc(all);
        assert_eq!(json::to_string(&doc), text);
    }
}

#[test]
fn the_text_is_written_as_postman_does() {
    // Made with JSON.stringify(value, null, "\t"), which is what the application of Postman uses.
    let doc = parse(r#"{"info":{"name":"é\u2028","n":1.0},"item":[],"a":{},"b":[1,[]]}"#);
    let expected = "{\n\t\"info\": {\n\t\t\"name\": \"é\u{2028}\",\n\t\t\"n\": 1.0\n\t},\n\t\"item\": [],\n\t\"a\": {},\n\t\"b\": [\n\t\t1,\n\t\t[]\n\t]\n}";
    assert_eq!(to_text(&doc), expected);
}

#[test]
fn postman_gets_the_domain_that_it_accepts() {
    let text = v2_1("", "[]");
    let other = text.replace("schema.getpostman.com", "schema.postman.com");
    let written = export(&other).into_text(Choices::default());
    assert_eq!(parse(&written), parse(&text));
    // The same words somewhere else are not touched.
    let note = v2_1(r#""note":"https://schema.postman.com/","#, "[]");
    assert_eq!(cleared(&note), note);
}

#[test]
fn file_names_are_safe_on_every_system() {
    let collection = |name: &str| file_name(ExportKind::Collection, name);
    assert_eq!(collection("My API"), "My API.postman_collection.json");
    assert_eq!(
        file_name(ExportKind::Environment, "Dev"),
        "Dev.postman_environment.json"
    );
    assert_eq!(
        file_name(ExportKind::Globals, "My Workspace"),
        "My Workspace.postman_globals.json"
    );
    for (name, expected) in [
        ("a/b\\c:d*e?f\"g<h>i|j", "a_b_c_d_e_f_g_h_i_j"),
        ("../../etc/passwd", "_.._etc_passwd"),
        (".hidden", "hidden"),
        (". .hidden", "hidden"),
        ("..\u{a0}. x", "x"),
        (" . ", "collection"),
        ("", "collection"),
        ("\n\t", "collection"),
        ("a\nb\u{202e}c", "a bc"),
        ("name. ", "name"),
        ("CON", "_CON"),
        ("con.x", "_con.x"),
        ("lpt1", "_lpt1"),
        ("COM10", "COM10"),
        ("com¹", "_com¹"),
        ("CONIN$", "_CONIN$"),
        ("a\u{2028}b", "a b"),
        ("Console", "Console"),
        ("日本 é", "日本 é"),
    ] {
        assert_eq!(
            collection(name),
            format!("{expected}.postman_collection.json"),
            "{name:?}"
        );
    }
    // Long names are cut between two characters.
    let long = collection(&"é".repeat(500));
    assert!(long.len() <= 255 && long.starts_with("éé"), "{long}");
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join(long), "x").unwrap();
}

#[test]
fn a_file_is_written_whole_or_not_at_all() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.json");
    write_file(&path, "one").unwrap();
    write_file(&path, "two").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
    assert!(write_file(&folder.path().join("missing/a.json"), "x").is_err());
    // A folder can't be replaced by a file. Nothing is left behind.
    let taken = folder.path().join("folder");
    std::fs::create_dir(&taken).unwrap();
    assert!(write_file(&taken, "x").is_err());
    let mut left: Vec<_> = std::fs::read_dir(folder.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    left.sort();
    assert_eq!(left, ["a.json", "folder"]);
}

#[cfg(unix)]
#[test]
fn a_file_keeps_its_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.json");
    let mode =
        |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    std::fs::write(&path, "old").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    write_file(&path, "new").unwrap();
    assert_eq!(mode(&path), 0o600);

    // The user may write the file, but not make others next to it.
    std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
    let written = write_file(&path, "in place");
    std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    written.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "in place");
}

#[test]
fn debug_output_holds_no_values() {
    let mut items = FULL.to_owned();
    for number in 1..=9 {
        items = items.replace(&format!("S{number}"), "SECRET");
    }
    assert_eq!(items.matches("SECRET").count(), 9);
    let text = v2_1(
        r#""variable":[{"key":"k","value":"SECRET","type":"secret"}],"#,
        &items,
    );
    let output = format!("{:?}", export(&text));
    assert!(
        output.contains("password") && !output.contains("SECRET"),
        "{output}"
    );
}

#[test]
fn a_document_of_any_form_is_written() {
    for text in [
        "null",
        "[]",
        "{}",
        r#"{"item":5,"variable":{},"info":[]}"#,
        r#"{"item":[null,1,{"response":[1,{}],"request":[]}]}"#,
    ] {
        for kind in [
            ExportKind::Collection,
            ExportKind::Environment,
            ExportKind::Globals,
        ] {
            let export = Export::new(kind, parse(text), &[true]);
            assert_eq!(json::to_string(&export.into_doc(Choices::default())), text);
        }
    }
}

/// Every type that Postman has, in both forms, and one that nobody knows.
#[test]
fn secrets_of_every_authorization_are_found() {
    for (kind, attributes, secret) in [
        ("apikey", "key value in", "value"),
        ("asap", "iss kid privateKey", "privateKey"),
        (
            "awsv4",
            "accessKey secretKey sessionToken region",
            "secretKey sessionToken",
        ),
        ("basic", "username password", "password"),
        ("bearer", "token", "token"),
        ("digest", "username password nonce", "password"),
        (
            "edgegrid",
            "accessToken clientToken clientSecret baseURL",
            "accessToken clientToken clientSecret",
        ),
        ("hawk", "authId authKey user", "authKey"),
        ("jwt", "secret privateKey payload", "secret privateKey"),
        ("ntlm", "username password domain", "password"),
        (
            "oauth1",
            "consumerKey consumerSecret token tokenSecret privateKey verifier",
            "consumerSecret tokenSecret privateKey verifier",
        ),
        (
            "oauth2",
            "accessToken refreshToken idToken clientId clientSecret username password code_verifier scope",
            "accessToken refreshToken idToken clientSecret password code_verifier",
        ),
        ("noauth", "a b", ""),
        ("from-the-future", "user pin", "user pin"),
    ] {
        let row = |name: &str| format!(r#"{{"key":"{name}","value":"v-{name}"}}"#);
        let member = |name: &str| format!(r#""{name}":"v-{name}""#);
        let list = |form: &dyn Fn(&str) -> String| {
            let all: Vec<String> = attributes.split(' ').map(form).collect();
            all.join(",")
        };
        for settings in [
            format!("[{}]", list(&row)),
            format!("{{{}}}", list(&member)),
        ] {
            let text = v2_1(
                &format!(r#""auth":{{"type":"{kind}","{kind}":{settings}}},"#),
                "[]",
            );
            let expected: Vec<String> = secret
                .split_whitespace()
                .map(|name| format!("{kind} {name}"))
                .collect();
            let found: Vec<String> = listed(&text).into_iter().map(|(kind, _)| kind).collect();
            assert_eq!(found, expected, "{text}");
            let cleared = cleared(&text);
            for name in attributes.split(' ') {
                let is_gone = !cleared.contains(&format!("\"v-{name}\""));
                assert_eq!(
                    is_gone,
                    secret.split(' ').any(|s| s == name),
                    "{kind} {name}"
                );
            }
        }
    }
    // Something else next to the types is no authorization, and a switch tells nothing.
    let text = v2_1(
        r#""auth":{"type":"new","new":{"on":true,"list":[1]},"description":{"content":"x"}},"#,
        "[]",
    );
    assert_eq!(listed(&text), pairs(&[("new list", "auth.new.list")]));
    // A type that is not in use is in the file too, also one that nobody knows.
    let text = v2_1(
        r#""auth":{"type":"noauth","noauth":[{"key":"a","value":"b"}],"basic":{"password":"p"},"new":[{"key":"pin","value":"1"}]},"#,
        "[]",
    );
    assert_eq!(
        listed(&text),
        pairs(&[
            ("basic password", "auth.basic.password"),
            ("new pin", "auth.new[0].value")
        ])
    );
}

#[test]
fn logins_in_addresses_are_found() {
    let text = v2_1(
        "",
        r#"[{"request":"https://u:S1@a.test/x"},{"request":{"url":"https://S2:@a.test?x=1"},"response":[{"originalRequest":{"url":{"raw":"https://u:S3@a.test/u:p@q","protocol":"https","auth":{"user":"u","password":"S3"},"host":["a","test"]}}}]},{"request":{"url":"https://{{u}}:{{p}}@a.test"}},{"request":{"url":{"auth":{"user":"{{u}}","password":""}}}},{"request":{"url":"https://a.test/x@y:z@q"}}]"#,
    );
    assert_eq!(
        listed(&text),
        pairs(&[
            ("login", "item[0].request"),
            ("login", "item[1].request.url"),
            ("login", "item[1].response[0].originalRequest.url.raw"),
            ("login", "item[1].response[0].originalRequest.url.auth"),
        ])
    );
    let expected = text
        .replace("u:S1@", "@")
        .replace("S2:@", "@")
        .replace("u:S3@", "@")
        .replace(
            r#""user":"u","password":"S3""#,
            r#""user":"","password":"""#,
        );
    assert_eq!(cleared(&text), expected);
}

#[test]
fn values_with_a_telling_name_are_found() {
    let text = v2_1(
        "",
        r#"[{"request":{"url":{"raw":"https://a.test/:token/x?api_key=S1&page=2&page_token=3#api_key=4","query":[{"key":"api_key","value":"S1"},{"key":"page","value":"2"},{"key":"secret","value":"{{s}}"},{"key":"key","value":"S8-0123456789-abcdefgh"},{"key":"key","value":"name"}],"variable":[{"key":"token","value":"S2"},{"key":"id","value":"7"}]},"header":[{"key":"X-API-Key","value":"S3"},{"key":"Private-Token","value":["S4"]},{"key":"X-Other","value":"o"}],"body":{"mode":"raw","raw":"password=not searched","urlencoded":[{"key":"client_secret","value":"S5"},{"key":"grant_type","value":"password"}],"formdata":[{"key":"Password","value":"S6","type":"text"},{"key":"token","type":"file","src":"/x"}]},"proxy":{"host":"p.test","password":"S7"}}}]"#,
    );
    let at = |path: &str| format!("item[0].request.{path}");
    let expected: Vec<(String, String)> = [
        ("header X-API-Key", at("header[0].value")),
        ("header Private-Token", at("header[1].value")),
        ("field api_key", at("url.raw")),
        ("field api_key", at("url.query[0].value")),
        ("field key", at("url.query[3].value")),
        ("field token", at("url.variable[0].value")),
        ("field client_secret", at("body.urlencoded[0].value")),
        ("field Password", at("body.formdata[0].value")),
        ("proxy password", at("proxy.password")),
    ]
    .map(|(kind, path)| (kind.to_owned(), path))
    .to_vec();
    assert_eq!(listed(&text), expected);
    let expected = text
        .replace(r#"["S4"]"#, r#""""#)
        .replace("S1", "")
        .replace("S2", "")
        .replace("S3", "")
        .replace("S5", "")
        .replace("S6", "")
        .replace("S7", "")
        .replace("S8-0123456789-abcdefgh", "");
    assert_eq!(cleared(&text), expected);
}

/// The format allows variables in folders and requests too. They have no effect, but a value
/// that is marked as secret must not leave with them.
#[test]
fn secret_variables_are_found_at_every_level() {
    let row = |name: &str| {
        format!(
            r#"{{"key":"{name}","value":"S-{name}","type":"secret"}},{{"key":"p","value":"plain"}}"#
        )
    };
    let text = v2_1(
        &format!(r#""variable":[{}],"#, row("root")),
        &format!(
            r#"[{{"name":"F","variable":[{}],"item":[{{"name":"R","variable":[{}],"request":{{"url":{{"path":[":id"],"variable":[{}]}}}},"response":[{{"originalRequest":{{"url":{{"variable":[{}]}}}}}}]}}]}}]"#,
            row("folder"),
            row("request"),
            row("token"),
            row("example"),
        ),
    );
    let export = export(&text);
    let found: Vec<(String, String, &str)> = export
        .check()
        .secret_variables
        .first
        .iter()
        .map(|v| (v.place.to_string(), v.place.path(), &*v.name))
        .collect();
    let line = |names: &str, path: &str, name| (names.to_owned(), path.to_owned(), name);
    assert_eq!(
        found,
        [
            line("", "variable[0]", "root"),
            line("F", "item[0].variable[0]", "folder"),
            line("F / R", "item[0].item[0].variable[0]", "request"),
            line("F / R", "item[0].item[0].request.url.variable[0]", "token"),
            line(
                "F / R / Untitled",
                "item[0].item[0].response[0].originalRequest.url.variable[0]",
                "example"
            ),
        ]
    );
    // It is one of the variables and not one of the other secrets as well.
    assert_eq!(export.check().secrets.total, 0);
    let cleared = cleared(&text);
    assert!(!cleared.contains("S-"), "{cleared}");
    assert_eq!(cleared.matches("plain").count(), 5);
    let all = Choices {
        include_secret_variables: true,
        ..Choices::default()
    };
    assert_eq!(json::to_string(&export.into_doc(all)), text);
}

/// A file that nobody else may read stays like that while it is written.
#[cfg(unix)]
#[test]
fn a_private_file_is_never_open_to_others() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicBool, Ordering};

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.json");
    std::fs::write(&path, "old").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let text = "x".repeat(20_000_000);
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let seen = scope.spawn(|| {
            let mut open = 0;
            while !done.load(Ordering::SeqCst) {
                for entry in std::fs::read_dir(folder.path()).unwrap() {
                    // A file that vanished in the meantime is of no interest.
                    let Ok(about) = entry.unwrap().metadata() else {
                        continue;
                    };
                    let others = about.permissions().mode() & 0o077;
                    open += usize::from(others != 0 && about.len() > 0);
                }
            }
            open
        });
        for _ in 0..5 {
            write_file(&path, &text).unwrap();
        }
        done.store(true, Ordering::SeqCst);
        assert_eq!(seen.join().unwrap(), 0);
    });
}
