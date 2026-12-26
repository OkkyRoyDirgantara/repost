//! A request can come from somebody else. Whoever pastes its snippet must run one request and
//! nothing more, whatever stands in names, addresses, headers and bodies.
//!
//! For curl the snippets really run, in bash and zsh, with a function in place of curl. For the
//! other languages a small reader takes the string literals out: what is left must be the same
//! program as for harmless values.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod lock_common;
mod snippets_common;

use std::process::{Command, Stdio};

use api_scripts::snippets::{
    Login, LoginKind, OptionKind, OptionValue, SnippetBody, SnippetError, SnippetOptions,
    SnippetPart, SnippetPartValue, SnippetRequest, Snippets, Variant, variant, variants,
};
use lock_common::Folder;
use snippets_common::{Tool, program};

/// Each one would make the file `owned` in some shell, or call `owned()` in some language.
const ATTACKS: [&str; 22] = [
    "'; touch owned; '",
    "\"; touch owned; \"",
    "$(touch owned)",
    "`touch owned`",
    "\ntouch owned\n",
    "\r\ntouch owned\r\n",
    "' ; touch owned #",
    "\\'; touch owned; \\'",
    "\\\\'; touch owned; '",
    "\\\"; touch owned; \"",
    "'\\''; touch owned; '\\''",
    "$'\\n'; touch owned",
    "\\\ntouch owned",
    "&& touch owned || touch owned",
    "| touch owned > owned",
    "\u{3}touch owned\n",
    "'); owned(); ('",
    "\"); owned(); (\"",
    "` + owned() + `${owned()}",
    "'.owned().'\"\"\" + owned() + \"\"\"''' + owned() + '''",
    "\\u0022 + owned() + \\u0022 \\x22 \\u0027 \u{2028}owned()\u{2029}\u{85}owned()",
    "\\",
];

fn block_on<T>(answer: impl Future<Output = T>) -> T {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(answer)
}

fn part(name: &str, value: SnippetPartValue, content_type: Option<&str>) -> SnippetPart {
    SnippetPart {
        name: name.into(),
        value,
        content_type: content_type.map(Into::into),
    }
}

