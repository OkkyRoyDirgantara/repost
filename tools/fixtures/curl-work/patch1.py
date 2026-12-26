f='/Users/rdirg/Documents/my-project/repost/crates/formats/src/curl.rs'
s=open(f).read()
old=s[s.index("        let text = String::from_utf8(draft.bytes).unwrap_or_else(|e| {"):s.index("        match self.redirect.take() {\n            None => self.shell.words.push")]
new='''        let text = String::from_utf8(draft.bytes).unwrap_or_else(|e| {
            // Firefox writes \\xe9 for a character below 256. The text of a request is UTF-8 here, so
            // such a byte becomes the character that it was before copying.
            let mut text = String::new();
            for chunk in e.as_bytes().utf8_chunks() {
                text.push_str(chunk.valid());
                text.extend(chunk.invalid().iter().copied().map(char::from));
            }
            self.shell.notes.add("bytes that are not UTF-8 (read as Latin-1)");
            text
        });
'''
s=s.replace(old,new)
i=s.rindex("}")
s=s[:i]+r'''
    #[test]
    fn words_are_the_ones_of_bash() {
        for case in cases(WORDS) {
            let line = text(&case, "text").unwrap();
            match (Lexer::new(line, 0, false).bash(), case.get("words")) {
                (Ok(shell), Some(words)) => {
                    let ours: Vec<&str> = shell.words.iter().map(|w| w.text.as_str()).collect();
                    assert_eq!(serde_json::json!(ours), *words, "{line}");
                }
                (Err(error), None) => assert!(error.message.contains("never closed"), "{line}"),
                _ => panic!("only one of the two reads {line}"),
            }
        }
    }

    /// `browsers.json` has the output of the real "Copy as cURL" functions of Chrome (now and
    /// version 109) and Firefox, next to the request that they got.
    #[test]
    fn commands_of_browsers_give_the_same_request() {
        for case in cases(BROWSERS) {
            let command = text(&case, "command").unwrap();
            let request = parse(command).unwrap();
            assert_eq!(text(&case, "method"), Some(&*request.method), "{command}");
            let url = text(&case, "url").unwrap();
            let windows = text(&case, "platform") == Some("win");
            assert_eq!(url, request.url, "{command}");
            assert!(request.ignored.is_empty() || windows, "{command} {:?}", request.ignored);
            let insecure = case["insecure"].as_bool() == Some(true);
            assert_eq!(request.settings.strict_ssl, insecure.then_some(false));
            let lower = |list: Vec<(String, String)>| {
                sorted(list.into_iter().map(|(k, v)| (k.to_lowercase(), v)).collect())
            };
            let mut expected = lower(pairs(&case["headers"]));
            match (&request.body, text(&case, "body")) {
                (None, None) => {}
                (Some(CurlBody::Raw { text, .. }), Some(body)) => assert_eq!(text, body),
                (Some(CurlBody::UrlEncoded(rows)), Some(body)) => {
                    let all = body.split('&').map(|row| {
                        let (name, value) = row.split_once('=').unwrap();
                        let decode = |s: &str| percent_decode(&s.replace('+', " ")).unwrap();
                        (decode(name), decode(value))
                    });
                    assert_eq!(*rows, all.collect::<Vec<_>>());
                }
                (Some(CurlBody::FormData(rows)), Some(_)) => {
                    expected.retain(|(name, _)| name != "content-type");
                    let title = FormPart {
                        key: "title".into(),
                        value: FormValue::Text("It's \"x\" & y".into()),
                        content_type: None,
                        file_name: None,
                    };
                    let photo = FormPart {
                        key: "photo".into(),
                        value: FormValue::File("a b.png".into()),
                        content_type: Some("image/png".into()),
                        file_name: None,
                    };
                    assert_eq!(*rows, [title, photo], "{command}");
                }
                _ => panic!("{command} {:?}", request.body),
            }
            assert_eq!(lower(request.headers), expected, "{command}");
        }
    }

    #[test]
    fn every_option_of_the_manual_takes_the_right_number_of_words() {
        for list in [WITH_VALUE, SWITCHES, FLAGS] {
            assert!(list.is_sorted());
        }
        let url = "http://api.test/path";
        let plain = parse(&format!("curl {url}")).unwrap();
        // What the request does anyway.
        let silent = ["basic", "compressed", "globoff", "get", "upload-file", "proto-default"];
        let options = cases(OPTIONS);
        assert!(options.len() > 250);
        for option in options {
            let long = text(&option, "long").unwrap();
            let value = match long {
                "form" | "form-string" => "a=1",
                "max-time" | "max-redirs" => "7",
                "url" => "http://other.test",
                _ => "V",
            };
            let mut commands = Vec::new();
            if option["arg"] == true {
                commands.push(format!("curl --{long} {value} {url}"));
                commands.push(format!("curl --{long}={value} {url}"));
                if let Some(short) = text(&option, "short") {
                    commands.push(format!("curl -{short} {value} {url}"));
                    commands.push(format!("curl -{short}{value} {url}"));
                    commands.push(format!("curl -s{short}{value} {url}"));
                }
            } else {
                commands.push(format!("curl --{long} {url}"));
                if let Some(short) = text(&option, "short") {
                    commands.push(format!("curl -{short} {url}"));
                }
            }
            let mut first = None;
            for command in commands {
                if long == "next" {
                    assert!(parse(&command).is_err());
                    continue;
                }
                let mut request = parse(&command).unwrap();
                request.ignored.retain(|note| note != "--silent" || long == "silent");
                let urls = request.url.starts_with(url)
                    || (long == "url" && request.ignored == [format!("another URL: {url}")]);
                assert!(urls, "{command} {request:?} {:?}", request.ignored);
                assert!(request != plain || silent.contains(&long), "{command} is lost");
                assert_eq!(*first.get_or_insert_with(|| request.clone()), request, "{command}");
            }
        }
    }

    #[test]
    fn body_parts_that_curl_reads_from_outside_are_reported() {
        let request = parse("curl http://a.test -d a=1 -d @f.txt -d 'b=2 3'").unwrap();
        let rows = [("a", "1"), ("b", "2 3")].map(|(k, v)| (k.to_owned(), v.to_owned()));
        assert!(request.body == Some(CurlBody::UrlEncoded(rows.to_vec())));
        assert_eq!(request.ignored, ["--data @file"]);

        let request = parse("curl http://a.test --data-urlencode n@f.txt").unwrap();
        let row = ("n".to_owned(), String::new());
        assert!(request.body == Some(CurlBody::UrlEncoded(vec![row])));

        let request = parse("curl http://a.test -F 'a=@x.txt,\"y,z.txt\";type=a/b' -F b=1").unwrap();
        let file = |path: &str, kind: Option<&str>| FormPart {
            key: "a".into(),
            value: FormValue::File(path.into()),
            content_type: kind.map(str::to_owned),
            file_name: None,
        };
        let text = FormPart {
            key: "b".into(),
            value: FormValue::Text("1".into()),
            content_type: None,
            file_name: None,
        };
        let parts = vec![file("x.txt", None), file("y,z.txt", Some("a/b")), text];
        assert_eq!(request.body, Some(CurlBody::FormData(parts)));

        let request = parse("curl http://a.test -T -").unwrap();
        assert_eq!((&*request.method, request.body), ("PUT", None));
        assert_eq!(request.ignored, ["--upload-file - (standard input)"]);
    }

    #[test]
    fn bodies_get_their_language() {
        for (kind, expected) in [
            ("application/json", Some("json")),
            ("application/hal+json; charset=utf-8", Some("json")),
            ("text/xml", Some("xml")),
            ("image/svg+xml", Some("xml")),
            ("text/html", Some("html")),
            ("text/plain", Some("text")),
            ("application/javascript", Some("javascript")),
            ("application/octet-stream", None),
        ] {
            let request = parse(&format!("curl a.test -H 'content-type: {kind}' -d x")).unwrap();
            let Some(CurlBody::Raw { language, .. }) = request.body else {
                panic!("{kind}");
            };
            assert_eq!(language, expected, "{kind}");
        }
    }

    #[test]
    fn commands_are_recognised() {
        for yes in [
            "curl http://a.test",
            "  \n curl\thttp://a.test",
            "\u{feff}curl a.test",
            "$ curl a.test",
            "# comment\n\n$ curl a.test",
            "/usr/bin/curl a.test",
            "C:\\tools\\curl.exe a.test",
            "CURL.EXE a.test",
            "curl \\\n a.test",
        ] {
            assert!(looks_like_curl(yes), "{yes}");
        }
        for no in [
            "",
            "curl",
            "curl  \n",
            "curly http://a.test",
            "https://a.test/curl x",
            "# curl http://a.test",
            "$curl a.test",
            "echo curl a.test",
            "libcurl a.test",
        ] {
            assert!(!looks_like_curl(no), "{no}");
        }
        assert_eq!(parse("wget http://a.test").unwrap_err().at, 0);
    }

    #[test]
    fn secrets_stay_out_of_debug_and_errors() {
        let all = "curl 'http://SECRET:SECRET@a.test/x?key=SECRET#SECRET' 'http://u:SECRET@b.test?k=SECRET' \
            -u me:SECRET -H 'X-Key: SECRET' -b s=SECRET -A SECRET --proxy-user a:SECRET --cert c:SECRET";
        for body in ["-d SECRET", "-d a=SECRET", "-F a=SECRET", "--json SECRET", "--digest", "--ntlm"] {
            let request = parse(&format!("{all} {body}")).unwrap();
            assert!(!format!("{request:?}").contains("SECRET"), "{request:?}");
            assert!(!request.ignored.concat().contains("SECRET"), "{:?}", request.ignored);
        }
        for auth in ["--oauth2-bearer SECRET", "--aws-sigv4 aws:amz"] {
            let request = parse(&format!("{all} {auth}")).unwrap();
            assert!(!format!("{request:?}").contains("SECRET"), "{request:?}");
        }
        for broken in [
            "-u me:SECRET",
            "a.test --nothing=SECRET",
            "a.test -X 'SECRET SECRET'",
            "a.test -m SECRET",
            "a.test --max-redirs SECRET",
            "a.test -F SECRET",
            "a.test -H 'SECRET",
            "a.test -d SECRET -F a=SECRET",
        ] {
            let error = parse(&format!("curl {broken}")).unwrap_err();
            assert!(!format!("{error:?} {error}").contains("SECRET"), "{error:?}");
        }
    }

    /// With anything slower than linear time these inputs take minutes or hours.
    #[test]
    fn long_commands_are_read_in_linear_time() {
        let many = |piece: &str| piece.repeat(400_000 / piece.len());
        let commands = [
            format!("curl a.test -d '{}'", many("x=1&")),
            format!("curl a.test -d '{}'", many("%41=")),
            format!("curl a.test -d $'{}'", many("\\u00e9\\x41\\n")),
            format!("curl a.test -d \"{}\"", many("\\\"$a $(b) `c`")),
            format!("curl a.test -d \"{}\"", many("`a")),
            format!("curl a.test -d \"{}\"", many("$(")),
            format!("curl a.test -d \"{}\"", many("${")),
            format!("curl a.test/{}", many("$(")),
            format!("curl a.test/{}", many("`")),
            format!("curl a.test/{}", many("<a")),
            format!("curl a.test/{}", many("{{")),
            format!("curl a.test/{}", many("{a}\\[")),
            format!("curl a.test/{}", many("?&")),
            format!("curl {}", many("a.test ")),
            format!("curl a.test {}", many("-d a=1 ")),
            format!("curl a.test {}", many("-d @a ")),
            format!("curl a.test {}", many("-F a=1 ")),
            format!("curl a.test {}", many("-H a:1 ")),
            format!("curl a.test {}", many("-H a: ")),
            format!("curl a.test {}", many("-b a=1 ")),
            format!("curl a.test {}", many("<<A ")),
            format!("curl a.test {}\nx", many("<<A ")),
            format!("curl a.test {}", many("<<A\nA\n")),
            format!("curl a.test {}", many("\n-s")),
            format!("curl a.test {}", many("\\\n")),
            format!("curl a.test -s{}", many("s")),
            format!("curl a.test -F 'a=@{}'", many("b,")),
            format!("curl a.test -F 'a=b{}'", many(";type=a/b;x=\"y")),
            format!("curl a.test -d '{}' -H 'Content-Type: multipart/form-data; boundary=B'", many("--B\r\n")),
            format!("curl ^\"a.test^\" -d ^\"{}^\"", many("^%^\"^\"^\n\n%a")),
            format!("curl \"a.test\" ^\n -d \"{}\"", many("\\\\\\\"")),
            many("# comment\n") + "curl a.test",
            many("$ curl "),
        ];
        for command in commands {
            let _ = parse(&command);
        }
    }

    proptest! {
        #[test]
        fn any_text_is_read_without_a_panic(
            tail in prop_oneof![
                ".{0,80}",
                proptest::collection::vec(prop::sample::select(vec![
                    "'", "\"", "\\", "$'", "$(", "${", ")", "}", "`", "^", "^\"", "%", "\n", "\r\n", " ",
                    "|", "&", ";", "<", "<<A", "<<<", ">", "2>&1", "#", "{{", "}}", "[", "a", "é", "=", "@",
                    "-d", "-F", "-H", "-G", "-T", "-u", "--json", "--data-urlencode", "--next", "-", "--",
                    "--url", "http://a.test/", "?", "a=b", ";type=", ";filename=", "x: y", "\\x", "\\u12", "%4",
                ]), 0..24).prop_map(|parts| parts.concat()),
                proptest::collection::vec(prop::sample::select(vec![
                    "'a b'", "-d", "-F", "-H", "-G", "-T", "-u", "-I", "-b", "--json", "--digest", "a=@b;type=c",
                    "'a: b'", "@-", "<<< x", "http://a.test/", "\"$x\"", "^", "a=b&c=%41", "-X", "PUT",
                ]), 0..12).prop_map(|parts| parts.join(" ")),
            ],
        ) {
            let command = format!("curl {tail}");
            match parse(&command) {
                Ok(request) => prop_assert!(!request.method.is_empty()),
                Err(error) => prop_assert!(command.is_char_boundary(error.at)),
            }
            let _ = parse(&tail);
        }
    }
}
'''
open(f,'w').write(s)
