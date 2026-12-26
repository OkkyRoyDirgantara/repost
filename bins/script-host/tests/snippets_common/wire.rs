//! What the application sends for a request, what a snippet sends, and whether that is the same.

use std::path::Path;

use api_engine::auth::{AuthParams, ParamValue};
use api_engine::http::body::{Body, FormPart, Language, PartValue, guess_type};
use api_engine::http::header::Origin;
use api_engine::http::request::AuthStep;
use api_engine::http::{Engine, Request};
use api_scripts::snippets::{
    Login, LoginKind, SnippetBody, SnippetPart, SnippetPartValue, SnippetRequest,
};
use api_testkit::recorder::Recorded;

/// What the application has to do with a request of the engine to get a snippet for it.
pub async fn for_snippet(engine: &Engine, url: &str, request: &Request) -> SnippetRequest {
    let (headers, _) = engine.preview(request).await.unwrap();
    let headers = headers
        .iter()
        .filter(|f| f.origin != Origin::Automatic || f.is("content-type") || f.is("cookie"))
        .map(|f| (f.name.clone(), f.text()))
        .collect();
    // The engine leaves out the body of these methods, unless the request says otherwise.
    let is_bare = ["GET", "HEAD", "COPY", "PURGE", "UNLOCK"].contains(&request.method.as_str());
    let body = match &request.body {
        _ if is_bare && !request.settings.disable_body_pruning => SnippetBody::None,
        Body::None | Body::Bytes(_) => SnippetBody::None,
        Body::Raw { text, .. } => SnippetBody::Raw(text.clone()),
        Body::UrlEncoded(rows) => SnippetBody::UrlEncoded(rows.clone()),
        Body::File(path) => SnippetBody::File(path.clone()),
        Body::GraphQl {
            query,
            operation_name,
            variables,
        } => SnippetBody::GraphQl {
            query: query.clone().unwrap_or_default(),
            operation_name: operation_name.clone(),
            variables: variables.clone(),
        },
        Body::FormData(parts) => SnippetBody::FormData(parts.iter().map(part).collect()),
    };
    let login = match &request.auth {
        Some(AuthStep::Sign { kind, params }) if kind == "digest" => Some(Login {
            kind: LoginKind::Digest,
            username: attribute(params, "username"),
            password: attribute(params, "password"),
            domain: String::new(),
        }),
        _ => None,
    };
    SnippetRequest {
        method: request.method.clone(),
        url: url.to_owned(),
        headers,
        body,
        login,
    }
}

pub fn attribute(params: &AuthParams, name: &str) -> String {
    match params.get(name) {
        Some(ParamValue::Text(text)) => text.clone(),
        _ => String::new(),
    }
}

pub fn part(part: &FormPart) -> SnippetPart {
    let guessed = |path: &Path| guess_type(&path.to_string_lossy()).map(str::to_owned);
    let (value, guess) = match &part.value {
        PartValue::Text(text) => (SnippetPartValue::Text(text.clone()), None),
        PartValue::Files(paths) => (
            SnippetPartValue::Files(paths.clone()),
            paths.first().and_then(|path| guessed(path)),
        ),
        PartValue::Bytes(_) => unreachable!("not in these requests"),
    };
    SnippetPart {
        name: part.name.clone(),
        value,
        content_type: part.content_type.clone().or(guess),
    }
}

/// A request in the parts that count.
#[derive(Debug, PartialEq)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub query: Vec<(Vec<u8>, Vec<u8>)>,
    pub headers: Vec<(String, String)>,
    pub body: Content,
}

#[derive(Debug, PartialEq)]
pub enum Content {
    Bytes(Vec<u8>),
    Form(Vec<(Vec<u8>, Vec<u8>)>),
    /// Head and bytes of each part.
    Parts(Vec<(Vec<String>, Vec<u8>)>),
}

pub fn decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok());
        match (bytes[i], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 2;
            }
            (b'+', _) => out.push(b' '),
            (byte, _) => out.push(byte),
        }
        i += 1;
    }
    out
}

pub fn pairs(text: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
    let pair = |piece: &str| {
        let (key, value) = piece.split_once('=').unwrap_or((piece, ""));
        (decode(key), decode(value))
    };
    text.split('&')
        .filter(|piece| !piece.is_empty())
        .map(pair)
        .collect()
}

