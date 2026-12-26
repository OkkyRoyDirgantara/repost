//! Proxies: configuration, bypass list, PAC answers, and the handshakes of HTTP CONNECT,
//! SOCKS4, SOCKS4a, SOCKS5 and SOCKS5h.

use std::net::{IpAddr, Ipv4Addr};

use bytes::BytesMut;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::http::error::{EngineError, ErrorKind, Result, Stage};
use crate::http::h1;
use crate::http::header::HeaderList;
use crate::http::io::BoxedIo;
use crate::http::request::basic;
use crate::http::url::Target;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProxyKind {
    Http,
    /// The connection to the proxy itself uses TLS.
    Https,
    /// The name is resolved here.
    Socks4,
    /// The proxy resolves the name.
    Socks4a,
    Socks5,
    Socks5h,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Proxy {
    pub kind: ProxyKind,
    /// Without brackets for IPv6.
    pub host: String,
    pub port: u16,
    pub login: Option<(String, String)>,
    /// Use CONNECT for `http` targets too.
    pub tunnel: bool,
}

impl std::fmt::Debug for Proxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?} {}:{}", self.kind, self.host, self.port)
    }
}

/// How the proxy of a request is found. Every redirect asks again, because it can lead to a host
/// that has another proxy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProxyChoice {
    /// The same way for every address.
    Route(ProxyRoute),
    /// One proxy, apart from the hosts in `bypass`. An error stands for a proxy that can't be
    /// used: a request that needs it is not sent.
    Manual {
        proxy: Result<Proxy>,
        bypass: Bypass,
    },
    /// What the operating system says, and then the environment variables if they are wanted.
    System { use_environment: bool },
}

impl From<ProxyRoute> for ProxyChoice {
    fn from(route: ProxyRoute) -> Self {
        Self::Route(route)
    }
}

/// Where a request goes. A PAC answer can name several steps; the next one is only tried when
/// the proxy of the current one cannot be reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProxyRoute {
    Direct,
    Steps(Vec<ProxyStep>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ProxyStep {
    Direct,
    Via(Proxy),
}

impl ProxyRoute {
    pub fn via(proxy: Proxy) -> Self {
        Self::Steps(vec![ProxyStep::Via(proxy)])
    }

    pub fn steps(&self) -> Vec<ProxyStep> {
        match self {
            Self::Direct => vec![ProxyStep::Direct],
            Self::Steps(steps) => steps.clone(),
        }
    }
}

impl Proxy {
    /// Reads `scheme://user:password@host:port`. No scheme means HTTP.
    pub fn parse(text: &str) -> Result<Self> {
        let bad = || unresolved(format!("\"{}\" is not a proxy address", mask(text)));
        let (scheme, rest) = text.split_once("://").unwrap_or(("http", text));
        let (kind, default_port) = match scheme.to_ascii_lowercase().as_str() {
            "http" => (ProxyKind::Http, 80),
            "https" => (ProxyKind::Https, 443),
            "socks4" => (ProxyKind::Socks4, 1080),
            "socks4a" => (ProxyKind::Socks4a, 1080),
            "socks5" => (ProxyKind::Socks5, 1080),
            "socks" | "socks5h" => (ProxyKind::Socks5h, 1080),
            _ => return Err(bad()),
        };
        let rest = rest.trim_end_matches('/');
        let (login, address) = match rest.rsplit_once('@') {
            Some((login, address)) => {
                let (user, password) = login.split_once(':').unwrap_or((login, ""));
                let decode = |t: &str| {
                    String::from_utf8_lossy(&crate::http::url::percent_decode(t)).into_owned()
                };
                (Some((decode(user), decode(password))), address)
            }
            None => (None, rest),
        };
        let (host, port) = split_host_port(address, default_port).ok_or_else(bad)?;
        Ok(Self {
            kind,
            host,
            port,
            login,
            tunnel: false,
        })
    }

    /// Plain HTTP proxies get the whole URL for `http` targets, without a tunnel.
    pub fn forwards(&self, target: &Target) -> bool {
        matches!(self.kind, ProxyKind::Http | ProxyKind::Https)
            && !self.tunnel
            && target.scheme == crate::http::url::Scheme::Http
    }

    pub fn authorization(&self) -> Option<String> {
        let (user, password) = self.login.as_ref()?;
        Some(basic(user.as_bytes(), password.as_bytes()))
    }
}

fn mask(text: &str) -> String {
    match text.rsplit_once('@') {
        Some((_, address)) => format!("***@{address}"),
        None => text.to_string(),
    }
}

fn split_host_port(text: &str, default_port: u16) -> Option<(String, u16)> {
    let (host, port) = if let Some(rest) = text.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        (host, after.strip_prefix(':'))
    } else {
        match text.rsplit_once(':') {
            Some((host, port)) if !host.contains(':') => (host, Some(port)),
            _ => (text, None),
        }
    };
    let port = match port {
        Some(port) => port.parse().ok().filter(|p| *p != 0)?,
        None => default_port,
    };
    let ok = !host.is_empty() && !host.contains(|c: char| c.is_whitespace() || c.is_control());
    ok.then(|| (host.to_string(), port))
}

