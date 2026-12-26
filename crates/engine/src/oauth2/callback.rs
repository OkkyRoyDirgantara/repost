//! The address of this computer to which the browser returns after a login. It only listens on
//! the loopback interface, and only while the login is going on.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use super::{TokenError, form_pairs, invalid, member, reason};
use crate::event::{EngineEvent, LoginStep};
use crate::http::url::Url;

const MAX_HEAD: usize = 32 * 1024;
/// Browsers open connections before they need them.
const MAX_CONNECTIONS: usize = 32;
const PATIENCE: Duration = Duration::from_secs(20);
/// More than any token needs.
const MAX_BODY: usize = 256 * 1024;

/// A token comes behind the `#` of the address, which the browser keeps for itself. This script
/// of our own page sends it on to the same address, and shows what that says to it.
const BRIDGE: &str = "\
const say=(title,text)=>{document.title=title;\
document.querySelector('h1').textContent=title;document.querySelector('p').textContent=text};\
const answer=location.hash.slice(1);\
history.replaceState(null,'',location.pathname+location.search);\
fetch(location.href,{method:'POST',body:answer,\
headers:{'Content-Type':'application/x-www-form-urlencoded'}})\
.then(reply=>reply.text()).then(text=>{const lines=text.split('\\n');say(lines[0],lines[1]||'')})\
.catch(()=>say('The answer did not arrive','Start the login again.'));";

/// What the login has to bring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    Code,
    /// The implicit grant.
    Token,
}

impl Wanted {
    pub fn response_type(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Token => "token",
        }
    }

    fn member(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Token => "access_token",
        }
    }
}

pub struct Callback {
    listeners: Vec<TcpListener>,
    url: String,
    path: String,
}

/// What one connection brought.
enum Visit {
    /// Nothing for the login: another address, or no request at all.
    Other,
    /// The state is not the one that was given out.
    Stranger,
    /// The fields of the answer, with what was wanted among them.
    Done(Vec<(String, String)>),
    Failed(String),
}

