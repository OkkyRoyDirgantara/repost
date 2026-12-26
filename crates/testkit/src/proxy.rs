//! A proxy for HTTP, HTTPS, SOCKS4(a) and SOCKS5, with an optional login.

use std::sync::{Arc, Mutex};

use openssl::ssl::SslContext;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, copy_bidirectional};
use tokio::net::TcpStream;

use crate::Server;
use crate::certs::accept;
use crate::recorder::find;

#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn add(&self, line: String) {
        self.0.lock().expect("lock").push(line);
    }

    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().expect("lock"))
    }
}

pub struct TestProxy {
    pub server: Server,
    pub log: Log,
}

impl TestProxy {
    /// Detects the protocol from the first byte. `login` is `user:password`.
    pub async fn start(login: Option<&str>, tls: Option<SslContext>) -> Self {
        let log = Log::default();
        let shared = (log.clone(), login.map(str::to_string), tls);
        let server = Server::start(move |stream| {
            let (log, login, tls) = shared.clone();
            async move {
                match tls {
                    None => serve(stream, &log, login).await,
                    Some(context) => match accept(&context, stream).await {
                        Ok(stream) => serve(stream, &log, login).await,
                        Err(e) => log.add(format!("tls failed: {e}")),
                    },
                }
            }
        })
        .await;
        Self { server, log }
    }
}

async fn serve(mut io: impl AsyncRead + AsyncWrite + Unpin, log: &Log, login: Option<String>) {
    let Ok(first) = io.read_u8().await else {
        return;
    };
    let _ = match first {
        4 => socks4(&mut io, log, login).await,
        5 => socks5(&mut io, log, login).await,
        other => http(&mut io, other, log, login).await,
    };
}

/// The network behind the proxy: every `*.test` is this computer, which only the proxy knows.
async fn connect(host: &str, port: u16) -> std::io::Result<TcpStream> {
    let host = host.trim_matches(['[', ']']);
    let host = if host.ends_with(".test") {
        "127.0.0.1"
    } else {
        host
    };
    TcpStream::connect((host, port)).await
}

async fn tunnel(io: &mut (impl AsyncRead + AsyncWrite + Unpin), target: TcpStream) {
    let mut target = target;
    let _ = copy_bidirectional(io, &mut target).await;
}