pub(crate) fn unresolved(message: impl Into<String>) -> EngineError {
    EngineError::new(Stage::ProxyLookup, ErrorKind::ProxyUnresolved, message)
}

/// Reads the answer of `FindProxyForURL`. An entry that is not understood is an error and is
/// never skipped: skipping it could send the request without the proxy.
pub fn parse_pac_answer(answer: &str) -> Result<ProxyRoute> {
    let mut steps = Vec::new();
    for entry in answer.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let (word, address) = entry
            .split_once(|c: char| c.is_whitespace())
            .map_or((entry, ""), |(w, a)| (w, a.trim()));
        let (kind, default_port) = match word.to_ascii_uppercase().as_str() {
            "DIRECT" if address.is_empty() => {
                steps.push(ProxyStep::Direct);
                continue;
            }
            "PROXY" | "HTTP" => (ProxyKind::Http, 80),
            "HTTPS" => (ProxyKind::Https, 443),
            "SOCKS" | "SOCKS4" => (ProxyKind::Socks4, 1080),
            "SOCKS5" => (ProxyKind::Socks5h, 1080),
            _ => {
                return Err(unresolved(format!(
                    "The PAC file returned \"{entry}\", which is not supported"
                )));
            }
        };
        let (host, port) = split_host_port(address, default_port).ok_or_else(|| {
            unresolved(format!(
                "The PAC file returned an invalid proxy \"{entry}\""
            ))
        })?;
        steps.push(ProxyStep::Via(Proxy {
            kind,
            host,
            port,
            login: None,
            tunnel: false,
        }));
    }
    if steps.is_empty() {
        return Err(unresolved("The PAC file returned no proxy"));
    }
    Ok(ProxyRoute::Steps(steps))
}

/// Hosts that are reached without a proxy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bypass(Vec<Rule>);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Rule {
    /// Names without a dot.
    Local,
    Network(IpAddr, u8),
    /// `*` matches any text.
    Name(String, Option<u16>),
}

impl Bypass {
    /// Entries as macOS and `NO_PROXY` write them: `*.corp`, `.corp`, `10.0.0.0/8`, `169.254/16`,
    /// `host:8080`, `<local>`.
    pub fn parse<'a>(entries: impl IntoIterator<Item = &'a str>) -> Self {
        let mut rules = Vec::new();
        for entry in entries {
            let entry = entry.trim().to_ascii_lowercase();
            if entry.is_empty() {
                continue;
            }
            if entry == "<local>" {
                rules.push(Rule::Local);
            } else if let Some((network, bits)) = parse_network(&entry) {
                rules.push(Rule::Network(network, bits));
            } else {
                let (name, port) = match entry.rsplit_once(':') {
                    Some((name, port)) if !name.contains(':') => match port.parse() {
                        Ok(port) => (name.to_string(), Some(port)),
                        Err(_) => (entry.clone(), None),
                    },
                    _ => (entry.trim_matches(['[', ']']).to_string(), None),
                };
                rules.push(Rule::Name(name, port));
            }
        }
        Self(rules)
    }

    pub fn matches(&self, host: &str, port: u16) -> bool {
        let host = host.to_ascii_lowercase();
        let ip = host.parse::<IpAddr>().ok();
        self.0.iter().any(|rule| match rule {
            Rule::Local => ip.is_none() && !host.contains('.'),
            Rule::Network(network, bits) => ip.is_some_and(|ip| in_network(ip, *network, *bits)),
            Rule::Name(name, rule_port) => {
                rule_port.is_none_or(|p| p == port)
                    && match name.strip_prefix('.') {
                        Some(parent) => host == parent || host.ends_with(name.as_str()),
                        None => wildcard(name, &host),
                    }
            }
        })
    }
}

