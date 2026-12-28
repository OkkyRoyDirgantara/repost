//! Opens a connection in separate steps: DNS, TCP, proxy, TLS. Each step has its own time and
//! its own errors.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tokio::net::TcpStream;
use tokio::task::JoinSet;

use crate::http::error::{EngineError, ErrorKind, Hint, Result, Stage, is_local_network};
use crate::http::io::{BoxedIo, Tcp};
use crate::http::progress::{Progress, Timings};
use crate::http::proxy::{self, Proxy, ProxyKind, ProxyStep, SocksAddress};
use crate::http::tls::{self, HANDSHAKE_LIMIT, Offer, TlsInfo, TlsProfile};
use crate::http::url::Target;

/// RFC 8305 recommends 250 ms before the next address is tried in parallel.
const NEXT_ADDRESS_DELAY: Duration = Duration::from_millis(250);

#[derive(Debug, Clone)]
pub struct ConnectionInfo {
    pub id: u64,
    pub local: Option<SocketAddr>,
    /// The proxy, when there is one.
    pub remote: SocketAddr,
    pub proxy: Option<String>,
    pub tls: Option<TlsInfo>,
    pub proxy_tls: Option<TlsInfo>,
}

pub struct Connected {
    pub io: BoxedIo,
    pub tcp: Tcp,
    pub info: Arc<ConnectionInfo>,
}

impl Connected {
    pub fn is_http2(&self) -> bool {
        self.info
            .tls
            .as_ref()
            .is_some_and(|t| t.alpn.as_deref() == Some("h2"))
    }
}

pub struct Plan<'a> {
    pub target: &'a Target,
    /// For SNI and for the certificate check. Follows a typed `Host` header, as in Postman.
    pub server_name: &'a str,
    pub step: &'a ProxyStep,
    pub tls: Option<&'a TlsProfile>,
    /// For the connection to an HTTPS proxy. Never has a client certificate.
    pub proxy_tls: Option<&'a TlsProfile>,
    pub offer: Offer,
    pub user_agent: Option<&'a str>,
}

pub async fn connect(
    plan: &Plan<'_>,
    progress: &Progress,
    times: &mut Timings,
) -> Result<Connected> {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let port = plan.target.port()?;
    let host = plan.target.host_name();

    let (stream, proxy_tls) = match plan.step {
        ProxyStep::Direct => {
            let addresses = resolve(host, port, progress, times).await?;
            let addresses = without_strangers(host, addresses)?;
            (dial(addresses, progress, times).await?, None)
        }
        ProxyStep::Via(proxy) => {
            let stream = open(&proxy.host, proxy.port, progress, times)
                .await
                .map_err(|e| blame_proxy(e, proxy))?;
            (stream, plan.proxy_tls)
        }
    };
    let _ = stream.set_nodelay(true);
    let keep_alive = socket2::TcpKeepalive::new().with_time(Duration::from_secs(60));
    let _ = socket2::SockRef::from(&stream).set_tcp_keepalive(&keep_alive);
    let local = stream.local_addr().ok();
    let remote = stream
        .peer_addr()
        .map_err(|e| EngineError::io(Stage::Connect, &e))?;
    let tcp = Tcp::new(stream);
    let mut io: BoxedIo = Box::new(tcp.clone());

    let mut proxy_tls_info = None;
    if let ProxyStep::Via(proxy) = plan.step {
        progress.enter(Stage::ProxyHandshake);
        let start = Instant::now();
        let work = through_proxy(io, proxy, plan, proxy_tls, port, progress, times);
        let result = tokio::time::timeout(HANDSHAKE_LIMIT, work).await;
        (io, proxy_tls_info) = result.unwrap_or_else(|_| {
            Err(EngineError::new(
                Stage::ProxyHandshake,
                ErrorKind::Timeout,
                "The proxy did not answer in time",
            ))
        })?;
        times.proxy += start.elapsed();
    }

    let mut tls_info = None;
    if let Some(profile) = plan.tls {
        progress.enter(Stage::Tls);
        let start = Instant::now();
        let work = tls::handshake(io, profile, plan.server_name, plan.offer);
        let (stream, info) = tokio::time::timeout(HANDSHAKE_LIMIT, work)
            .await
            .unwrap_or_else(|_| {
                Err(EngineError::new(
                    Stage::Tls,
                    ErrorKind::Timeout,
                    "The server did not finish the TLS handshake in time",
                ))
            })?;
        times.tls += start.elapsed();
        if plan.offer == Offer::Http2 && info.alpn.as_deref() != Some("h2") {
            return Err(EngineError::new(
                Stage::Tls,
                ErrorKind::VersionUnavailable,
                "The server does not offer HTTP/2. Choose Auto or HTTP/1.1",
            ));
        }
        io = Box::new(stream);
        tls_info = Some(info);
    }

    Ok(Connected {
        io,
        tcp,
        info: Arc::new(ConnectionInfo {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            local,
            remote,
            proxy: match plan.step {
                ProxyStep::Direct => None,
                ProxyStep::Via(proxy) => Some(format!("{proxy:?}")),
            },
            tls: tls_info,
            proxy_tls: proxy_tls_info,
        }),
    })
}