/// Requests with `text` in every place where the application lets it through. `\n` and other
/// control characters can't be in a header, so there they are left out.
fn requests(text: &str) -> Vec<(&'static str, SnippetRequest)> {
    let line: String = text.chars().filter(|c| !c.is_control()).collect();
    // These four end the place of the login.
    let login = text.replace('/', "%2f").replace('\\', "%5c");
    let login = login.replace('?', "%3f").replace('#', "%23");
    let token: String = "x'`$!#%&*+-.^_|~x".into();
    let base = SnippetRequest {
        method: "POST".into(),
        url: "https://example.com/a".into(),
        ..SnippetRequest::default()
    };
    let with_type = |kind: &str, body: SnippetBody| SnippetRequest {
        headers: vec![("Content-Type".into(), kind.into())],
        body,
        ..base.clone()
    };
    let json = |value: &str| serde_json::Value::from(value).to_string();
    let escaped: String = text
        .chars()
        .map(|c| format!("\\u{:04x}", c as u32))
        .collect();
    let files = |text: &str| SnippetPartValue::Files(vec![format!("/tmp/{text}").into()]);
    vec![
        (
            "path",
            SnippetRequest {
                url: format!("https://example.com/{text}/b"),
                ..base.clone()
            },
        ),
        (
            "query",
            SnippetRequest {
                url: format!("https://example.com/?a={text}&{text}=b"),
                ..base.clone()
            },
        ),
        (
            "fragment",
            SnippetRequest {
                url: format!("https://example.com/#{text}"),
                ..base.clone()
            },
        ),
        (
            "login in the address",
            SnippetRequest {
                url: format!("https://{login}:{login}@example.com/"),
                ..base.clone()
            },
        ),
        (
            "variable",
            SnippetRequest {
                url: format!("{{{{base{text}}}}}/a"),
                ..base.clone()
            },
        ),
        (
            "headers",
            SnippetRequest {
                headers: vec![
                    (token, line.clone()),
                    ("User-Agent".into(), line.clone()),
                    ("X-Two".into(), line.clone()),
                ],
                ..base.clone()
            },
        ),
        (
            "raw",
            with_type("text/plain", SnippetBody::Raw(text.into())),
        ),
        (
            "content type",
            with_type(&format!("a/b; {line}"), SnippetBody::Raw("x".into())),
        ),
        (
            "content type of a file",
            with_type(&format!("a/b; {line}"), SnippetBody::File("/a".into())),
        ),
        (
            "content type, no body",
            with_type(&format!("a/b; {line}"), SnippetBody::None),
        ),
        (
            "json",
            with_type(
                "application/json",
                SnippetBody::Raw(format!(
                    "{{ {}: {} }}",
                    json(&format!("a{text}")),
                    json(text)
                )),
            ),
        ),
        (
            "json with escapes",
            with_type(
                "application/json",
                SnippetBody::Raw(format!("{{ \"a\": \"{escaped}\" }}")),
            ),
        ),
        (
            "json with an error",
            with_type(
                "application/json",
                SnippetBody::Raw(format!("{{ \"a\": x{text} }}")),
            ),
        ),
        (
            "form",
            SnippetRequest {
                body: SnippetBody::UrlEncoded(vec![(format!("a{text}"), text.into())]),
                ..base.clone()
            },
        ),
        (
            "form with parts",
            SnippetRequest {
                body: SnippetBody::FormData(vec![
                    part(
                        &format!("a{text}"),
                        SnippetPartValue::Text(text.into()),
                        None,
                    ),
                    part(
                        &format!("b{text}"),
                        SnippetPartValue::Text(text.into()),
                        Some("text/plain"),
                    ),
                    part(
                        &format!("c{text}"),
                        files(text),
                        Some("text/plain; charset=utf-8"),
                    ),
                    part("d", files("x.constructor"), None),
                ]),
                ..base.clone()
            },
        ),
        (
            "file",
            with_type(
                "text/plain",
                SnippetBody::File(format!("/tmp/{text}").into()),
            ),
        ),
        (
            "graphql",
            with_type(
                "application/json",
                SnippetBody::GraphQl {
                    query: format!("{{ a(b: \"{text}\") }}"),
                    operation_name: None,
                    variables: Some(format!("{{ \"a\": {} }}", json(text))),
                },
            ),
        ),
        (
            "graphql with a name",
            with_type(
                "application/json",
                SnippetBody::GraphQl {
                    query: text.into(),
                    operation_name: Some(text.into()),
                    variables: None,
                },
            ),
        ),
        (
            "login",
            SnippetRequest {
                login: Some(Login {
                    kind: LoginKind::Ntlm,
                    username: line.clone(),
                    password: line.clone(),
                    domain: line,
                }),
                ..base
            },
        ),
    ]
}

/// The defaults, and every option changed on its own.
fn option_sets(variant: &Variant) -> Vec<SnippetOptions> {
    let mut sets = vec![SnippetOptions::default()];
    let mut add = |id: &str, value: OptionValue| {
        let mut set = SnippetOptions::default();
        set.set(id, value);
        sets.push(set);
    };
    for option in variant.options {
        match &option.kind {
            OptionKind::Switch { default } => add(option.id, OptionValue::Switch(!default)),
            OptionKind::Number { .. } => add(option.id, OptionValue::Number(3)),
            OptionKind::Choice { values, .. } => {
                values
                    .iter()
                    .for_each(|v| add(option.id, OptionValue::Choice((*v).into())));
            }
        }
    }
    sets
}

fn ask(
    snippets: &Snippets,
    variant: &'static Variant,
    options: &SnippetOptions,
    request: &SnippetRequest,
) -> Result<String, SnippetError> {
    block_on(snippets.ask(variant, options, request.clone())).map(|snippet| snippet.text)
}