impl Callback {
    /// `typed` is the address as the user registered it. Without a port a free one is taken,
    /// and an empty text stands for `http://127.0.0.1`.
    pub async fn listen(typed: &str) -> Result<Self, TokenError> {
        let typed = match typed.trim() {
            "" => "http://127.0.0.1",
            typed => typed,
        };
        let parts = Url::parse(typed);
        let is_http = parts
            .scheme
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("http"));
        let v4 = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let v6 = IpAddr::V6(Ipv6Addr::LOCALHOST);
        let addresses = match parts.host.to_ascii_lowercase().as_str() {
            "127.0.0.1" => vec![v4],
            "[::1]" => vec![v6],
            "localhost" => vec![v4, v6],
            _ => Vec::new(),
        };
        if !is_http || addresses.is_empty() || parts.user.is_some() {
            return Err(invalid(
                "The callback URL must be an address of this computer, such as \
                 http://127.0.0.1 or http://localhost:8080/callback. Register the same address \
                 with the service that you log in to",
            ));
        }
        let typed_port = match parts.port.as_deref() {
            None | Some("") => None,
            Some(port) => match port.parse::<u16>() {
                Ok(port) if port > 0 => Some(port),
                _ => return Err(invalid("The port of the callback URL is not a number")),
            },
        };
        let mut port = typed_port.unwrap_or(0);
        let mut listeners = Vec::new();
        let mut problem = None;
        for address in addresses {
            match TcpListener::bind(SocketAddr::new(address, port)).await {
                Ok(listener) => {
                    if let Ok(address) = listener.local_addr() {
                        port = address.port();
                    }
                    listeners.push(listener);
                }
                // With "localhost" one of the two is enough, but not when another program
                // has its place: the browser could take the answer there.
                Err(error) if error.kind() == io::ErrorKind::AddrNotAvailable => {
                    problem.get_or_insert(error);
                }
                Err(error) => return Err(cannot_listen(port, &error)),
            }
        }
        if listeners.is_empty() {
            let error = problem.unwrap_or_else(|| io::ErrorKind::AddrNotAvailable.into());
            return Err(cannot_listen(port, &error));
        }
        let url = match typed_port {
            Some(_) => typed.to_owned(),
            None => {
                // Directly after the host, as nothing but the port may differ from what was
                // registered.
                let end = typed.find("://").map_or(0, |at| at + 3) + parts.host.len();
                let (host, rest) = typed.split_at(end.min(typed.len()));
                format!("{host}:{port}{}", rest.strip_prefix(':').unwrap_or(rest))
            }
        };
        Ok(Self {
            listeners,
            url,
            path: format!("/{}", parts.path.unwrap_or_default()),
        })
    }

    /// The address that the server gets to see.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Waits for the answer to the login with this state. An answer with another state changes
    /// nothing: any page in the browser can send one.
    pub async fn wait(
        &self,
        state: &str,
        wanted: Wanted,
        out: &mpsc::Sender<EngineEvent>,
    ) -> Result<Vec<(String, String)>, String> {
        let mut visits = JoinSet::new();
        loop {
            tokio::select! {
                Some(visit) = visits.join_next() => match visit {
                    Ok(Visit::Done(fields)) => return Ok(fields),
                    Ok(Visit::Failed(reason)) => return Err(reason),
                    Ok(Visit::Stranger) => {
                        let _ = out.send(EngineEvent::Login(LoginStep::Refused)).await;
                    }
                    Ok(Visit::Other) | Err(_) => {}
                },
                stream = self.accept(), if visits.len() < MAX_CONNECTIONS => {
                    let (path, state) = (self.path.clone(), state.to_owned());
                    visits.spawn(async move {
                        let visit = serve(stream, &path, &state, wanted);
                        let visit = tokio::time::timeout(PATIENCE, visit);
                        visit.await.unwrap_or(Visit::Other)
                    });
                }
            }
        }
    }

    async fn accept(&self) -> TcpStream {
        loop {
            let next = async {
                match self.listeners.as_slice() {
                    [one, two] => tokio::select! {
                        stream = one.accept() => stream,
                        stream = two.accept() => stream,
                    },
                    [one, ..] => one.accept().await,
                    [] => std::future::pending().await,
                }
            };
            match next.await {
                Ok((stream, _)) => return stream,
                // Too many open files, for example. It can be over in a moment.
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    }
}

fn cannot_listen(port: u16, error: &io::Error) -> TokenError {
    let why = match error.kind() {
        io::ErrorKind::AddrInUse => "another program uses it",
        io::ErrorKind::PermissionDenied => "the system does not allow it",
        _ => "the system refused it",
    };
    invalid(format!(
        "The port {port} of the callback URL can't be opened, because {why}"
    ))
}

/// The target of a request, and the body when it was sent with POST. `None` for anything else.
async fn read_request(stream: &mut TcpStream) -> Option<(String, Option<String>)> {
    let mut data = Vec::new();
    let mut more = async |data: &mut Vec<u8>| {
        let mut chunk = [0; 4096];
        let count = stream.read(&mut chunk).await.ok();
        let count = count.filter(|count| *count > 0)?;
        data.extend_from_slice(&chunk[..count]);
        Some(())
    };
    let (target, start, length) = loop {
        more(&mut data).await?;
        let mut headers = [httparse::EMPTY_HEADER; 128];
        let mut request = httparse::Request::new(&mut headers);
        match request.parse(&data).ok()? {
            httparse::Status::Complete(start) => {
                let target = request.path?.to_owned();
                match request.method? {
                    "GET" => return Some((target, None)),
                    "POST" => {}
                    _ => return None,
                }
                let is_length =
                    |h: &&httparse::Header<'_>| h.name.eq_ignore_ascii_case("content-length");
                let length = request.headers.iter().find(is_length)?.value;
                let length: usize = std::str::from_utf8(length).ok()?.trim().parse().ok()?;
                break (target, start, length);
            }
            httparse::Status::Partial if data.len() > MAX_HEAD => return None,
            httparse::Status::Partial => {}
        }
    };
    if length > MAX_BODY {
        return None;
    }
    while data.len() < start + length {
        more(&mut data).await?;
    }
    let body = String::from_utf8_lossy(&data[start..start + length]);
    Some((target, Some(body.into_owned())))
}

/// `fields` are those of the query or of the body.
fn read_visit(fields: Vec<(String, String)>, state: &str, wanted: Wanted) -> Visit {
    let is_ours = member(&fields, "state") == Some(state);
    // Some servers leave the state out when they refuse.
    if (is_ours || member(&fields, "state").is_none())
        && let Some(reason) = reason(&fields)
    {
        return Visit::Failed(format!("The login failed: {reason}"));
    }
    match member(&fields, wanted.member()) {
        Some(_) if is_ours => Visit::Done(fields),
        Some(_) => Visit::Stranger,
        // Somebody opened the address by hand, or the server answers in another way.
        None => Visit::Other,
    }
}

async fn serve(mut stream: TcpStream, path: &str, state: &str, wanted: Wanted) -> Visit {
    let Some((target, body)) = read_request(&mut stream).await else {
        let _ = answer(&mut stream, "400 Bad Request", "This is not a login", "").await;
        return Visit::Other;
    };
    let (asked, query) = target.split_once('?').unwrap_or((&*target, ""));
    let visit = match &body {
        _ if asked != path => Visit::Other,
        // Only our own page posts, and only for a token.
        Some(_) if wanted != Wanted::Token => Visit::Other,
        Some(body) => read_visit(form_pairs(body), state, wanted),
        None => read_visit(form_pairs(query), state, wanted),
    };
    if matches!(visit, Visit::Other) && wanted == Wanted::Token && body.is_none() && asked == path {
        let _ = bridge(&mut stream).await;
        return visit;
    }
    let app = api_core::app::APP_NAME;
    let back = format!("You can close this page and return to {app}.");
    let (status, title, text) = match &visit {
        Visit::Other => ("404 Not Found", "There is nothing here", String::new()),
        Visit::Stranger => (
            "400 Bad Request",
            "This answer was refused",
            format!(
                "It does not belong to the login that {app} started. Finish that login, or \
                 start it again."
            ),
        ),
        Visit::Done(_) => ("200 OK", "You are logged in", back),
        Visit::Failed(_) => ("200 OK", "The login did not work", back),
    };
    let _ = match body {
        // For the script of our page.
        Some(_) => {
            let text = format!("{title}\n{text}");
            write(&mut stream, status, "text/plain", "", &text).await
        }
        None => answer(&mut stream, status, title, &text).await,
    };
    visit
}

fn page(title: &str, rest: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>{title}</title>\
         <style>:root{{color-scheme:light dark}}body{{font:16px/1.5 system-ui,sans-serif;\
         max-width:32rem;margin:20vh auto;padding:0 1.5rem}}h1{{font-size:1.4rem}}</style>\
         <h1>{title}</h1>{rest}</html>"
    )
}