fn parse_network(entry: &str) -> Option<(IpAddr, u8)> {
    let (address, bits) = entry.split_once('/')?;
    let bits: u8 = bits.parse().ok()?;
    if let Ok(IpAddr::V6(v6)) = address.trim_matches(['[', ']']).parse() {
        return (bits <= 128).then_some((IpAddr::V6(v6), bits));
    }
    // macOS writes short forms such as 169.254/16.
    let mut octets = [0u8; 4];
    let parts: Vec<&str> = address.split('.').collect();
    if parts.len() > 4 || bits > 32 {
        return None;
    }
    for (slot, part) in octets.iter_mut().zip(parts) {
        *slot = part.parse().ok()?;
    }
    Some((IpAddr::V4(Ipv4Addr::from(octets)), bits))
}

fn in_network(ip: IpAddr, network: IpAddr, bits: u8) -> bool {
    let bits = u32::from(bits);
    match (ip, network) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            let shift = 32 - bits;
            shift == 32 || (u32::from(a) >> shift) == (u32::from(b) >> shift)
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            let shift = 128 - bits;
            shift == 128 || (u128::from(a) >> shift) == (u128::from(b) >> shift)
        }
        _ => false,
    }
}

/// `*` stands for any text.
pub(crate) fn wildcard(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(i) => rest = &rest[i + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

fn proxy_error(kind: ErrorKind, message: impl Into<String>) -> EngineError {
    EngineError::new(Stage::ProxyHandshake, kind, message)
}

fn proxy_io(err: std::io::Error) -> EngineError {
    let mut out = crate::http::tls::stream_error(Stage::ProxyHandshake, &err);
    if out.kind == ErrorKind::Closed {
        out.message = "The proxy closed the connection".into();
    }
    out
}

/// `CONNECT host:port`. Only the headers that the proxy needs are sent to it.
pub async fn http_connect(
    io: &mut BoxedIo,
    proxy: &Proxy,
    target: &str,
    user_agent: Option<&str>,
) -> Result<()> {
    let mut head = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some(agent) = user_agent.filter(|a| !a.contains(['\r', '\n', '\0'])) {
        head.push_str(&format!("User-Agent: {agent}\r\n"));
    }
    if let Some(login) = proxy.authorization() {
        head.push_str(&format!("Proxy-Authorization: {login}\r\n"));
    }
    head.push_str("Proxy-Connection: Keep-Alive\r\n\r\n");
    io.write_all(head.as_bytes()).await.map_err(proxy_io)?;
    io.flush().await.map_err(proxy_io)?;

    // Byte by byte near the end is not needed: a proxy sends nothing after its head until the
    // client speaks, for TLS as well as for HTTP.
    let mut buf = BytesMut::new();
    let mut parser = h1::HeadParser::default();
    let head = loop {
        if let Some(head) = parser.take(&mut buf).map_err(|e| {
            proxy_error(ErrorKind::ProxyBadReply, "The proxy sent an invalid reply")
                .detail(e.message)
        })? {
            if (100..200).contains(&head.status) {
                continue;
            }
            break head;
        }
        if io.read_buf(&mut buf).await.map_err(proxy_io)? == 0 {
            return Err(proxy_io(std::io::ErrorKind::UnexpectedEof.into()));
        }
    };
    match head.status {
        200..=299 if buf.is_empty() => Ok(()),
        200..=299 => Err(proxy_error(
            ErrorKind::ProxyBadReply,
            "The proxy sent data before the tunnel was used",
        )),
        407 => Err(proxy_error(
            ErrorKind::ProxyLogin,
            "The proxy needs a login, or refused it",
        )
        .detail(challenges(&head.headers))),
        status => Err(proxy_error(
            ErrorKind::ProxyRefused,
            format!(
                "The proxy refused the connection with status {status} {}",
                head.reason
            ),
        )),
    }
}

/// Names of the login methods that the proxy offers, for example `NTLM, Basic`.
fn challenges(headers: &HeaderList) -> String {
    let names: Vec<String> = headers
        .iter()
        .filter(|f| f.is("proxy-authenticate"))
        .filter_map(|f| f.text().split_whitespace().next().map(str::to_string))
        .collect();
    format!("offered: {}", names.join(", "))
}

/// The address that a SOCKS proxy gets: a name, or an IP that was resolved here.
pub enum SocksAddress<'a> {
    Name(&'a str),
    Ip(IpAddr),
}

pub async fn socks4(
    io: &mut BoxedIo,
    proxy: &Proxy,
    address: SocksAddress<'_>,
    port: u16,
) -> Result<()> {
    let mut out = vec![4, 1];
    out.extend_from_slice(&port.to_be_bytes());
    let name = match address {
        SocksAddress::Ip(IpAddr::V4(ip)) => {
            out.extend_from_slice(&ip.octets());
            None
        }
        SocksAddress::Ip(IpAddr::V6(_)) => {
            return Err(proxy_error(
                ErrorKind::ProxyRefused,
                "SOCKS4 can't reach IPv6 addresses. Use SOCKS5",
            ));
        }
        SocksAddress::Name(name) => {
            // 0.0.0.x asks the proxy to resolve the name (SOCKS4a).
            out.extend_from_slice(&[0, 0, 0, 1]);
            Some(name)
        }
    };
    if let Some((user, _)) = &proxy.login {
        if user.contains('\0') {
            return Err(proxy_error(
                ErrorKind::ProxyLogin,
                "Invalid proxy user name",
            ));
        }
        out.extend_from_slice(user.as_bytes());
    }
    out.push(0);
    if let Some(name) = name {
        out.extend_from_slice(name.as_bytes());
        out.push(0);
    }
    io.write_all(&out).await.map_err(proxy_io)?;
    let mut reply = [0u8; 8];
    io.read_exact(&mut reply).await.map_err(proxy_io)?;
    match (reply[0], reply[1]) {
        (0, 90) => Ok(()),
        (0, 92 | 93) => Err(proxy_error(
            ErrorKind::ProxyLogin,
            "The SOCKS4 proxy refused the user",
        )),
        (0, 91) => Err(proxy_error(
            ErrorKind::ProxyRefused,
            "The SOCKS4 proxy could not connect",
        )),
        _ => Err(proxy_error(
            ErrorKind::ProxyBadReply,
            "The proxy does not speak SOCKS4",
        )),
    }
}

pub async fn socks5(
    io: &mut BoxedIo,
    proxy: &Proxy,
    address: SocksAddress<'_>,
    port: u16,
) -> Result<()> {
    let hello: &[u8] = if proxy.login.is_some() {
        &[5, 2, 0, 2]
    } else {
        &[5, 1, 0]
    };
    io.write_all(hello).await.map_err(proxy_io)?;
    let mut choice = [0u8; 2];
    io.read_exact(&mut choice).await.map_err(proxy_io)?;
    match (choice, &proxy.login) {
        ([5, 0], _) => {}
        ([5, 2], Some((user, password))) => {
            let (Ok(user_len), Ok(password_len)) =
                (u8::try_from(user.len()), u8::try_from(password.len()))
            else {
                return Err(proxy_error(
                    ErrorKind::ProxyLogin,
                    "The proxy login is longer than 255 bytes",
                ));
            };
            let mut out = vec![1, user_len];
            out.extend_from_slice(user.as_bytes());
            out.push(password_len);
            out.extend_from_slice(password.as_bytes());
            io.write_all(&out).await.map_err(proxy_io)?;
            let mut reply = [0u8; 2];
            io.read_exact(&mut reply).await.map_err(proxy_io)?;
            if reply[1] != 0 {
                return Err(proxy_error(
                    ErrorKind::ProxyLogin,
                    "The SOCKS5 proxy refused the login",
                ));
            }
        }
        ([5, _], _) => {
            return Err(proxy_error(
                ErrorKind::ProxyLogin,
                "The SOCKS5 proxy needs a login",
            ));
        }
        _ => {
            return Err(proxy_error(
                ErrorKind::ProxyBadReply,
                "The proxy does not speak SOCKS5",
            ));
        }
    }

    let mut out = vec![5, 1, 0];
    match address {
        SocksAddress::Ip(IpAddr::V4(ip)) => {
            out.push(1);
            out.extend_from_slice(&ip.octets());
        }
        SocksAddress::Ip(IpAddr::V6(ip)) => {
            out.push(4);
            out.extend_from_slice(&ip.octets());
        }
        SocksAddress::Name(name) => {
            let len = u8::try_from(name.len()).map_err(|_| {
                proxy_error(
                    ErrorKind::ProxyRefused,
                    "The host name is longer than 255 bytes",
                )
            })?;
            out.extend_from_slice(&[3, len]);
            out.extend_from_slice(name.as_bytes());
        }
    }
    out.extend_from_slice(&port.to_be_bytes());
    io.write_all(&out).await.map_err(proxy_io)?;

    let mut head = [0u8; 4];
    io.read_exact(&mut head).await.map_err(proxy_io)?;
    let skip = match head[3] {
        1 => 4,
        4 => 16,
        3 => usize::from(io.read_u8().await.map_err(proxy_io)?),
        _ => {
            return Err(proxy_error(
                ErrorKind::ProxyBadReply,
                "The proxy sent an invalid SOCKS5 reply",
            ));
        }
    };
    let mut rest = vec![0u8; skip + 2];
    io.read_exact(&mut rest).await.map_err(proxy_io)?;
    let reason = match head[1] {
        0 => return Ok(()),
        1 => "general failure",
        2 => "not allowed by its rules",
        3 => "network unreachable",
        4 => "host unreachable",
        5 => "connection refused",
        6 => "time to live expired",
        7 => "command not supported",
        8 => "address type not supported",
        _ => "unknown reason",
    };
    Err(proxy_error(
        ErrorKind::ProxyRefused,
        format!("The SOCKS5 proxy could not connect: {reason}"),
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn pac_answers() {
        let steps = |a: &str| parse_pac_answer(a).unwrap().steps();
        let kinds: Vec<_> = steps("HTTPS p:8443; SOCKS5 [::1]:9; SOCKS s ; PROXY q; DIRECT;")
            .into_iter()
            .map(|s| match s {
                ProxyStep::Via(p) => (Some(p.kind), p.host, p.port),
                ProxyStep::Direct => (None, String::new(), 0),
            })
            .collect();
        assert_eq!(
            kinds,
            [
                (Some(ProxyKind::Https), "p".into(), 8443),
                (Some(ProxyKind::Socks5h), "::1".into(), 9),
                (Some(ProxyKind::Socks4), "s".into(), 1080),
                (Some(ProxyKind::Http), "q".into(), 80),
                (None, String::new(), 0),
            ]
        );
        for bad in ["", ";", "QUIC p:1; DIRECT", "PROXY ; DIRECT", "PROXY p:x"] {
            assert_eq!(
                parse_pac_answer(bad).unwrap_err().kind,
                ErrorKind::ProxyUnresolved
            );
        }
    }

    #[test]
    fn bypass_rules() {
        let b = Bypass::parse([
            "*.corp",
            ".dev",
            "169.254/16",
            "10.0.0.0/8",
            "h:81",
            "<local>",
            "fe80::/10",
            "a*c",
        ]);
        for (host, port, yes) in [
            ("x.corp", 80, true),
            ("corp", 80, true), // <local>
            ("y.dev", 80, true),
            ("169.254.3.4", 80, true),
            ("11.0.0.1", 80, false),
            ("h.x", 81, false),
            ("fe80::1", 80, true),
            ("abc.c", 80, true),
            ("x.org", 80, false),
        ] {
            assert_eq!(b.matches(host, port), yes, "{host}");
        }
    }

    #[test]
    fn parses_proxy_urls() {
        let p = Proxy::parse("socks5h://us%40r:p:w@[::1]:1081").unwrap();
        assert_eq!(p.login, Some(("us@r".into(), "p:w".into())));
        assert_eq!((p.host.as_str(), p.port), ("::1", 1081));
        assert!(Proxy::parse("ftp://x").is_err());
    }
}
