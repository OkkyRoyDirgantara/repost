//! A minimal HTTP/1.1 client for the spike: plain TCP, one connection per
//! request. Only there to compare what is sent; the real engine is U4.

use crate::{
    cookies::Jar,
    scopes::{Scopes, js_string},
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::Mutex,
    time::{Duration, Instant},
};

pub struct Response {
    pub code: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub time_ms: u64,
}

pub struct Sent {
    /// The request as it went out, in the shape of the SDK.
    pub request: Value,
    pub host: String,
    pub path: String,
    pub response: Result<Response, Value>,
}

fn list<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v.get(key).and_then(Value::as_array).into_iter().flatten().filter(|p| p.get("disabled").and_then(Value::as_bool) != Some(true))
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).filter(|v| !v.is_null()).map(js_string).unwrap_or_default()
}

/// Text of an SDK url object, before variables are filled.
pub fn url_text(url: &Value) -> String {
    let Value::Object(_) = url else { return js_string(url) };
    let joined = |key: &str, sep: &str| match url.get(key) {
        Some(Value::Array(a)) => a.iter().map(js_string).collect::<Vec<_>>().join(sep),
        Some(v) if !v.is_null() => js_string(v),
        _ => String::new(),
    };
    let mut out = String::new();
    let protocol = joined("protocol", "");
    if !protocol.is_empty() {
        out = protocol + "://";
    }
    out += &joined("host", ".");
    let port = joined("port", "");
    if !port.is_empty() {
        out = out + ":" + &port;
    }
    if url.get("path").is_some() {
        let vars: Vec<(String, String)> = list(url, "variable").map(|v| (text(v, "key"), text(v, "value"))).collect();
        for part in joined("path", "/").split('/') {
            out.push('/');
            let known = part.strip_prefix(':').and_then(|n| vars.iter().find(|v| v.0 == n));
            out += known.map_or(part, |v| &v.1);
        }
    }
    let query: Vec<String> = list(url, "query")
        .map(|q| match q.get("value") {
            None | Some(Value::Null) => text(q, "key"),
            Some(v) => format!("{}={}", text(q, "key"), js_string(v)),
        })
        .collect();
    if !query.is_empty() {
        out = out + "?" + &query.join("&");
    }
    out
}

fn percent(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// Content type of a raw body, from the language chosen in the editor.
fn raw_type(body: &Value) -> &'static str {
    match body.pointer("/options/raw/language").and_then(Value::as_str) {
        Some("json") => "application/json",
        Some("xml") => "application/xml",
        Some("html") => "text/html",
        Some("javascript") => "application/javascript",
        _ => "text/plain",
    }
}

/// Body bytes, a content type placed before our own headers, and one placed after.
fn body_of(request: &Value, vars: &Scopes) -> (Option<Vec<u8>>, Option<String>, Option<String>) {
    let Some(body) = request.get("body").filter(|b| b.is_object()) else { return (None, None, None) };
    match body.get("mode").and_then(Value::as_str) {
        Some("raw") => {
            let raw = vars.resolve(&text(body, "raw"));
            if raw.is_empty() { (None, None, None) } else { (Some(raw.into_bytes()), Some(raw_type(body).into()), None) }
        }
        Some("urlencoded") => {
            let pairs: Vec<String> = list(body, "urlencoded")
                .map(|p| format!("{}={}", percent(&vars.resolve(&text(p, "key"))), percent(&vars.resolve(&text(p, "value")))))
                .collect();
            (Some(pairs.join("&").into_bytes()), None, Some("application/x-www-form-urlencoded".into()))
        }
        Some("formdata") => {
            let mark = format!("--------------------------{:024}", u64::from_str_radix(&crate::uuid()[..8], 16).unwrap_or(1));
            let mut out = String::new();
            for p in list(body, "formdata").filter(|p| text(p, "type") != "file") {
                out += &format!("--{mark}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{}\r\n", vars.resolve(&text(p, "key")), vars.resolve(&text(p, "value")));
            }
            out += &format!("--{mark}--\r\n");
            (Some(out.into_bytes()), None, Some(format!("multipart/form-data; boundary={mark}")))
        }
        _ => (None, None, None),
    }
}