/// `None` when the application refuses the request. That only happens where the text breaks the
/// address itself: a `#` or `/` before the host leaves no host.
fn snippet(
    snippets: &Snippets,
    variant: &'static Variant,
    options: &SnippetOptions,
    request: &SnippetRequest,
    place: &str,
) -> Option<String> {
    match ask(snippets, variant, options, request) {
        Ok(text) => Some(text),
        Err(SnippetError::Unsupported(_))
            if ["login in the address", "variable"].contains(&place) =>
        {
            None
        }
        Err(error) => panic!("{} {place}: {error}", variant.id),
    }
}

/// The arguments that a shell gives to curl. Nothing else may have run.
fn arguments(folder: &Folder, shell: &str, snippet: &str) -> Vec<String> {
    // The function also tells when curl was called twice.
    let script = format!("curl() {{ printf 'CALL\\0'; printf '%s\\0' \"$@\"; }}\n{snippet}\n");
    let output = Command::new(shell)
        .args(["-c", &script])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &folder.0)
        .current_dir(&folder.0)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && errors.is_empty(),
        "{errors}\n{snippet}"
    );
    let files: Vec<_> = std::fs::read_dir(&folder.0).unwrap().collect();
    assert!(files.is_empty(), "a command ran:\n{snippet}");
    let text = String::from_utf8(output.stdout).unwrap();
    let mut list: Vec<String> = text.split_terminator('\0').map(str::to_owned).collect();
    assert_eq!(list.remove(0), "CALL");
    assert!(
        !list.contains(&"CALL".to_owned()),
        "curl ran twice:\n{snippet}"
    );
    list
}

#[test]
fn nothing_else_runs_in_a_shell() {
    let folder = Folder::new("snippets-hostile");
    let snippets = Snippets::new(program().into());
    let curl = variant("curl/cURL").unwrap();

    // The check itself works: this is what the generator does with a method, without our rule.
    let method = "GET`touch owned`";
    let request = serde_json::json!({ "method": method, "url": "http://a/" });
    let unsafe_snippet = Tool::start()
        .convert(curl.id, &request, &serde_json::json!({}))
        .unwrap();
    let ran = std::panic::catch_unwind(|| arguments(&folder, "/bin/bash", &unsafe_snippet));
    assert!(ran.is_err() && folder.0.join("owned").exists());
    std::fs::remove_file(folder.0.join("owned")).unwrap();

    let options = |list: &[String]| -> Vec<String> {
        list.iter()
            .filter(|a| a.starts_with('-'))
            .cloned()
            .collect()
    };
    let mut runs = 0;
    for set in option_sets(curl) {
        for attack in ATTACKS {
            let harmless = requests("plain");
            for ((place, request), (_, harmless)) in requests(attack).iter().zip(&harmless) {
                let Some(snippet) = snippet(&snippets, curl, &set, request, place) else {
                    continue;
                };
                let plain = ask(&snippets, curl, &set, harmless).unwrap();
                let expected = arguments(&folder, "/bin/bash", &plain);
                for shell in ["/bin/bash", "/bin/zsh"] {
                    let got = arguments(&folder, shell, &snippet);
                    runs += 1;
                    // `--data` becomes `--data-raw` when there is an `@`, and brackets in the
                    // address ask for `--globoff`.
                    let same = |list: &[String]| {
                        let mut list = options(list);
                        list.retain(|o| !matches!(o.as_str(), "--globoff" | "-g"));
                        list
                    };
                    assert_eq!(
                        same(&got),
                        same(&expected),
                        "{place}: {attack:?}\n{snippet}"
                    );
                }
            }
        }
    }
    println!("{runs} runs");
}

/// Which kinds of literals and comments a language has.
struct Lexer {
    /// Quotes with `\` escapes.
    quotes: &'static [char],
    /// Quotes that may go over several lines.
    multiline: &'static [char],
    /// Quotes with nothing special inside but the quote itself.
    raw: &'static [char],
    comments: &'static [&'static str],
    is_csharp: bool,
    is_php: bool,
}

