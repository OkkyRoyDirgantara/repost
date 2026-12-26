//! A small HTTP client that builds requests like postman-runtime, so that what arrives at the
//! server can be compared with a recording. Test support only: the application has its engine.

use super::backend::Jar;
use api_scripts::{ResponseBody, ScriptResponse, SentBody, SentHeader, SentRequest, SubError};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;

/// Larger bodies go into a file, as the contract of `ScriptBackend` asks.
const IN_MEMORY: usize = 5 << 20;

pub struct Sent {
    pub request: SentRequest,
    pub response: Result<ScriptResponse, SubError>,
}

fn js_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn is_on(row: &&Value) -> bool {
    row.get("disabled") != Some(&Value::Bool(true))
}

fn rows<'a>(of: &'a Value, name: &str) -> impl Iterator<Item = &'a Value> {
    of.get(name).and_then(Value::as_array).into_iter().flatten()
}

fn text(of: &Value, name: &str) -> String {
    let value = of.get(name).filter(|value| !value.is_null());
    value.map(js_string).unwrap_or_default()
}

/// The address of a request, before variables are filled in.
pub fn url_text(url: &Value) -> String {
    if !url.is_object() {
        return js_string(url);
    }
    let joined = |name: &str, with: &str| match url.get(name) {
        Some(Value::Array(parts)) => parts.iter().map(js_string).collect::<Vec<_>>().join(with),
        Some(value) if !value.is_null() => js_string(value),
        _ => String::new(),
    };
    let mut out = String::new();
    if !joined("protocol", "").is_empty() {
        out = joined("protocol", "") + "://";
    }
    out += &joined("host", ".");
    if !joined("port", "").is_empty() {
        out = out + ":" + &joined("port", "");
    }
    if url.get("path").is_some() {
        for part in joined("path", "/").split('/') {
            let variable = part.strip_prefix(':').and_then(|name| {
                rows(url, "variable")
                    .filter(|v| text(v, "key") == name)
                    .last()
            });
            out.push('/');
            out += &variable.map_or(part.to_owned(), |v| text(v, "value"));
        }
    }
    let query = rows(url, "query")
        .filter(is_on)
        .map(|q| match q.get("value") {
            None | Some(Value::Null) => text(q, "key"),
            Some(value) => format!("{}={}", text(q, "key"), js_string(value)),
        });
    let query: Vec<String> = query.collect();
    if !query.is_empty() {
        out = out + "?" + &query.join("&");
    }
    if !joined("hash", "").is_empty() {
        out = out + "#" + &joined("hash", "");
    }
    out
}

fn percent(text: &str) -> String {
    let byte = |b: u8| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => (b as char).to_string(),
        b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => (b as char).to_string(),
        b => format!("%{b:02X}"),
    };
    text.bytes().map(byte).collect()
}

struct Body {
    bytes: Vec<u8>,
    shown: SentBody,
    /// Content types that stand before and after the headers of the runtime.
    early: Option<String>,
    late: Option<String>,
}

