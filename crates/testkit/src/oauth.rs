//! An OAuth 2.0 server that is strict where real ones are, and a browser that follows it.
//! It checks the client, the callback address, the code and PKCE by the RFCs on its own.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use openssl::base64;
use openssl::sha::sha256;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::Server;
use crate::recorder::{Recorded, Reply, read_request};

pub const CLIENT: &str = "client-1";
/// With signs that need encoding in a form.
pub const SECRET: &str = "s3cret&= %41+x";
/// A client of the authorization code grant that has no secret.
pub const PUBLIC_CLIENT: &str = "app-1";
pub const USER: &str = "ana";
pub const PASSWORD: &str = "p\u{e4}ss word";

struct Issued {
    redirect_uri: String,
    client: String,
    challenge: Option<(String, String)>,
}

#[derive(Default)]
struct State {
    codes: HashMap<String, Issued>,
    /// Each refresh token works once, for the client that got it.
    again: HashMap<String, String>,
    seen: Vec<Recorded>,
    count: usize,
    /// Seconds. `None`: an hour.
    lifetime: Option<u64>,
    /// What the next token request gets instead of a token.
    instead: Option<Reply>,
    /// What the login page answers instead of a code: the query after the callback.
    login: Option<String>,
}

pub struct OauthServer {
    pub server: Server,
    state: Arc<Mutex<State>>,
}

impl OauthServer {
    pub async fn start() -> Self {
        let state: Arc<Mutex<State>> = Arc::default();
        let shared = state.clone();
        let server = Server::start(move |mut stream| {
            let state = shared.clone();
            async move {
                let mut buf = Vec::new();
                while let Some((head, body)) = read_request(&mut stream, &mut buf).await {
                    let reply = state.lock().unwrap().answer(&head, &body);
                    if stream.write_all(&reply.bytes).await.is_err() {
                        return;
                    }
                }
            }
        })
        .await;
        Self { server, state }
    }

    pub fn auth_url(&self) -> String {
        self.server.url("/authorize?tenant=1")
    }

    pub fn token_url(&self) -> String {
        self.server.url("/token")
    }

    /// The next token request gets this answer.
    pub fn answer_instead(&self, reply: Reply) {
        self.state.lock().unwrap().instead = Some(reply);
    }

    /// The next login goes back to the callback with this query. `STATE` in it stands for the
    /// state of the login.
    pub fn login_instead(&self, query: &str) {
        self.state.lock().unwrap().login = Some(query.to_owned());
    }

    /// How many seconds the next tokens are good for.
    pub fn set_lifetime(&self, seconds: u64) {
        self.state.lock().unwrap().lifetime = Some(seconds);
    }

    /// The token requests since the last call.
    pub fn take(&self) -> Vec<Recorded> {
        std::mem::take(&mut self.state.lock().unwrap().seen)
    }
}

/// The fields of a form or a query.
pub fn fields(text: &str) -> HashMap<String, String> {
    text.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(key), decode(value))
        })
        .collect()
}

fn decode(text: &str) -> String {
    let mut out = Vec::new();
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'+' => b' ',
            b'%' => {
                let pair = [bytes.next().unwrap(), bytes.next().unwrap()];
                u8::from_str_radix(std::str::from_utf8(&pair).unwrap(), 16).unwrap()
            }
            other => other,
        });
    }
    String::from_utf8(out).unwrap()
}

fn encode(text: &str) -> String {
    let encode = |b: u8| match b {
        b if b.is_ascii_alphanumeric() => char::from(b).to_string(),
        b => format!("%{b:02X}"),
    };
    text.bytes().map(encode).collect()
}

fn json(status: u16, text: &str) -> Reply {
    Reply::new(
        status,
        &[("Content-Type", "application/json")],
        text.as_bytes(),
    )
}