/// `room` is asked before each part of the body is kept; `false` ends the request.
pub fn send(request: &Value, vars: &Scopes, jar: &Mutex<Jar>, room: &mut dyn FnMut(usize) -> bool) -> Sent {
    let method = request.get("method").and_then(Value::as_str).unwrap_or("GET").to_ascii_uppercase();
    let url = match request {
        Value::String(s) => s.clone(),
        r => r.get("url").map(url_text).unwrap_or_default(),
    };
    let mut url = vars.resolve(&url);
    if !url.contains("://") {
        url = format!("http://{url}");
    }
    let fail = |message: String, code: &str| json!({ "name": "Error", "message": message, "code": code, "errno": code });
    let parsed = match url::Url::parse(&url) {
        Ok(u) => u,
        Err(e) => {
            let response = Err(fail(format!("Invalid URI \"{url}\": {e}"), "ERR_INVALID_URL"));
            return Sent { request: request.clone(), host: String::new(), path: String::new(), response };
        }
    };
    let host = parsed.host_str().unwrap_or_default().to_owned();
    let port = parsed.port_or_known_default().unwrap_or(80);
    let target = match parsed.query() {
        Some(q) => format!("{}?{q}", parsed.path()),
        None => parsed.path().to_owned(),
    };

    let own: Vec<Value> = request
        .get("header")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|h| {
            let mut h = h.clone();
            h["key"] = json!(vars.resolve(&text(&h, "key")));
            h["value"] = json!(vars.resolve(&text(&h, "value")));
            h
        })
        .collect();
    let mut headers: Vec<(String, String)> = Vec::new();
    for h in own.iter().filter(|h| h.get("disabled").and_then(Value::as_bool) != Some(true)) {
        let key = text(h, "key");
        // Same name: all are sent. Same name in another case: the last one wins.
        headers.retain(|x| x.0 == key || !x.0.eq_ignore_ascii_case(&key));
        headers.push((key, text(h, "value")));
    }
    let (body, early, late) = body_of(request, vars);
    let has = |headers: &[(String, String)], name: &str| headers.iter().any(|h| h.0.eq_ignore_ascii_case(name));
    let mut add = |name: &str, value: String| {
        if !has(&headers, name) {
            headers.push((name.into(), value));
        }
    };
    if let Some(t) = early {
        add("Content-Type", t);
    }
    add("User-Agent", "PostmanRuntime/7.57.0".into());
    add("Accept", "*/*".into());
    add("Cache-Control", "no-cache".into());
    add("Postman-Token", crate::uuid());
    add("Host", parsed.port().map_or(host.clone(), |p| format!("{host}:{p}")));
    add("Accept-Encoding", "gzip, deflate, br".into());
    add("Connection", "keep-alive".into());
    if let Some(t) = late {
        add("Content-Type", t);
    }
    match &body {
        Some(b) => add("Content-Length", b.len().to_string()),
        None if matches!(method.as_str(), "POST" | "PUT" | "PATCH") => add("Content-Length", "0".into()),
        None => {}
    }
    let cookie = jar.lock().ok().and_then(|j| j.header(&host, parsed.path()));
    if let Some(c) = cookie {
        add("Cookie", c);
    }

    // What `pm.request` shows in tests: own headers, also the inactive ones, then ours.
    let mut shown = own;
    for (k, v) in &headers {
        if !shown.iter().any(|h| text(h, "key").eq_ignore_ascii_case(k)) {
            shown.push(json!({ "key": k, "value": v, "system": true }));
        }
    }
    let mut out = if request.is_object() { request.clone() } else { json!({}) };
    out["method"] = json!(method);
    // The encoded form, as it went out.
    out["url"] = json!(if parsed.query().is_none() && !url.contains("%") && url.is_ascii() { url } else { parsed.to_string() });
    out["header"] = json!(shown);
    if let Some(raw) = out.pointer_mut("/body/raw") {
        *raw = json!(vars.resolve(&js_string(raw)));
    }

    let start = Instant::now();
    let response = exchange(&host, port, &method, &target, &headers, body.as_deref(), room).map(|(code, reason, headers, body)| Response {
        code,
        reason,
        headers,
        body,
        time_ms: start.elapsed().as_millis() as u64,
    });
    let response = response.map_err(|e| match e.kind() {
        std::io::ErrorKind::ConnectionRefused => fail(format!("connect ECONNREFUSED {host}:{port}"), "ECONNREFUSED"),
        _ => fail(e.to_string(), "ECONNRESET"),
    });
    if let Ok(r) = &response
        && let Ok(mut j) = jar.lock()
    {
        for (_, v) in r.headers.iter().filter(|h| h.0.eq_ignore_ascii_case("set-cookie")) {
            j.store_header(&host, v);
        }
    }
    Sent { request: out, path: parsed.path().to_owned(), host, response }
}