fn blame_proxy(mut err: EngineError, proxy: &Proxy) -> EngineError {
    err.message = format!(
        "Can't reach the proxy {}:{}. {}",
        proxy.host, proxy.port, err.message
    );
    // The advice must not be about the server, which nobody has asked yet.
    if err.kind != ErrorKind::Cancelled {
        err.kind = ErrorKind::ProxyUnreachable;
    }
    err
}

async fn through_proxy(
    mut io: BoxedIo,
    proxy: &Proxy,
    plan: &Plan<'_>,
    proxy_tls: Option<&TlsProfile>,
    port: u16,
    progress: &Progress,
    times: &mut Timings,
) -> Result<(BoxedIo, Option<TlsInfo>)> {
    let mut info = None;
    if proxy.kind == ProxyKind::Https {
        let profile = proxy_tls.ok_or_else(|| {
            EngineError::new(
                Stage::ProxyHandshake,
                ErrorKind::ProxyUnresolved,
                "An HTTPS proxy needs TLS settings",
            )
        })?;
        let (stream, tls) = tls::handshake(io, profile, &proxy.host, Offer::Nothing)
            .await
            .map_err(|mut e| {
                e.stage = Stage::ProxyHandshake;
                e.message = format!("TLS to the proxy failed. {}", e.message);
                e
            })?;
        io = Box::new(stream);
        info = Some(tls);
    }
    let host = plan.target.host_name();
    match proxy.kind {
        ProxyKind::Http | ProxyKind::Https => {
            if !proxy.forwards(plan.target) {
                let target = format!("{}:{port}", plan.target.host);
                proxy::http_connect(&mut io, proxy, &target, plan.user_agent).await?;
            }
        }
        ProxyKind::Socks4a => {
            proxy::socks4(&mut io, proxy, address(host), port).await?;
        }
        ProxyKind::Socks5h => {
            proxy::socks5(&mut io, proxy, address(host), port).await?;
        }
        ProxyKind::Socks4 | ProxyKind::Socks5 => {
            let addresses = resolve(host, port, progress, times).await?;
            let addresses = without_strangers(host, addresses)?;
            progress.enter(Stage::ProxyHandshake);
            let v4 = addresses.iter().find(|a| a.is_ipv4());
            let chosen = v4.or(addresses.first()).map(SocketAddr::ip);
            let ip = SocksAddress::Ip(chosen.ok_or_else(|| no_address(host))?);
            if proxy.kind == ProxyKind::Socks4 {
                proxy::socks4(&mut io, proxy, ip, port).await?;
            } else {
                proxy::socks5(&mut io, proxy, ip, port).await?;
            }
        }
    }
    Ok((io, info))
}

fn address(host: &str) -> SocksAddress<'_> {
    match host.parse() {
        Ok(ip) => SocksAddress::Ip(ip),
        Err(_) => SocksAddress::Name(host),
    }
}

pub(crate) fn no_address(host: &str) -> EngineError {
    let mut err = EngineError::new(
        Stage::Dns,
        ErrorKind::DnsFailed,
        format!("Could not find the host {host}"),
    );
    // The system asks the local network for these names, which also needs the permission.
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    if cfg!(target_os = "macos") && name.ends_with(".local") {
        err.hint = Some(Hint::LocalNetworkPermission);
    }
    err
}

/// The addresses of a name for a PAC file. None when it is unknown.
pub(crate) async fn addresses_of(name: &str) -> Vec<IpAddr> {
    let (progress, mut times) = (Progress::default(), Timings::default());
    let found = resolve(name, 80, &progress, &mut times).await;
    let addresses = found.unwrap_or_default().into_iter();
    addresses.map(|address| address.ip()).collect()
}

async fn resolve(
    host: &str,
    port: u16,
    progress: &Progress,
    times: &mut Timings,
) -> Result<Vec<SocketAddr>> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    // RFC 6761: every *.localhost is this computer. IPv6 first, as in Postman and Chrome.
    if host == "localhost" || host.ends_with(".localhost") {
        return Ok(vec![
            SocketAddr::new(Ipv6Addr::LOCALHOST.into(), port),
            SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port),
        ]);
    }
    progress.enter(Stage::Dns);
    let start = Instant::now();
    // The system resolver runs on its own thread and cannot be stopped. When the request is
    // cancelled, nobody waits for it any more.
    let found = tokio::net::lookup_host((host, port)).await;
    times.dns += start.elapsed();
    let addresses: Vec<SocketAddr> = found.map_err(|e| no_address(host).detail(e))?.collect();
    if addresses.is_empty() {
        return Err(no_address(host));
    }
    Ok(addresses)
}

