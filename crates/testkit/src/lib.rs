//! Servers for tests. They only listen on 127.0.0.1, and they do not use the engine, so a
//! mistake in the engine cannot hide itself.
//!
//! - [`recorder`]: HTTP/1.1 server that keeps the exact bytes of every request and answers from
//!   a script. A scripted reply can be late, cut off, or not HTTP at all.
//! - [`certs`]: certificates made for each run, and TLS in front of any of the servers.
//! - [`oauth`]: an OAuth 2.0 server that checks what it gets, and a browser for its login.
//! - [`old_tls`]: a TLS 1.2 server without secure renegotiation.
//! - [`h2`]: HTTP/2 with resets, GOAWAY, trailers and large bodies.
//! - [`proxy`]: HTTP, HTTPS, SOCKS4 and SOCKS5 proxies that log what passes.
//! - [`slow`]: servers that send slowly, lose patience, or stop in the middle.
//! - [`files`]: the folder with sample attachments.

// This crate is only used by tests. A server that cannot start must stop the test.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod certs;
pub mod h2;
pub mod oauth;
pub mod old_tls;
pub mod proxy;
pub mod recorder;
pub mod slow;

use std::net::SocketAddr;

use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

/// Runs a function for every connection. Stops when it is dropped.
pub struct Server {
    pub addr: SocketAddr,
    task: JoinHandle<()>,
}

impl Server {
    pub async fn start<F, Fut>(handler: F) -> Self
    where
        F: Fn(TcpStream) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let _ = stream.set_nodelay(true);
                tokio::spawn(handler(stream));
            }
        });
        Self { addr, task }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    pub fn https(&self, path: &str) -> String {
        format!("https://{}{path}", self.addr)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The folder with sample attachments: `a.json`, `noext`, `empty.bin`, `sp ace.txt`,
/// a PNG with a name beyond ASCII and, except on Windows, `quote"d.txt`. Made by `build.rs`.
pub fn files() -> std::path::PathBuf {
    std::path::Path::new(env!("OUT_DIR")).join("files")
}
