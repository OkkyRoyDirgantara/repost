//! The page Proxy of Settings: the proxy of the system, one of the user's own, or none.
//!
//! The parts of an own proxy are stored as one address. A part counts when the keyboard leaves
//! its field, like the numbers of the other pages.

use std::time::Instant;

use api_core::json::Value;
use api_core::settings::{Key, ProxyMode, ProxySettings, Settings};
use api_engine::http::proxy::{Proxy, ProxyKind};
use api_store::SecretText;
use api_ui_kit::layout::{Center, Element, boxed, column, row};
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::tokens::size;
use api_ui_kit::widget::button::{link, radio_group};
use api_ui_kit::widget::dialog::{form, form_heading, form_row, form_row_with_help, notice};
use api_ui_kit::widget::dropdown::select;
use api_ui_kit::widget::field::text_field;
use api_ui_kit::widget::label::{label, paragraph};
use iced::Task;

use super::{flag, setting};
use crate::effect::{Effect, Step};
use crate::private::Hidden;
use crate::store::{self, Bridge};

pub const MODE: &str = "settings-proxy-mode";
pub const KIND: &str = "settings-proxy-kind";
pub const HOST: &str = "settings-proxy-host";
pub const PORT: &str = "settings-proxy-port";
pub const USERNAME: &str = "settings-proxy-username";
pub const PASSWORD: &str = "settings-proxy-password";
pub const EXCEPTIONS: &str = "settings-proxy-exceptions";
pub const FORGET: &str = "settings-proxy-forget";

/// Shown while the proxy of the user has no address. Such a request is not sent directly.
pub const NO_HOST: &str = "Requests can't be sent until the proxy has a host";
const EXAMPLES: &str = "Hosts to reach directly, such as localhost, *.example.com or 10.0.0.0/8";

const MODES: [ProxyMode; 3] = [ProxyMode::System, ProxyMode::Manual, ProxyMode::Off];

/// The name, the scheme of the address, and the port without one. With both kinds of SOCKS the
/// proxy looks up the names of hosts, because it may know names that this computer doesn't.
const KINDS: [(&str, &str, u16); 4] = [
    ("HTTP", "http", 80),
    ("HTTPS", "https", 443),
    ("SOCKS4", "socks4a", 1080),
    ("SOCKS5", "socks5h", 1080),
];