fn lexer(id: &str) -> Lexer {
    let plain = Lexer {
        quotes: &['"', '\''],
        multiline: &[],
        raw: &[],
        comments: &["//", "/*"],
        is_csharp: false,
        is_php: false,
    };
    match id.split('/').next().unwrap() {
        "javascript" | "nodejs" => Lexer {
            quotes: &['"', '\'', '`'],
            multiline: &['`'],
            ..plain
        },
        "python" => Lexer {
            comments: &["#"],
            ..plain
        },
        "go" => Lexer {
            raw: &['`'],
            ..plain
        },
        "php" => Lexer {
            multiline: &['"', '\''],
            comments: &["//", "/*", "#"],
            is_php: true,
            ..plain
        },
        "csharp" => Lexer {
            is_csharp: true,
            ..plain
        },
        _ => plain,
    }
}

/// The program without its literals, and the values of the literals.
fn read(id: &str, snippet: &str) -> Result<(String, Vec<String>), String> {
    let lexer = lexer(id);
    let mut code = String::new();
    let mut literals = Vec::new();
    let mut rest = snippet;
    while let Some(c) = rest.chars().next() {
        if lexer.comments.iter().any(|mark| rest.starts_with(mark)) {
            // Part of the code, so a comment that a value opens is found as a difference.
            let line = rest.lines().next().unwrap();
            code.push_str(line);
            rest = &rest[line.len()..];
            continue;
        }
        let verbatim = lexer.is_csharp && rest.starts_with("@\"");
        if !(verbatim || lexer.quotes.contains(&c) || lexer.raw.contains(&c)) {
            code.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let quote = if verbatim { '"' } else { c };
        rest = &rest[if verbatim { 2 } else { 1 }..];
        let triple: String = [quote, quote].iter().collect();
        if rest.starts_with(&triple) && !verbatim && quote != '`' {
            return Err("a literal with three quotes".into());
        }
        let mut value = String::new();
        loop {
            let Some(c) = rest.chars().next() else {
                return Err("a literal without an end".into());
            };
            rest = &rest[c.len_utf8()..];
            if c == quote {
                if verbatim && rest.starts_with('"') {
                    rest = &rest[1..];
                    value.push('"');
                    continue;
                }
                break;
            }
            let is_raw = verbatim || lexer.raw.contains(&quote);
            // Go takes a carriage return inside of quotes.
            let ends = c == '\n'
                || c == '\r' && !id.starts_with("go/")
                || lexer.is_csharp && matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}');
            if ends && !is_raw && !lexer.multiline.contains(&quote) {
                return Err(format!("a line break in a literal: {value:.60}"));
            }
            if quote == '`' && c == '$' && rest.starts_with('{') && !is_raw {
                return Err("code in a template".into());
            }
            if c != '\\' || is_raw {
                value.push(c);
                continue;
            }
            let next = rest.chars().next().ok_or("a `\\` at the end")?;
            rest = &rest[next.len_utf8()..];
            let code = |rest: &str, n: usize| {
                rest.get(..n)
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            };
            match next {
                _ if lexer.is_php && quote == '\'' => {
                    if !matches!(next, '\\' | '\'') {
                        value.push('\\');
                    }
                    value.push(next);
                }
                'n' => value.push('\n'),
                'r' => value.push('\r'),
                't' => value.push('\t'),
                'b' => value.push('\u{8}'),
                'f' => value.push('\u{c}'),
                'u' => {
                    let code = code(rest, 4).ok_or("a wrong \\u")?;
                    value.push(char::from_u32(code).unwrap_or('?'));
                    rest = &rest[4..];
                }
                '\\' | '"' | '\'' | '`' | '$' => value.push(next),
                other => return Err(format!("the escape \\{other}")),
            }
        }
        code.push_str("<text>");
        literals.push(value);
    }
    // Go writes a back quote as a literal of its own, joined with `+`.
    while code.contains("<text>+<text>") {
        code = code.replace("<text>+<text>", "<text>");
    }
    Ok((code, literals))
}