/// What curl and the application add for themselves.
pub const OWN: [&str; 7] = [
    "user-agent",
    "accept",
    "accept-encoding",
    "cache-control",
    "connection",
    "content-length",
    "expect",
];

pub fn seen(recorded: &Recorded, typed: &[(String, String)]) -> Seen {
    let head = recorded.head_text();
    let mut lines = head.lines();
    let mut first = lines.next().unwrap().split(' ');
    let (method, target) = (first.next().unwrap(), first.next().unwrap());
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut headers = Vec::new();
    let mut boundary = None;
    for line in lines.take_while(|line| !line.is_empty()) {
        let (name, value) = line.split_once(':').unwrap();
        let (name, mut value) = (name.to_ascii_lowercase(), value.trim().to_owned());
        if let Some(("multipart/form-data", mark)) = value.clone().split_once("; boundary=") {
            boundary = Some(format!("--{mark}"));
            value = "multipart/form-data".into();
        }
        let is_typed = typed
            .iter()
            .any(|(typed, _)| typed.eq_ignore_ascii_case(&name));
        if is_typed || !OWN.contains(&name.as_str()) {
            headers.push((name, value));
        }
    }
    headers.sort();
    let is_form = headers
        .iter()
        .any(|(_, value)| value == "application/x-www-form-urlencoded");
    let body = match boundary {
        Some(boundary) => Content::Parts(parts(&recorded.body, boundary.as_bytes())),
        None if is_form => Content::Form(pairs(std::str::from_utf8(&recorded.body).unwrap())),
        None => Content::Bytes(recorded.body.clone()),
    };
    Seen {
        method: method.into(),
        path: path.into(),
        query: pairs(query),
        headers,
        body,
    }
}

pub fn parts(body: &[u8], boundary: &[u8]) -> Vec<(Vec<String>, Vec<u8>)> {
    let find = |text: &[u8], what: &[u8]| text.windows(what.len()).position(|w| w == what);
    let mut rest = &body[find(body, boundary).unwrap() + boundary.len()..];
    let mut out = Vec::new();
    while rest.starts_with(b"\r\n") {
        let start = find(rest, b"\r\n\r\n").unwrap();
        let mut head: Vec<String> = String::from_utf8_lossy(&rest[2..start])
            .lines()
            // The application adds this second form of a name that is not ASCII. curl can't.
            .map(|line| line.split("; filename*=").next().unwrap().to_owned())
            .collect();
        head.sort();
        let end = find(rest, &[b"\r\n", boundary].concat()).unwrap();
        out.push((head, rest[start + 4..end].to_vec()));
        rest = &rest[end + 2 + boundary.len()..];
    }
    assert!(rest.starts_with(b"--"), "the last part has no end");
    out
}

/// JSON without the white space between its parts: that is what "multiline: off" takes away.
pub fn squeeze(seen: &mut Seen) {
    let Content::Bytes(bytes) = &mut seen.body else {
        return;
    };
    if serde_json::from_slice::<serde_json::Value>(bytes).is_ok() {
        let (mut inside, mut escaped) = (false, false);
        bytes.retain(|b| {
            let keep = inside || !b.is_ascii_whitespace();
            inside ^= *b == b'"' && !escaped;
            escaped = *b == b'\\' && !escaped;
            keep
        });
    }
}

pub fn raw(text: &str, language: Language) -> Body {
    Body::Raw {
        text: text.into(),
        language: Some(language),
    }
}

pub fn text(name: &str, value: &str) -> FormPart {
    FormPart {
        name: name.into(),
        value: PartValue::Text(value.into()),
        content_type: None,
        file_name: None,
    }
}