fn error(status: u16, name: &str, text: &str) -> Reply {
    let text = format!(r#"{{"error": "{name}", "error_description": "{text}"}}"#);
    json(status, &text)
}

impl State {
    fn answer(&mut self, head: &[u8], body: &[u8]) -> Reply {
        let text = String::from_utf8_lossy(head).into_owned();
        let mut words = text.split(' ');
        let (method, target) = (words.next().unwrap(), words.next().unwrap());
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        match (method, path) {
            ("GET", "/authorize") => self.login(&fields(query)),
            ("POST", "/token") => {
                self.seen.push(Recorded {
                    connection: 0,
                    head: head.to_vec(),
                    body: body.to_vec(),
                });
                match self.instead.take() {
                    Some(reply) => reply,
                    None => self.token(&text, &fields(std::str::from_utf8(body).unwrap())),
                }
            }
            _ => Reply::new(404, &[], b"nothing here"),
        }
    }

    fn login(&mut self, query: &HashMap<String, String>) -> Reply {
        let get = |key: &str| query.get(key).cloned().unwrap_or_default();
        let redirect_uri = get("redirect_uri");
        // The parameters that were in the address of the page before must still be there.
        let implicit = get("response_type") == "token";
        if get("tenant") != "1"
            || !(implicit || get("response_type") == "code")
            || ![CLIENT, PUBLIC_CLIENT].contains(&&*get("client_id"))
            || !redirect_uri.starts_with("http://")
        {
            return Reply::new(400, &[], b"bad login request");
        }
        let separator = match redirect_uri.contains('?') {
            _ if implicit => '#',
            true => '&',
            false => '?',
        };
        let state = encode(&get("state"));
        let answer = match self.login.take() {
            Some(query) => query.replace("STATE", &state),
            None if implicit => {
                self.count += 1;
                format!(
                    "access_token=token-{}-abc%2Fdef&token_type=Bearer&expires_in=3600&state={state}",
                    self.count
                )
            }
            None => {
                self.count += 1;
                let code = format!("code+{}/=", self.count);
                let challenge = query.get("code_challenge").cloned();
                let issued = Issued {
                    redirect_uri: redirect_uri.clone(),
                    client: get("client_id"),
                    challenge: challenge.map(|c| (get("code_challenge_method"), c)),
                };
                self.codes.insert(code, issued);
                format!("code=code%2B{}%2F%3D&state={state}", self.count)
            }
        };
        let to = format!("{redirect_uri}{separator}{answer}");
        Reply::new(302, &[("Location", &to)], b"")
    }

    fn token(&mut self, head: &str, form: &HashMap<String, String>) -> Reply {
        let get = |key: &str| form.get(key).cloned().unwrap_or_default();
        let login = head.lines().find_map(|line| {
            let value = line.strip_prefix("Authorization: Basic ")?;
            let plain = String::from_utf8(base64::decode_block(value.trim()).ok()?).ok()?;
            let (id, secret) = plain.split_once(':')?;
            Some((id.to_owned(), secret.to_owned()))
        });
        if login.is_some() && form.contains_key("client_secret") {
            return error(400, "invalid_request", "two ways to log in");
        }
        let (client, secret) = login.unwrap_or_else(|| (get("client_id"), get("client_secret")));
        let is_known = match client.as_str() {
            CLIENT => secret == SECRET,
            PUBLIC_CLIENT => {
                let grants = ["authorization_code", "refresh_token"];
                secret.is_empty() && grants.contains(&&*get("grant_type"))
            }
            _ => false,
        };
        if !is_known {
            return error(401, "invalid_client", "who are you");
        }
        match get("grant_type").as_str() {
            "client_credentials" => {}
            "password" if get("username") == USER && get("password") == PASSWORD => {}
            "refresh_token" => match self.again.remove(&get("refresh_token")) {
                Some(owner) if owner == client => {}
                _ => return error(400, "invalid_grant", "unknown refresh token"),
            },
            "authorization_code" => {
                // A code works once.
                let Some(issued) = self.codes.remove(&get("code")) else {
                    return error(400, "invalid_grant", "unknown code");
                };
                if issued.redirect_uri != get("redirect_uri") || issued.client != client {
                    return error(400, "invalid_grant", "not for this address");
                }
                let verifier = get("code_verifier");
                let is_proven = match &issued.challenge {
                    None => client == CLIENT && verifier.is_empty(),
                    Some((method, challenge)) if method == "plain" => *challenge == verifier,
                    Some((_, challenge)) => {
                        let hash = base64::encode_block(&sha256(verifier.as_bytes()));
                        let hash = hash.replace('+', "-").replace('/', "_");
                        *challenge == hash.trim_end_matches('=')
                    }
                };
                if !is_proven {
                    return error(400, "invalid_grant", "the verifier is wrong");
                }
            }
            _ => return error(400, "invalid_grant", "wrong user or grant"),
        }
        self.count += 1;
        let again = format!("again-{}-abcdef", self.count);
        self.again.insert(again, client);
        let scope = form
            .get("scope")
            .map(|scope| format!(r#", "scope": "{scope}""#))
            .unwrap_or_default();
        json(
            200,
            &format!(
                r#"{{"access_token": "token-{0}-abcdef", "token_type": "Bearer", "expires_in": {1}, "refresh_token": "again-{0}-abcdef"{scope}}}"#,
                self.count,
                self.lifetime.unwrap_or(3600),
            ),
        )
    }
}

/// Opens an address like a browser that shows no page: it follows redirects and gives back the
/// status and the page at the end. A page that wants to know what stands behind the `#` gets it.
pub async fn browse(url: &str) -> (u16, String) {
    let (status, page, fragment, address) = follow(url).await;
    if !page.contains("location.hash") {
        return (status, page);
    }
    post(&address, &fragment).await
}

/// Sends a form to an address, as the script of a page would.
pub async fn post(url: &str, form: &str) -> (u16, String) {
    let rest = url.strip_prefix("http://").expect("http");
    let (host, target) = rest.split_once('/').unwrap_or((rest, ""));
    let mut stream = TcpStream::connect(host).await.expect("connect");
    let request = format!(
        "POST /{target} HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\n\r\n{form}",
        form.len()
    );
    stream.write_all(request.as_bytes()).await.expect("send");
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.expect("read");
    let answer = String::from_utf8(answer).expect("text");
    let (head, body) = answer.split_once("\r\n\r\n").expect("an answer");
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, body.to_owned())
}

/// The status, the page, what stood behind the `#`, and the address without that.
async fn follow(url: &str) -> (u16, String, String, String) {
    let mut url = url.to_owned();
    for _ in 0..5 {
        // The browser keeps for itself what stands behind the `#`.
        let shown = url.split('#').next().unwrap();
        let rest = shown.strip_prefix("http://").expect("http");
        let (host, target) = match rest.find(['/', '?']) {
            Some(at) if rest[at..].starts_with('/') => (&rest[..at], rest[at..].to_owned()),
            Some(at) => (&rest[..at], format!("/{}", &rest[at..])),
            None => (rest, "/".to_owned()),
        };
        let mut stream = TcpStream::connect(host).await.expect("connect");
        let request = format!("GET {target} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).await.expect("send");
        let mut answer = Vec::new();
        let mut chunk = [0; 4096];
        let page = loop {
            let text = String::from_utf8_lossy(&answer).into_owned();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let length = head
                    .lines()
                    .find_map(|line| line.strip_prefix("Content-Length: "))
                    .map_or(0, |length| length.parse().expect("length"));
                if body.len() >= length {
                    break (head.to_owned(), body.to_owned());
                }
            }
            let count = stream.read(&mut chunk).await.expect("read");
            assert!(count > 0, "the answer ends too early");
            answer.extend_from_slice(&chunk[..count]);
        };
        let (head, body) = page;
        let status: u16 = head.split(' ').nth(1).unwrap().parse().unwrap();
        let location = head
            .lines()
            .find_map(|line| line.strip_prefix("Location: "));
        match location {
            Some(location) if status / 100 == 3 => url = location.to_owned(),
            _ => {
                let (address, fragment) = url.split_once('#').unwrap_or((&url, ""));
                return (status, body, fragment.to_owned(), address.to_owned());
            }
        }
    }
    panic!("too many redirects");
}