#[test]
fn no_value_becomes_code() {
    let snippets = Snippets::new(program().into());
    let mut count = 0;
    let mut holes = Vec::new();
    for variant in variants().iter().filter(|v| v.id != "curl/cURL") {
        for set in option_sets(variant) {
            for attack in ATTACKS {
                // One language writes each line of a body as its own literal.
                let lines = vec!["plain"; attack.matches('\n').count() + 1].join("\n");
                for ((place, request), (_, harmless)) in
                    requests(attack).iter().zip(&requests(&lines))
                {
                    let Some(snippet) = snippet(&snippets, variant, &set, request, place) else {
                        continue;
                    };
                    let harmless = ask(&snippets, variant, &set, harmless).unwrap();
                    count += 1;
                    let expected = read(variant.id, &harmless).unwrap().0;
                    let wrong = match read(variant.id, &snippet) {
                        Err(why) => Some(why),
                        Ok((code, _)) if code != expected => Some("other code".into()),
                        // The value itself arrives, where the language does not encode it.
                        Ok((_, literals)) => {
                            let line: String = attack.chars().filter(|c| !c.is_control()).collect();
                            (*place == "headers"
                                && !literals.iter().any(|text| text.ends_with(&line)))
                            .then(|| "the value is lost".into())
                        }
                    };
                    if let Some(why) = wrong {
                        let hole = format!("{attack:?}: {why}\n{snippet}");
                        holes.push((format!("{} {place}", variant.id), hole));
                    }
                }
            }
        }
    }
    println!("{count} snippets");
    // One example of each kind.
    let mut kinds = std::collections::BTreeMap::new();
    for (place, hole) in &holes {
        kinds.entry(place).or_insert(hole);
    }
    kinds
        .iter()
        .for_each(|(place, hole)| println!("{place}: {hole}"));
    assert_eq!(holes.len(), 0);
}

/// What no snippet can say safely is refused before a generator sees it, in every language.
#[test]
fn refused_before_the_generator() {
    let snippets = Snippets::new(program().into());
    let base = || SnippetRequest {
        method: "GET".into(),
        url: "http://a/".into(),
        ..SnippetRequest::default()
    };
    let header = |name: &str, value: &str| SnippetRequest {
        headers: vec![(name.into(), value.into())],
        ..base()
    };
    let typed_part = |kind: &str| SnippetRequest {
        body: SnippetBody::FormData(vec![part(
            "a",
            SnippetPartValue::Text("b".into()),
            Some(kind),
        )]),
        ..base()
    };
    let refused = [
        SnippetRequest {
            method: "GET`id`".into(),
            ..base()
        },
        SnippetRequest {
            method: "GET -o /tmp/x".into(),
            ..base()
        },
        SnippetRequest {
            method: "GET\"); x(\"".into(),
            ..base()
        },
        SnippetRequest {
            method: String::new(),
            ..base()
        },
        SnippetRequest {
            url: "file:///etc/passwd".into(),
            ..base()
        },
        SnippetRequest {
            url: "http://a:80;id/".into(),
            ..base()
        },
        SnippetRequest {
            url: String::new(),
            ..base()
        },
        // curl reads `@name` as a file with headers.
        header("@/etc/hosts", "x"),
        header("a b", "x"),
        header("a", "x\r\nHost: b"),
        header("a", "\u{0}"),
        // curl sends the lines of the file as headers.
        typed_part("text/plain;headers=@/etc/hosts"),
        typed_part("text/plain;filename=\"x\""),
        typed_part("text/plain' ; id ; '"),
        typed_part("text"),
    ];
    for variant in variants() {
        for (i, request) in refused.iter().enumerate() {
            let got = ask(&snippets, variant, &SnippetOptions::default(), request);
            assert!(
                matches!(got, Err(SnippetError::Unsupported(_))),
                "{} {i}: {got:?}",
                variant.id
            );
        }
    }
}