fn body(request: &Value, fill: &dyn Fn(&str) -> String) -> Option<Body> {
    let body = request.get("body").filter(|body| body.is_object())?;
    let mode = text(body, "mode");
    let pairs = || -> Vec<(String, String)> {
        let row = |row: &Value| (fill(&text(row, "key")), fill(&text(row, "value")));
        rows(body, &mode).filter(is_on).map(row).collect()
    };
    match mode.as_str() {
        "raw" => {
            let raw = fill(&text(body, "raw"));
            let language = body
                .pointer("/options/raw/language")
                .and_then(Value::as_str);
            let kind = match language {
                Some("json") => "application/json",
                Some("xml") => "application/xml",
                Some("html") => "text/html",
                Some("javascript") => "application/javascript",
                _ => "text/plain",
            };
            (!raw.is_empty()).then(|| Body {
                bytes: raw.clone().into_bytes(),
                shown: SentBody::Text(raw),
                early: Some(kind.into()),
                late: None,
            })
        }
        "urlencoded" => {
            let rows = pairs();
            let pair = |(key, value): &(String, String)| percent(key) + "=" + &percent(value);
            Some(Body {
                bytes: rows
                    .iter()
                    .map(pair)
                    .collect::<Vec<_>>()
                    .join("&")
                    .into_bytes(),
                shown: SentBody::Rows(rows),
                early: None,
                late: Some("application/x-www-form-urlencoded".into()),
            })
        }
        "formdata" => {
            let mark = format!("--------------------------{:024}", 7);
            let rows = pairs();
            let part = |(key, value): &(String, String)| {
                format!(
                    "--{mark}\r\nContent-Disposition: form-data; name=\"{key}\"\r\n\r\n{value}\r\n"
                )
            };
            let parts: String = rows.iter().map(part).collect();
            Some(Body {
                bytes: format!("{parts}--{mark}--\r\n").into_bytes(),
                shown: SentBody::Rows(rows),
                early: None,
                late: Some(format!("multipart/form-data; boundary={mark}")),
            })
        }
        _ => None,
    }
}

/// Sends one request of an item. Redirects are followed, like in the runtime, and cookies go
/// into `jar`.
pub async fn send(
    item: &Value,
    fill: &(dyn Fn(&str) -> String + Sync),
    jar: &Mutex<Jar>,
    max_body: u64,
) -> Sent {
    let request = &item["request"];
    let method = request
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET");
    let method = method.to_ascii_uppercase();
    let mut address = fill(&url_text(request.get("url").unwrap_or(request)));
    if !address.contains("://") {
        address = format!("http://{address}");
    }
    let mut sent = SentRequest {
        method: method.clone(),
        url: address.clone(),
        ..SentRequest::default()
    };
    let mut url = match url::Url::parse(&address) {
        Ok(url) => url,
        Err(error) => {
            let error = SubError::new(None, format!("Invalid URI \"{address}\": {error}"));
            return Sent {
                request: sent,
                response: Err(error),
            };
        }
    };
    sent.url = url.to_string();

    let mut headers: Vec<SentHeader> = Vec::new();
    for row in rows(request, "header").filter(is_on) {
        let (name, value) = (fill(&text(row, "key")), fill(&text(row, "value")));
        // The same name twice is sent twice. In another case the last one wins.
        headers.retain(|h| h.name == name || !h.name.eq_ignore_ascii_case(&name));
        let is_own = true;
        headers.push(SentHeader {
            name,
            value,
            is_own,
        });
    }
    let mut body = body(request, fill);
    let keeps_body = item.pointer("/protocolProfileBehavior/disableBodyPruning");
    if matches!(
        method.as_str(),
        "GET" | "COPY" | "HEAD" | "PURGE" | "UNLOCK"
    ) && keeps_body != Some(&Value::Bool(true))
    {
        // Scripts still see it.
        sent.body = body.take().map_or(SentBody::Other, |body| body.shown);
    }
    let mut add = |name: &str, value: String| {
        if !headers.iter().any(|h| h.name.eq_ignore_ascii_case(name)) {
            let (name, is_own) = (name.to_owned(), false);
            headers.push(SentHeader {
                name,
                value,
                is_own,
            });
        }
    };
    if let Some(kind) = body.as_ref().and_then(|body| body.early.clone()) {
        add("Content-Type", kind);
    }
    add("User-Agent", "PostmanRuntime/7.57.0".into());
    add("Accept", "*/*".into());
    add("Cache-Control", "no-cache".into());
    add("Postman-Token", api_scripts::uuid());
    let host = url.host_str().unwrap_or_default().to_owned();
    add(
        "Host",
        url.port()
            .map_or(host.clone(), |port| format!("{host}:{port}")),
    );
    add("Accept-Encoding", "gzip, deflate, br".into());
    add("Connection", "keep-alive".into());
    if let Some(kind) = body.as_ref().and_then(|body| body.late.clone()) {
        add("Content-Type", kind);
    }
    match &body {
        Some(body) => add("Content-Length", body.bytes.len().to_string()),
        // As Node does.
        None if matches!(
            method.as_str(),
            "GET" | "HEAD" | "DELETE" | "OPTIONS" | "TRACE"
        ) => {}
        None => add("Content-Length", "0".into()),
    }
    let cookie = jar.lock().unwrap().header(&host, url.path());
    if let Some(cookie) = cookie {
        add("Cookie", cookie);
    }
    sent.headers = headers;
    let bytes = body.map(|body| {
        sent.body = body.shown;
        body.bytes
    });

    let mut headers = sent.headers.clone();
    let (mut verb, mut bytes) = (method, bytes.unwrap_or_default());
    let start = Instant::now();
    for _ in 0..10 {
        let done = exchange(&url, &verb, &headers, &bytes, max_body).await;
        let mut response = match done {
            Ok(response) => response,
            Err(error) => {
                return Sent {
                    request: sent,
                    response: Err(error),
                };
            }
        };
        for (name, value) in &response.headers {
            if name.eq_ignore_ascii_case("set-cookie") {
                jar.lock()
                    .unwrap()
                    .store_header(url.host_str().unwrap_or_default(), value);
            }
        }
        let location = response
            .headers
            .iter()
            .find(|h| h.0.eq_ignore_ascii_case("location"));
        let next = location.and_then(|(_, to)| url.join(to).ok());
        match next.filter(|_| (300..400).contains(&response.status)) {
            Some(next) => {
                let gone = ["content-length", "cookie", "referer", "host"];
                headers.retain(|h| !gone.contains(&h.name.to_ascii_lowercase().as_str()));
                let host = format!(
                    "{}:{}",
                    next.host_str().unwrap_or_default(),
                    next.port().unwrap_or(80)
                );
                for (name, value) in [("Referer", url.to_string()), ("Host", host)] {
                    headers.push(SentHeader {
                        name: name.into(),
                        value,
                        is_own: false,
                    });
                }
                url = next;
                (verb, bytes) = ("GET".into(), Vec::new());
            }
            None => {
                response.time = start.elapsed();
                response.url = url.to_string();
                return Sent {
                    request: sent,
                    response: Ok(response),
                };
            }
        }
    }
    let error = SubError::new(
        None,
        "Exceeded maxRedirects. Probably stuck in a redirect loop",
    );
    Sent {
        request: sent,
        response: Err(error),
    }
}

struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The start of the names of all files with bodies that this process writes.
pub fn body_prefix() -> String {
    format!("script-test-body-{}-", std::process::id())
}

/// Keeps a small body in memory and a large one in a file.
struct Store {
    memory: Vec<u8>,
    file: Option<(tokio::fs::File, TempFile)>,
    len: u64,
    max: u64,
}

impl Store {
    async fn add(&mut self, piece: &[u8]) -> Result<(), SubError> {
        self.len += piece.len() as u64;
        if self.len > self.max {
            return Err(SubError::too_large(self.max));
        }
        if self.file.is_none() && self.memory.len() + piece.len() > IN_MEMORY {
            let name = format!("{}{}", body_prefix(), api_scripts::uuid());
            // The guard comes first: this future can be dropped at each `await`.
            let guard = TempFile(std::env::temp_dir().join(name));
            let mut file = tokio::fs::File::create(&guard.0).await.unwrap();
            file.write_all(&std::mem::take(&mut self.memory))
                .await
                .unwrap();
            self.file = Some((file, guard));
        }
        match &mut self.file {
            Some((file, _)) => file.write_all(piece).await.unwrap(),
            None => self.memory.extend_from_slice(piece),
        }
        Ok(())
    }

    async fn finish(self) -> ResponseBody {
        match self.file {
            Some((mut file, guard)) => {
                file.flush().await.unwrap();
                ResponseBody::File {
                    path: guard.0.clone(),
                    len: self.len,
                    keep: Some(Arc::new(guard)),
                }
            }
            None => ResponseBody::Memory(self.memory.into()),
        }
    }
}