/// The texts are ours: nothing that came with the request is ever shown.
async fn answer(stream: &mut TcpStream, status: &str, title: &str, text: &str) -> io::Result<()> {
    let page = page(title, &format!("<p>{text}</p>"));
    write(stream, status, "text/html", "", &page).await
}

/// The page that hands the token over. Nothing but its own script can run in it.
async fn bridge(stream: &mut TcpStream) -> io::Result<()> {
    let hash = STANDARD.encode(Sha256::digest(BRIDGE.as_bytes()));
    let allowed = format!("script-src 'sha256-{hash}'; connect-src 'self'; ");
    let rest = format!(
        "<p></p><noscript>The login needs JavaScript in this page.</noscript>\
         <script>{BRIDGE}</script>"
    );
    let page = page("One moment\u{2026}", &rest);
    write(stream, "200 OK", "text/html", &allowed, &page).await
}

async fn write(
    stream: &mut TcpStream,
    status: &str,
    kind: &str,
    allowed: &str,
    body: &str,
) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\n\
         Connection: close\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
         X-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none'; \
         {allowed}style-src 'unsafe-inline'; frame-ancestors 'none'\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.shutdown().await
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[tokio::test]
    async fn the_address_stays_as_it_was_registered() {
        let free = Callback::listen("").await.unwrap();
        let port = free.listeners[0].local_addr().unwrap().port();
        assert_eq!(free.url(), format!("http://127.0.0.1:{port}"));
        assert_eq!(free.path, "/");

        let path = Callback::listen("http://localhost/a/b?c=d").await.unwrap();
        let port = path.listeners[0].local_addr().unwrap().port();
        assert_eq!(path.url(), format!("http://localhost:{port}/a/b?c=d"));
        assert_eq!(path.path, "/a/b");

        drop(free);
        drop(path);
        let typed = format!("http://127.0.0.1:{port}/cb");
        let fixed = Callback::listen(&typed).await.unwrap();
        assert_eq!(fixed.url(), typed);
        let again = Callback::listen(&typed).await.map(|_| ()).unwrap_err();
        let TokenError::Failed(error) = again else {
            panic!("{again:?}");
        };
        assert!(error.message.contains("another program uses it"), "{error}");
    }

    #[tokio::test]
    async fn only_this_computer_can_be_the_callback() {
        for typed in [
            "https://oauth.pstmn.io/v1/callback",
            "http://127.0.0.1.evil.test/",
            "https://localhost:8080",
            "http://user@localhost:8080",
            "http://192.168.1.4:80",
            "localhost:8080",
            "http://localhost:99999",
            "http://localhost:0",
        ] {
            assert!(Callback::listen(typed).await.is_err(), "{typed}");
        }
    }

    #[test]
    fn a_visit_counts_only_with_the_right_state() {
        let visit = |query: &str| read_visit(form_pairs(query), "s1", Wanted::Code);
        let code = visit("code=a%2Bb&state=s1");
        assert!(matches!(code, Visit::Done(fields) if member(&fields, "code") == Some("a+b")));
        assert!(matches!(visit("code=a&state=s2"), Visit::Stranger));
        assert!(matches!(visit("code=a"), Visit::Stranger));
        assert!(matches!(visit("state=s1"), Visit::Other));
        assert!(matches!(visit("access_token=a&state=s1"), Visit::Other));
        let failed = visit("error=access_denied&error_description=No+way&state=s1");
        assert!(matches!(failed, Visit::Failed(text) if text.ends_with("No way (access_denied)")));
        assert!(matches!(visit("error=x&state=other"), Visit::Other));

        let visit = |body: &str| read_visit(form_pairs(body), "s1", Wanted::Token);
        assert!(matches!(visit("access_token=a&state=s1"), Visit::Done(_)));
        assert!(matches!(visit("access_token=a&state=s2"), Visit::Stranger));
        assert!(matches!(visit("access_token=a"), Visit::Stranger));
        assert!(matches!(visit("code=a&state=s1"), Visit::Other));
    }
}
