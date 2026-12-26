//! The echo server of `tools/script-tests/server.mjs` in Rust, so that these tests need no Node.
//! It gives the same headers in the same order, because scripts can see them.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

pub struct EchoServer {
    pub address: SocketAddr,
    /// What arrived, in the form of `takeLog` of the Node server.
    log: Arc<Mutex<Vec<Value>>>,
}

impl EchoServer {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let log: Arc<Mutex<Vec<Value>>> = Arc::default();
        let seen = log.clone();
        // Ends with the test program.
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let seen = seen.clone();
                thread::spawn(move || serve(stream, &seen));
            }
        });
        Self { address, log }
    }

    pub fn port(&self) -> u16 {
        self.address.port()
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    pub fn take_log(&self) -> Vec<Value> {
        std::mem::take(&mut self.log.lock().unwrap())
    }
}

fn number_after(text: &str, name: &str) -> Option<usize> {
    let rest = text.split_once(name)?.1;
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// Answers until the client closes the connection.
fn serve(mut stream: TcpStream, log: &Mutex<Vec<Value>>) -> Option<()> {
    let mut input = BufReader::new(stream.try_clone().ok()?);
    loop {
        answer(&mut input, &mut stream, log)?;
    }
}

fn answer(
    input: &mut BufReader<TcpStream>,
    out: &mut TcpStream,
    log: &Mutex<Vec<Value>>,
) -> Option<()> {
    let mut line = String::new();
    input.read_line(&mut line).ok()?;
    let mut first = line.split(' ');
    let (method, url) = (first.next()?.to_owned(), first.next()?);
    // As a proxy it gets the whole address.
    let path = url
        .strip_prefix("http://")
        .and_then(|rest| rest.find('/').map(|at| &rest[at..]));
    let url = path.unwrap_or(url).to_owned();
    let mut headers = Vec::new();
    let mut length = 0;
    loop {
        line.clear();
        input.read_line(&mut line).ok()?;
        let Some((name, value)) = line.trim_end().split_once(':') else {
            break;
        };
        if name.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse().ok()?;
        }
        headers.push(json!([name, value.trim()]));
    }
    let mut body = vec![0; length];
    input.read_exact(&mut body).ok()?;
    let body = String::from_utf8_lossy(&body);
    log.lock()
        .unwrap()
        .push(json!({ "method": method, "url": url, "headers": headers, "body": body }));

    if let Some(ms) = number_after(&url, "delay=") {
        thread::sleep(std::time::Duration::from_millis(ms as u64));
    }
    let status = number_after(&url, "status=").unwrap_or(200);
    let reason = match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Unknown",
    };
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nDate: Thu, 24 Dec 2026 00:00:00 GMT\r\n"
    );
    if url.starts_with("/cookie") {
        head +=
            "Set-Cookie: session=abc123; Path=/\r\nSet-Cookie: theme=dark; Path=/; HttpOnly\r\n";
    }
    if let Some((_, to)) = url.split_once("to=") {
        head += &format!("Location: {to}\r\n");
    }
    // More than the server of the recordings has: a body of any size.
    if let Some(size) = number_after(&url, "size=") {
        head += &format!("Content-Length: {size}\r\n\r\n");
        out.write_all(head.as_bytes()).ok()?;
        let piece = vec![b'x'; 256 << 10];
        let mut left = size;
        while left > 0 {
            let part = &piece[..left.min(piece.len())];
            out.write_all(part).ok()?;
            left -= part.len();
        }
        return Some(());
    }
    head += "Connection: keep-alive\r\nKeep-Alive: timeout=5\r\n";
    if status == 204 || method == "HEAD" {
        out.write_all(format!("{head}\r\n").as_bytes()).ok()?;
        return Some(());
    }
    // In this order, which `serde_json` keeps.
    let echo =
        json!({ "method": method, "url": url, "body": body, "text": "héllo 日本 ✓", "n": 12.5 });
    let echo = echo.to_string();
    let size = echo.len();
    let answer = format!("{head}Transfer-Encoding: chunked\r\n\r\n{size:x}\r\n{echo}\r\n0\r\n\r\n");
    out.write_all(answer.as_bytes()).ok()
}