type Raw = (u16, String, Vec<(String, String)>, Vec<u8>);

fn exchange(host: &str, port: u16, method: &str, target: &str, headers: &[(String, String)], body: Option<&[u8]>, room: &mut dyn FnMut(usize) -> bool) -> std::io::Result<Raw> {
    let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_owned());
    let addr = (host, port).to_socket_addrs()?.next().ok_or_else(|| bad("no address"))?;
    // The spike never talks to anything but its own test server.
    if !addr.ip().is_loopback() {
        return Err(bad("only loopback addresses are allowed in the spike"));
    }
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut head = format!("{method} {target} HTTP/1.1\r\n");
    for (k, v) in headers {
        head += &format!("{k}: {v}\r\n");
    }
    head += "\r\n";
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.unwrap_or_default())?;

    let mut r = BufReader::new(stream);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut parts = line.trim_end().splitn(3, ' ');
    let code = parts.nth(1).and_then(|c| c.parse().ok()).ok_or_else(|| bad("no status line"))?;
    let reason = parts.next().unwrap_or_default().to_owned();
    let mut headers = Vec::new();
    loop {
        line.clear();
        if r.read_line(&mut line)? == 0 || line.trim_end().is_empty() {
            break;
        }
        if let Some((k, v)) = line.trim_end().split_once(':') {
            headers.push((k.to_owned(), v.trim().to_owned()));
        }
    }
    let get = |name: &str| headers.iter().find(|h: &&(String, String)| h.0.eq_ignore_ascii_case(name)).map(|h| h.1.clone());
    let mut body = Vec::new();
    if get("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        loop {
            line.clear();
            r.read_line(&mut line)?;
            let n = usize::from_str_radix(line.trim(), 16).map_err(|_| bad("bad chunk"))?;
            read_part(&mut r, n as u64, &mut body, room)?;
            line.clear();
            r.read_line(&mut line)?;
            if n == 0 {
                break;
            }
        }
    } else if let Some(n) = get("content-length").and_then(|v| v.parse().ok()) {
        read_part(&mut r, n, &mut body, room)?;
    } else if method != "HEAD" {
        read_part(&mut r, u64::MAX, &mut body, room)?;
    }
    Ok((code, reason, headers, body))
}

fn read_part(r: &mut impl Read, n: u64, body: &mut Vec<u8>, room: &mut dyn FnMut(usize) -> bool) -> std::io::Result<()> {
    let mut left = n;
    // Untouched pages cost nothing, while a growing buffer is copied again and again.
    body.reserve_exact(usize::try_from(n).unwrap_or(0).min(50 << 20));
    let mut buf = vec![0; 64 << 10];
    while left > 0 {
        let max = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        let got = r.read(&mut buf[..max])?;
        if got == 0 {
            return Ok(());
        }
        if !room(got) {
            return Err(std::io::Error::other("response is too large for a script"));
        }
        body.extend_from_slice(&buf[..got]);
        left -= got as u64;
    }
    Ok(())
}