async fn exchange(
    url: &url::Url,
    method: &str,
    headers: &[SentHeader],
    body: &[u8],
    max_body: u64,
) -> Result<ScriptResponse, SubError> {
    let broken = |e: std::io::Error| SubError::new(Some("ECONNRESET"), e.to_string());
    let bad = |text: &str| SubError::new(None, text);
    let (host, port) = (
        url.host_str().unwrap_or_default(),
        url.port_or_known_default().unwrap_or(80),
    );
    // Names of other hosts are played by the server on this computer.
    let ip = if host.ends_with(".test") {
        "127.0.0.1"
    } else {
        host
    };
    let refused = || {
        SubError::new(
            Some("ECONNREFUSED"),
            format!("connect ECONNREFUSED {ip}:{port}"),
        )
    };
    let ip: std::net::IpAddr = ip
        .parse()
        .map_err(|_| SubError::new(Some("ENOTFOUND"), format!("getaddrinfo ENOTFOUND {host}")))?;
    assert!(ip.is_loopback(), "tests stay on this computer");
    let mut stream = TcpStream::connect((ip, port))
        .await
        .map_err(|_| refused())?;
    let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
    let mut head = format!("{method} {}{query} HTTP/1.1\r\n", url.path());
    for header in headers {
        head += &format!("{}: {}\r\n", header.name, header.value);
    }
    head += "\r\n";
    stream.write_all(head.as_bytes()).await.map_err(broken)?;
    stream.write_all(body).await.map_err(broken)?;

    let mut input = BufReader::new(stream);
    let mut line = String::new();
    input.read_line(&mut line).await.map_err(broken)?;
    let mut parts = line.trim_end().splitn(3, ' ').skip(1);
    let status = parts.next().and_then(|code| code.parse().ok());
    let status = status.ok_or_else(|| bad("Parse Error: no status line"))?;
    let reason = parts.next().unwrap_or_default().to_owned();
    let mut headers: Vec<(String, String)> = Vec::new();
    loop {
        line.clear();
        input.read_line(&mut line).await.map_err(broken)?;
        match line.trim_end().split_once(':') {
            Some((name, value)) => headers.push((name.to_owned(), value.trim().to_owned())),
            None => break,
        }
    }
    let get = |name: &str| {
        headers
            .iter()
            .find(|h| h.0.eq_ignore_ascii_case(name))
            .map(|h| h.1.as_str())
    };
    let mut buffer = vec![0; 64 << 10];
    let is_chunked = get("transfer-encoding") == Some("chunked");
    let mut left: u64 = get("content-length")
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    let room = usize::try_from(left).unwrap_or(IN_MEMORY).min(IN_MEMORY);
    let mut store = Store {
        memory: Vec::with_capacity(room),
        file: None,
        len: 0,
        max: max_body,
    };
    loop {
        if is_chunked {
            line.clear();
            input.read_line(&mut line).await.map_err(broken)?;
            left = u64::from_str_radix(line.trim(), 16).map_err(|_| bad("Parse Error: chunk"))?;
        }
        let is_last = left == 0 || !is_chunked;
        while left > 0 {
            let room = buffer
                .len()
                .min(usize::try_from(left).unwrap_or(usize::MAX));
            let got = input.read(&mut buffer[..room]).await.map_err(broken)?;
            if got == 0 {
                return Err(SubError::new(Some("ECONNRESET"), "aborted"));
            }
            store.add(&buffer[..got]).await?;
            left -= got as u64;
        }
        if is_last {
            break;
        }
        line.clear();
        input.read_line(&mut line).await.map_err(broken)?;
    }
    Ok(ScriptResponse {
        status,
        reason,
        received: store.len,
        body: store.finish().await,
        headers,
        time: std::time::Duration::ZERO,
        url: url.to_string(),
    })
}

/// A request that is done, as `tools/script-tests/record.mjs` writes it.
pub fn request_event(sent: &Sent) -> Value {
    let result = match &sent.response {
        Ok(response) => json!(response.status),
        Err(error) => json!(error.message),
    };
    json!(["request", sent.request.method, sent.request.url, result])
}