fn index_of(kind: ProxyKind) -> usize {
    match kind {
        ProxyKind::Http => 0,
        ProxyKind::Https => 1,
        ProxyKind::Socks4 | ProxyKind::Socks4a => 2,
        ProxyKind::Socks5 | ProxyKind::Socks5h => 3,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Host,
    Port,
    Username,
    Password,
    Exceptions,
}

const PARTS: [Part; 5] = [
    Part::Host,
    Part::Port,
    Part::Username,
    Part::Password,
    Part::Exceptions,
];

#[derive(Debug, Clone)]
pub enum Msg {
    Mode(ProxyMode),
    /// The place in the list of kinds.
    Kind(usize),
    Edit(Part, Hidden<Action>),
    /// The keyboard left the field, or `Enter` was pressed.
    Done(Part),
    /// Remove the stored password.
    Forget,
    Stored(Result<(), api_core::error::AppError>),
}

#[derive(Debug, Default)]
pub struct State {
    kind: usize,
    host: Field,
    port: Field,
    username: Field,
    /// Only what is typed now. A stored password is never shown.
    password: Field,
    exceptions: Field,
}

/// `host` and `port` as they belong into an address, if they can be there.
fn address(kind: usize, host: &str, port: &str) -> Option<String> {
    let (host, port) = (host.trim(), port.trim());
    if host.is_empty() {
        return Some(String::new());
    }
    let (_, scheme, usual) = KINDS.get(kind)?;
    let port = match port {
        "" => *usual,
        typed => typed.parse().ok().filter(|port| *port > 0)?,
    };
    let host = host.trim_matches(['[', ']']);
    let written = if host.contains(':') {
        format!("{scheme}://[{host}]:{port}")
    } else {
        format!("{scheme}://{host}:{port}")
    };
    let read = Proxy::parse(&written).ok()?;
    let is_host = !host.contains(['/', '\\', '?', '#', '@']);
    (is_host && read.host == host && read.port == port).then_some(written)
}

/// The parts of a proxy whose whole address was put into the field of the host.
fn whole_address(kind: usize, text: &str) -> Option<Proxy> {
    let text = text.trim();
    if text.contains("://") {
        return Proxy::parse(text).ok();
    }
    let has_port = text.matches(':').count() == 1 || text.contains("]:");
    let (_, scheme, _) = KINDS.get(kind)?;
    (has_port || text.contains('@'))
        .then(|| Proxy::parse(&format!("{scheme}://{text}")).ok())
        .flatten()
}

impl State {
    pub fn read(settings: &Settings) -> Self {
        let stored = &settings.network.proxy;
        let mut state = Self {
            username: Field::new(&*stored.username),
            exceptions: Field::new(&*stored.bypass),
            ..Self::default()
        };
        if let Ok(proxy) = Proxy::parse(&stored.url) {
            state.fill(&proxy);
        }
        state
    }

    fn fill(&mut self, proxy: &Proxy) {
        self.kind = index_of(proxy.kind);
        self.host = Field::new(&*proxy.host);
        let is_usual = KINDS[self.kind].2 == proxy.port;
        self.port = Field::new(if is_usual {
            String::new()
        } else {
            proxy.port.to_string()
        });
    }

    fn field(&mut self, part: Part) -> &mut Field {
        match part {
            Part::Host => &mut self.host,
            Part::Port => &mut self.port,
            Part::Username => &mut self.username,
            Part::Password => &mut self.password,
            Part::Exceptions => &mut self.exceptions,
        }
    }

    fn address(&self) -> Option<String> {
        address(self.kind, self.host.value(), self.port.value())
    }

    /// Stores everything that was typed.
    pub fn take_all(&mut self, settings: &Settings, store: &Bridge) -> Step<Msg> {
        PARTS
            .into_iter()
            .map(|part| self.take(part, settings, store))
            .fold(Step::none(), Step::join)
    }

    /// Stores this part if it is another one now. What can't be a part of an address goes
    /// back to the last one.
    fn take(&mut self, part: Part, settings: &Settings, store: &Bridge) -> Step<Msg> {
        let stored = &settings.network.proxy;
        match part {
            Part::Host | Part::Port => {
                let mut login = Step::none();
                if part == Part::Host
                    && let Some(proxy) = whole_address(self.kind, self.host.value())
                {
                    self.fill(&proxy);
                    if let Some((username, password)) = proxy.login {
                        self.username = Field::new(username);
                        self.password = Field::new(password);
                        login = self.take(Part::Username, settings, store).join(self.take(
                            Part::Password,
                            settings,
                            store,
                        ));
                    }
                }
                self.take_address(stored).join(login)
            }
            Part::Username => text_setting(
                Key::NetworkProxyUsername,
                self.username.value().trim(),
                &stored.username,
            ),
            Part::Exceptions => text_setting(
                Key::NetworkProxyBypass,
                self.exceptions.value().trim(),
                &stored.bypass,
            ),
            Part::Password if self.password.value().is_empty() => Step::none(),
            Part::Password => {
                let typed = std::mem::take(&mut self.password);
                Step::task(password(store, Some(SecretText::new(typed.value()))))
            }
        }
    }

    fn take_address(&mut self, stored: &ProxySettings) -> Step<Msg> {
        match self.address() {
            Some(address) => text_setting(Key::NetworkProxyUrl, &address, &stored.url),
            None => {
                match Proxy::parse(&stored.url) {
                    Ok(before) => self.fill(&before),
                    Err(_) => (self.host, self.port) = (Field::default(), Field::default()),
                }
                Step::none()
            }
        }
    }
}

fn text_setting(key: Key, typed: &str, before: &str) -> Step<Msg> {
    if typed == before {
        return Step::none();
    }
    Step::effect(Effect::Setting(key, Hidden(Value::string(typed))))
}

fn password(store: &Bridge, password: Option<SecretText>) -> Task<Msg> {
    let stored = store.handle().set_proxy_password(password);
    store::ask(stored, |answer| Msg::Stored(answer.map(|_| ())))
}

pub fn update(
    state: &mut State,
    msg: Msg,
    settings: &Settings,
    store: &Bridge,
    now: Instant,
) -> Step<Msg> {
    match msg {
        Msg::Mode(mode) => {
            let mode = Hidden(Value::string(mode.as_str()));
            Step::effect(Effect::Setting(Key::NetworkProxyMode, mode))
        }
        Msg::Kind(kind) => {
            state.kind = kind.min(KINDS.len() - 1);
            state.take_address(&settings.network.proxy)
        }
        Msg::Edit(part, action) => {
            state.field(part).perform(&action, now);
            Step::none()
        }
        Msg::Done(part) => state.take(part, settings, store),
        Msg::Forget => Step::task(password(store, None)),
        Msg::Stored(Ok(())) => Step::none(),
        Msg::Stored(Err(error)) => Step::effect(Effect::Failed(error)),
    }
}

pub fn view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, super::Msg> {
    let stored = &settings.network.proxy;
    let chosen = MODES.iter().position(|mode| *mode == stored.mode);
    let modes = radio_group(MODE, &["System", "Manual", "None"], chosen, |index| {
        let mode = MODES.get(index).copied().unwrap_or(ProxyMode::System);
        super::Msg::Proxy(Msg::Mode(mode))
    });
    let words = |text: &str| paragraph(text, |t| t.text_muted).into();
    let below: Element<'_, super::Msg> = match stored.mode {
        ProxyMode::Off => words("Every request goes to its server directly."),
        ProxyMode::System => column![
            paragraph(
                "Requests use the proxy, the PAC file and the exceptions that are set in this \
                 system.",
                |t| t.text_muted
            ),
            setting(
                "Also use proxy environment variables",
                "HTTP_PROXY, HTTPS_PROXY, ALL_PROXY and NO_PROXY, if the system has no proxy",
                flag(settings, Key::NetworkProxyUseEnvironment),
            )
        ]
        .into(),
        ProxyMode::Manual => manual(state, stored).map(super::Msg::Proxy),
    };
    let all = column![form_heading("Proxy"), modes, below].spacing(8);
    super::scrolled("settings-proxy", all)
}