async fn http(
    io: &mut (impl AsyncRead + AsyncWrite + Unpin),
    first: u8,
    log: &Log,
    login: Option<String>,
) -> std::io::Result<()> {
    let mut buf = vec![first];
    let end = loop {
        if let Some(i) = find(&buf, b"\r\n\r\n") {
            break i + 4;
        }
        if io.read_buf(&mut buf).await? == 0 {
            return Ok(());
        }
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    log.add(head.clone());
    if let Some(login) = login {
        use openssl::base64::encode_block;
        let wanted = format!(
            "proxy-authorization: basic {}",
            encode_block(login.as_bytes())
        );
        if !head.to_lowercase().contains(&wanted.to_lowercase()) {
            let reply = "HTTP/1.1 407 Proxy Authentication Required\r\n\
                         Proxy-Authenticate: Basic realm=\"u4\"\r\nContent-Length: 0\r\n\r\n";
            return io.write_all(reply.as_bytes()).await;
        }
    }
    let mut words = head.split(' ');
    let method = words.next().unwrap_or_default().to_string();
    let target = words.next().unwrap_or_default().to_string();
    let host = target
        .strip_prefix("http://")
        .map_or(target.as_str(), |t| t.split('/').next().unwrap_or_default());
    let (name, port) = host.rsplit_once(':').unwrap_or((host, "80"));
    let Ok(mut upstream) = connect(name, port.parse().unwrap_or(0)).await else {
        return io
            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
            .await;
    };
    if method == "CONNECT" {
        io.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
            .await?;
    } else {
        // Good enough for one request with one connection.
        let path = target.split_once(host).map_or("/", |(_, p)| p);
        let changed = head.replacen(&target, path, 1);
        upstream.write_all(changed.as_bytes()).await?;
        upstream.write_all(&buf[end..]).await?;
    }
    tunnel(io, upstream).await;
    Ok(())
}

async fn socks4(
    io: &mut (impl AsyncRead + AsyncWrite + Unpin),
    log: &Log,
    login: Option<String>,
) -> std::io::Result<()> {
    let mut head = [0u8; 7];
    io.read_exact(&mut head).await?;
    let port = u16::from_be_bytes([head[1], head[2]]);
    let user = zero_ended(io).await?;
    let ip = [head[3], head[4], head[5], head[6]];
    let host = if ip[..3] == [0, 0, 0] && ip[3] != 0 {
        zero_ended(io).await?
    } else {
        std::net::Ipv4Addr::from(ip).to_string()
    };
    log.add(format!("socks4 {host}:{port} user={user}"));
    let wanted = login.map(|l| l.split(':').next().unwrap_or_default().to_string());
    if wanted.is_some_and(|w| w != user) {
        return io.write_all(&[0, 93, 0, 0, 0, 0, 0, 0]).await;
    }
    match connect(&host, port).await {
        Ok(upstream) => {
            io.write_all(&[0, 90, 0, 0, 0, 0, 0, 0]).await?;
            tunnel(io, upstream).await;
            Ok(())
        }
        Err(_) => io.write_all(&[0, 91, 0, 0, 0, 0, 0, 0]).await,
    }
}

async fn zero_ended(io: &mut (impl AsyncRead + Unpin)) -> std::io::Result<String> {
    let mut out = Vec::new();
    loop {
        match io.read_u8().await? {
            0 => return Ok(String::from_utf8_lossy(&out).into_owned()),
            b => out.push(b),
        }
    }
}

async fn socks5(
    io: &mut (impl AsyncRead + AsyncWrite + Unpin),
    log: &Log,
    login: Option<String>,
) -> std::io::Result<()> {
    let count = io.read_u8().await?;
    let mut methods = vec![0u8; usize::from(count)];
    io.read_exact(&mut methods).await?;
    if let Some(login) = login {
        if !methods.contains(&2) {
            return io.write_all(&[5, 0xff]).await;
        }
        io.write_all(&[5, 2]).await?;
        let _version = io.read_u8().await?;
        let mut parts = Vec::new();
        for _ in 0..2 {
            let len = io.read_u8().await?;
            let mut text = vec![0u8; usize::from(len)];
            io.read_exact(&mut text).await?;
            parts.push(String::from_utf8_lossy(&text).into_owned());
        }
        let ok = parts.join(":") == login;
        io.write_all(&[1, u8::from(!ok)]).await?;
        if !ok {
            log.add("socks5 wrong login".into());
            return Ok(());
        }
    } else {
        io.write_all(&[5, 0]).await?;
    }
    let mut head = [0u8; 4];
    io.read_exact(&mut head).await?;
    let host = match head[3] {
        1 => {
            let mut ip = [0u8; 4];
            io.read_exact(&mut ip).await?;
            std::net::Ipv4Addr::from(ip).to_string()
        }
        4 => {
            let mut ip = [0u8; 16];
            io.read_exact(&mut ip).await?;
            std::net::Ipv6Addr::from(ip).to_string()
        }
        _ => {
            let len = io.read_u8().await?;
            let mut name = vec![0u8; usize::from(len)];
            io.read_exact(&mut name).await?;
            String::from_utf8_lossy(&name).into_owned()
        }
    };
    let port = io.read_u16().await?;
    log.add(format!("socks5 {host}:{port} type={}", head[3]));
    match connect(&host, port).await {
        Ok(upstream) => {
            io.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
            tunnel(io, upstream).await;
            Ok(())
        }
        Err(_) => io.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await,
    }
}