/// xorshift: the same requests in every run, unless `FUZZ_SEED` is set.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, end: usize) -> usize {
        (self.next() % end as u64) as usize
    }

    pub fn pick<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.below(list.len())]
    }

    /// Pieces that mean something to a shell, to curl, to JSON or to an address.
    pub fn text(&mut self, most: usize) -> String {
        const PIECES: [&str; 66] = [
            "a",
            "Key",
            "x y",
            "'",
            "\"",
            "`",
            "\\",
            "\\n",
            "\n",
            "\r\n",
            "\r",
            "\t",
            "$",
            "${x}",
            "$(id)",
            "{",
            "}",
            "[",
            "]",
            "[1-3]",
            "{a,b}",
            "<",
            ">",
            "&",
            "=",
            "?",
            "#",
            "/",
            "//",
            ":",
            ";",
            ",",
            "%",
            "%20",
            "%zz",
            "+",
            "@",
            "!",
            "!!",
            "~",
            "^",
            "|",
            "*",
            "é",
            "日本",
            "😀",
            "\u{2028}",
            "\u{1b}[0m",
            "\u{7f}",
            "\u{85}",
            "\u{3}",
            "null",
            "0",
            "\\u0027",
            "''",
            "'\\''",
            "--",
            "-o",
            " ",
            "  ",
            "\u{feff}",
            ".",
            "..",
            ";type=a/b",
            "\\\n",
            "\\'",
        ];
        (0..self.below(most + 1))
            .map(|_| self.pick(&PIECES))
            .collect()
    }

    pub fn line(&mut self, most: usize) -> String {
        let text = self.text(most);
        text.chars().filter(|c| !c.is_control()).collect()
    }

    pub fn json(&mut self, depth: usize) -> serde_json::Value {
        match self.below(if depth > 2 { 4 } else { 6 }) {
            0 | 1 => self.text(5).into(),
            2 => self.next().into(),
            3 => serde_json::Value::Null,
            4 => (0..self.below(4)).map(|_| self.json(depth + 1)).collect(),
            _ => {
                let rows = (0..self.below(4)).map(|_| (self.text(3), self.json(depth + 1)));
                serde_json::Value::Object(rows.collect())
            }
        }
    }

    pub fn body(&mut self, folder: &Path) -> Body {
        match self.below(9) {
            0 => Body::None,
            1 | 2 => raw(&self.text(12), Language::Text),
            3 => {
                let value = self.json(0);
                let text = match self.below(2) {
                    0 => value.to_string(),
                    _ => serde_json::to_string_pretty(&value).unwrap(),
                };
                raw(&text, Language::Json)
            }
            4 => {
                let rows = (0..self.below(5)).map(|_| (self.text(3), self.text(5)));
                Body::UrlEncoded(rows.collect())
            }
            5 | 6 => {
                let rows = (0..self.below(5)).map(|_| {
                    // curl can't send a name with `=`: the application says so.
                    let name = self.text(3).replace('=', "_");
                    let mut row = text(&name, &self.text(6));
                    if self.below(4) == 0 {
                        row.value = PartValue::Files(vec![self.file(folder)]);
                    }
                    let types = ["text/plain", "a/b; charset=utf-8", "application/json"];
                    row.content_type = (self.below(3) == 0).then(|| self.pick(&types).to_owned());
                    row
                });
                Body::FormData(rows.collect())
            }
            7 => Body::File(self.file(folder)),
            _ => Body::GraphQl {
                query: Some(self.text(10)),
                operation_name: (self.below(3) == 0).then(|| self.text(3)),
                variables: (self.below(2) == 0).then(|| self.json(0).to_string()),
            },
        }
    }

    pub fn file(&mut self, folder: &Path) -> std::path::PathBuf {
        let name = self.line(4).replace('/', "_");
        let path = folder.join(format!("f{name}{}", self.pick(&["", ".json", ".png"])));
        std::fs::write(&path, self.text(9)).unwrap();
        path
    }

    pub fn request(&mut self, url: &str, folder: &Path) -> Request {
        let methods = [
            "GET", "POST", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "QUERY",
        ];
        let mut request = Request::new(self.pick(&methods), url);
        for _ in 0..self.below(4) {
            let names = [
                "X-A",
                "x-a",
                "X-!#$%&'*+-.^_`|~",
                "Accept",
                "User-Agent",
                "Referer",
                "Cookie",
                "Content-Type",
                "Authorization",
                "Host",
                "If-None-Match",
                "constructor",
            ];
            let value = self.line(6).trim().to_owned();
            let name = self.pick(&names);
            // curl sends one host only, and two are an error for every server.
            if name == "Host" && request.headers.iter().any(|field| field.is(name)) {
                continue;
            }
            request = request.header(name, &value);
        }
        if self.below(4) == 0 {
            // Not the first colon: that one ends the name.
            let user = self.line(3).replace(':', "");
            let password = self.line(4);
            request = request.auth("basic", [("username", &*user), ("password", &*password)]);
        }
        request.settings.disable_body_pruning = self.below(3) == 0;
        request.body(self.body(folder))
    }
}