/// In `http://api/login` the domain is missing, and `api` is taken for the host. The system
/// completes such a name with the domain of the network, for example that of a company, and may
/// find a server on the internet that nobody meant. It must not get the request, which can hold
/// a password. Names of the own network, such as `http://nas/`, work as before.
fn without_strangers(host: &str, mut addresses: Vec<SocketAddr>) -> Result<Vec<SocketAddr>> {
    // An address can also be written as one number.
    if host.contains(['.', ':']) || host.starts_with(|c: char| c.is_ascii_digit()) {
        return Ok(addresses);
    }
    let Some(stranger) = addresses
        .iter()
        .map(SocketAddr::ip)
        .find(|ip| is_public(*ip))
    else {
        return Ok(addresses);
    };
    addresses.retain(|address| !is_public(address.ip()));
    if !addresses.is_empty() {
        return Ok(addresses);
    }
    Err(EngineError::new(
        Stage::Dns,
        ErrorKind::DnsFailed,
        format!("The URL has no domain: \"{host}\" was read as the host"),
    )
    .detail(format!(
        "The system completed the name and found a server on the internet, {stranger}. Nothing \
         was sent. Type the full name if you mean that server"
    )))
}

fn is_public(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    // Shared by providers and private networks (RFC 6598), and for tests (RFC 2544), which some
    // proxy programs use for every name.
    let is_shared = matches!(ip, IpAddr::V4(v4)
        if matches!(v4.octets(), [100, 64..=127, ..] | [198, 18 | 19, ..]));
    !(ip.is_loopback() || ip.is_unspecified() || is_local_network(ip) || is_shared)
}

async fn open(
    host: &str,
    port: u16,
    progress: &Progress,
    times: &mut Timings,
) -> Result<TcpStream> {
    let addresses = resolve(host, port, progress, times).await?;
    dial(addresses, progress, times).await
}

async fn dial(
    addresses: Vec<SocketAddr>,
    progress: &Progress,
    times: &mut Timings,
) -> Result<TcpStream> {
    progress.enter(Stage::Connect);
    let start = Instant::now();
    let result = race(alternate(addresses)).await;
    times.connect += start.elapsed();
    result
}

/// Changes between IPv6 and IPv4 so that one broken family costs one step only.
fn alternate(addresses: Vec<SocketAddr>) -> Vec<SocketAddr> {
    let first_is_v6 = addresses.first().is_some_and(SocketAddr::is_ipv6);
    let (first, second): (Vec<_>, Vec<_>) = addresses
        .into_iter()
        .partition(|a| a.is_ipv6() == first_is_v6);
    let mut second = second.into_iter();
    let mut out = Vec::new();
    for address in first {
        out.push(address);
        out.extend(second.next());
    }
    out.extend(second);
    out
}

async fn race(addresses: Vec<SocketAddr>) -> Result<TcpStream> {
    let mut waiting = addresses.into_iter();
    let mut running: JoinSet<(SocketAddr, std::io::Result<TcpStream>)> = JoinSet::new();
    let mut first_error = None;
    let mut start_next = true;
    loop {
        if start_next && let Some(address) = waiting.next() {
            running.spawn(async move { (address, TcpStream::connect(address).await) });
        }
        if running.is_empty() {
            return Err(first_error.unwrap_or_else(|| no_address("without address")));
        }
        let more = waiting.len() > 0;
        tokio::select! {
            done = running.join_next() => {
                start_next = true;
                match done {
                    Some(Ok((_, Ok(stream)))) => return Ok(stream),
                    Some(Ok((address, Err(e)))) => {
                        first_error.get_or_insert(EngineError::connect(address, &e));
                    }
                    Some(Err(_)) | None => {}
                }
            }
            () = tokio::time::sleep(NEXT_ADDRESS_DELAY), if more => start_next = true,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn kept(host: &str, addresses: &[&str]) -> Result<Vec<String>> {
        let addresses = addresses
            .iter()
            .map(|ip| SocketAddr::new(ip.parse().unwrap(), 80));
        let kept = without_strangers(host, addresses.collect())?;
        Ok(kept.iter().map(|a| a.ip().to_string()).collect())
    }

    /// `http://api/auth/login` went to whatever the domain of the network led to.
    #[test]
    fn a_host_without_a_domain_does_not_lead_to_the_internet() {
        for public in ["45.60.0.1", "2606:4700::1", "::ffff:8.8.8.8"] {
            let error = kept("api", &[public]).unwrap_err();
            assert_eq!(error.stage, Stage::Dns);
            assert!(error.message.contains("no domain: \"api\""), "{error}");
            assert!(error.detail.contains("Nothing was sent"), "{error}");
        }
    }

    #[test]
    fn names_of_the_own_network_work() {
        for own in [
            "127.0.0.1",
            "::1",
            "10.0.0.5",
            "172.16.0.9",
            "192.168.1.2",
            "169.254.3.4",
            "100.100.1.1",
            "198.18.0.7",
            "fd00::1",
            "fe80::1",
        ] {
            assert_eq!(kept("nas", &[own]).unwrap(), [own]);
        }
        // A router at home gives a device both kinds of addresses.
        let both = ["2606:4700::1", "192.168.1.2"];
        assert_eq!(kept("nas", &both).unwrap(), ["192.168.1.2"]);
    }

    #[test]
    fn full_names_and_numbers_go_anywhere() {
        for host in ["api.shop.test", "api.", "134744072", "2606:4700::1"] {
            assert_eq!(kept(host, &["8.8.8.8"]).unwrap(), ["8.8.8.8"]);
        }
    }
}