fn manual<'a>(state: &'a State, stored: &'a ProxySettings) -> Element<'a, Msg> {
    let input = |part: Part, id: &'static str, field: &'a Field| {
        text_field(id, field.edit())
            .id(id)
            .on_action(move |action| Msg::Edit(part, Hidden(action)))
            .on_submit(Msg::Done(part))
            .on_blur(Msg::Done(part))
    };
    let kinds = KINDS.map(|(name, ..)| name);
    let kind = select(KIND, &kinds, Some(state.kind), Msg::Kind);
    // After the field: a widget that comes and goes before it would take its focus.
    let problem = |is_bad: bool, text: &'static str| {
        is_bad.then(|| label(text).size(size::SMALL).color(|t| t.danger))
    };
    let port = state.port.value().trim();
    let bad_port = !port.is_empty() && !port.parse::<u16>().is_ok_and(|port| port > 0);
    let bad_host = address(state.kind, state.host.value(), "").is_none()
        && whole_address(state.kind, state.host.value()).is_none();
    let usual = match KINDS[state.kind].2 {
        80 => "80",
        443 => "443",
        _ => "1080",
    };
    let has_password = stored.password.is_some();
    let forget = has_password.then(|| link("Remove").id(FORGET).on_press(Msg::Forget));
    let password = input(Part::Password, PASSWORD, &state.password)
        .placeholder(if has_password { "Saved" } else { "" })
        .secure(true);
    let host = input(Part::Host, HOST, &state.host).placeholder("proxy.example.com");
    let port = input(Part::Port, PORT, &state.port)
        .placeholder(usual)
        .width(110);
    let mut rows = vec![
        form_row("Type", boxed(kind).width(130)),
        form_row(
            "Host",
            row![host]
                .push(problem(bad_host, "Not the name of a host"))
                .spacing(8)
                .align_y(Center),
        ),
        form_row(
            "Port",
            row![port]
                .push(problem(bad_port, "1 to 65535"))
                .spacing(8)
                .align_y(Center),
        ),
        form_row("Username", input(Part::Username, USERNAME, &state.username)),
        form_row(
            "Password",
            row![password].push(forget).spacing(8).align_y(Center),
        ),
        form_row_with_help(
            "Exceptions",
            input(Part::Exceptions, EXCEPTIONS, &state.exceptions),
            EXAMPLES,
        ),
    ];
    if stored.url.is_empty() && state.host.value().trim().is_empty() {
        rows.push(notice(api_ui_kit::icon::TRIANGLE_ALERT, NO_HOST, ""));
    }
    form(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_made_of_its_parts() {
        let of = |kind, host, port| address(kind, host, port);
        assert_eq!(of(0, "", "x").as_deref(), Some(""));
        assert_eq!(of(0, " p.test ", "").as_deref(), Some("http://p.test:80"));
        assert_eq!(
            of(1, "p.test", "8443").as_deref(),
            Some("https://p.test:8443")
        );
        assert_eq!(
            of(2, "10.0.0.1", "").as_deref(),
            Some("socks4a://10.0.0.1:1080")
        );
        assert_eq!(of(3, "::1", " 9 ").as_deref(), Some("socks5h://[::1]:9"));
        assert_eq!(of(3, "[::1]", "").as_deref(), Some("socks5h://[::1]:1080"));
        for (host, port) in [
            ("a b", ""),
            ("a/b", ""),
            ("me@p.test", ""),
            ("p.test", "0"),
            ("p.test", "65536"),
            ("p.test", "x"),
        ] {
            assert_eq!(of(0, host, port), None, "{host} {port}");
        }
    }

    #[test]
    fn a_whole_address_may_be_put_into_the_host() {
        let parts = |text| {
            let proxy = whole_address(0, text)?;
            Some((index_of(proxy.kind), proxy.host, proxy.port, proxy.login))
        };
        let login = Some(("me".to_owned(), "p:w".to_owned()));
        assert_eq!(
            parts("socks5://me:p%3Aw@p.test:9"),
            Some((3, "p.test".into(), 9, login))
        );
        assert_eq!(parts("p.test:3128"), Some((0, "p.test".into(), 3128, None)));
        assert_eq!(parts("[::1]:3128"), Some((0, "::1".into(), 3128, None)));
        assert_eq!(parts("p.test"), None);
        assert_eq!(parts("::1"), None);
        assert_eq!(parts("ftp://p.test"), None);
    }
}
