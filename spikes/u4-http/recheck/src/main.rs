//! Codec check with a bare std socket as recorder: what the server receives must be
//! the request line and the user's headers exactly as given, in the given order.
use engine_http::{Engine, Outcome, Request};
use std::io::{Read, Write};
use tokio_util::sync::CancellationToken;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Runtime::new()?;
    let paths = ["/a/../../b/./c/..", "/x%2Fy%2f%2E%2e/%25", "/a//b///?p=..%2F..&p=&p", "/..%2F..%2Fetc", "/%zz%/;v=1,2?a=b?c=d&%26", "/..", "/?%2F=%2f"];
    let headers = [("x-ABC", "1"), ("Content-Language", "ID"), ("X-abc", "2"), ("x-ABC", "3"), ("zZ", "a,b"), ("X-ABC", "4"), ("Cookie", "b=2; a=1"), ("hOST", "Example.TEST"), ("zz", "  inner  spaces "), ("CONNECTION", "close"), ("Accept", "a"), ("accept", "b"), ("Set-Cookie", "x"), ("TE", "trailers"), ("x-ABC", "1")];
    let mut bad = 0;
    for path in paths {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let server = std::thread::spawn(move || -> std::io::Result<Vec<u8>> {
            let (mut s, _) = listener.accept()?;
            let (mut all, mut buf) = (Vec::new(), [0u8; 4096]);
            while !all.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = s.read(&mut buf)?;
                if n == 0 { break; }
                all.extend_from_slice(&buf[..n]);
            }
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")?;
            Ok(all)
        });
        let mut request = Request::new("GET", &format!("http://{addr}{path}"));
        for (n, v) in headers { request = request.header(n, v); }
        let summary = runtime.block_on(async {
            let engine = Engine::new(std::env::temp_dir());
            let (out, mut events) = tokio::sync::mpsc::channel(100);
            let drain = tokio::spawn(async move { while events.recv().await.is_some() {} });
            let summary = engine.send(&request, &out, &CancellationToken::new()).await;
            drop(out);
            let _ = drain.await;
            summary
        });
        let seen = String::from_utf8_lossy(&server.join().map_err(|_| "server")??).into_owned();
        let mut lines = seen.split("\r\n");
        let first = lines.next() == Some(format!("GET {path} HTTP/1.1").as_str());
        let got: Vec<&str> = lines.take(headers.len()).collect();
        let want: Vec<String> = headers.iter().map(|(n, v)| format!("{n}: {v}")).collect();
        let same = got.iter().zip(&want).all(|(a, b)| a == b) && got.len() == want.len();
        let recorded = summary.exchanges[0].request_head == seen.as_bytes();
        let ok = first && same && recorded && matches!(summary.outcome, Outcome::Completed);
        bad += usize::from(!ok);
        println!("{} {path}: request line {first}, headers {same}, Console bytes {recorded}", if ok { "ok " } else { "BAD" });
        if !ok { println!("{seen}"); }
    }
    println!("{bad} bad");
    Ok(())
}
