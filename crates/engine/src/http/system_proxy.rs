//! The proxy settings of the operating system. They are only read, never written.
//!
//! `proxy-watch` is only used to read. Its own PAC support is not used: on macOS it goes
//! through CFNetwork, which drops `HTTPS` and `SOCKS5` entries without a word. The file is run in
//! `script-host` instead. Only the search for a proxy by itself (WPAD) is left to Windows.

use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use api_scripts::pac::{Pac, PacQuestion};
use proxy_watch::{Effective, Error, PacSource, ProxyConfig, ProxyEndpoint, ProxyEnv, ProxyScheme};
use tokio::sync::Mutex;

use crate::http::connect;
use crate::http::error::Result;
use crate::http::proxy::{Proxy, ProxyKind, ProxyRoute, ProxyStep, parse_pac_answer, unresolved};
use crate::http::url::Target;

/// For the tests that give their own settings.
#[doc(hidden)]
pub use proxy_watch;

/// A PAC file is loaded again after this time: the network may have changed.
const FRESH: Duration = Duration::from_secs(300);

/// Reads the settings for each request, and finds the proxy in them. Clones share what they
/// have loaded.
#[derive(Clone)]
pub struct SystemProxy {
    inner: Arc<Inner>,
}

struct Inner {
    source: Source,
    pac: Pac,
    /// One request loads the file, and the others wait for it.
    loaded: Mutex<Option<Loaded>>,
}

enum Source {
    /// Every request goes out directly.
    Nothing,
    System,
    Fixed(Box<(ProxyConfig, ProxyEnv)>),
}

struct Loaded {
    url: String,
    script: Arc<str>,
    at: Instant,
}

/// Where the PAC script comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PacScript {
    Url(String),
    Inline(String),
}

/// What the settings say for one target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    Route(ProxyRoute),
    Script(PacScript),
}

impl SystemProxy {
    /// The settings of this computer. PAC files run in `program`, or in the `script-host` next
    /// to the application.
    pub fn of_this_computer(program: Option<PathBuf>) -> Self {
        Self::with(Source::System, program)
    }

    /// Reads nothing: as on a computer without a proxy.
    pub fn none() -> Self {
        Self::with(Source::Nothing, None)
    }

    /// Settings of a test in place of the ones of the computer.
    #[doc(hidden)]
    pub fn fixed(config: ProxyConfig, env: ProxyEnv, program: Option<PathBuf>) -> Self {
        Self::with(Source::Fixed(Box::new((config, env))), program)
    }

    fn with(source: Source, program: Option<PathBuf>) -> Self {
        Self {
            inner: Arc::new(Inner {
                source,
                pac: Pac::new(program),
                loaded: Mutex::default(),
            }),
        }
    }

    /// What the settings say now.
    pub(crate) async fn answer(&self, target: &Target, use_environment: bool) -> Result<Answer> {
        // As in browsers: what runs on this computer is not asked for through a proxy.
        if is_this_computer(target.host_name()) {
            return Ok(Answer::Route(ProxyRoute::Direct));
        }
        let (inner, target) = (self.inner.clone(), target.clone());
        let read = move || {
            let config = inner.source.read(use_environment)?;
            answer(&config, &target)
        };
        // Takes far below a millisecond, unless a service of the system hangs.
        tokio::task::spawn_blocking(read).await.map_err(unusable)?
    }

    /// The file at `url`. `load` gets it when it is not here yet, or too old.
    pub(crate) async fn script<F: Future<Output = Result<Arc<str>>>>(
        &self,
        url: &str,
        load: impl FnOnce() -> F,
    ) -> Result<Arc<str>> {
        let mut loaded = self.inner.loaded.lock().await;
        if let Some(known) = &*loaded
            && known.url == url
            && known.at.elapsed() < FRESH
        {
            return Ok(known.script.clone());
        }
        let script = load().await?;
        *loaded = Some(Loaded {
            url: url.to_string(),
            script: script.clone(),
            at: Instant::now(),
        });
        Ok(script)
    }

    /// Asks the file for the proxy of `target`. It only gets scheme, host and port: path, query
    /// and login could leak through the names that it looks up.
    pub(crate) async fn run(&self, script: &Arc<str>, target: &Target) -> Result<ProxyRoute> {
        let url = format!("{}://{}/", target.scheme.as_str(), target.authority());
        let question = PacQuestion {
            url: &url,
            host: target.host_name(),
            own: own_address(),
        };
        let lookup = |name: String| async move { connect::addresses_of(&name).await };
        let answer = self.inner.pac.find(script, question, lookup).await;
        let answer = answer.map_err(|cause| {
            unresolved(format!("The PAC file of the system gave no proxy: {cause}"))
        })?;
        parse_pac_answer(&answer)
    }
}

impl Source {
    /// The environment counts when the system has no proxy. Blocking.
    fn read(&self, use_environment: bool) -> Result<ProxyConfig> {
        let config = match self {
            Self::Nothing => return Ok(ProxyConfig::direct()),
            Self::System => match proxy_watch::read() {
                Ok(config) => config,
                // A Linux with neither the settings of GNOME nor those of KDE has no place where
                // somebody could have set a proxy, apart from the environment.
                Err(Error::Unsupported) if cfg!(target_os = "linux") && !is_gnome() => {
                    ProxyConfig::direct()
                }
                Err(e) => {
                    return Err(unresolved("The system proxy settings can't be read").detail(e));
                }
            },
            Self::Fixed(fixed) => fixed.0.clone(),
        };
        if config.sources.is_empty() && !config.unreadable.is_empty() {
            return Err(unresolved("The system proxy settings can't be read"));
        }
        if !use_environment || config.effective() != Effective::Direct {
            return Ok(config);
        }
        let env = match self {
            Self::Fixed(fixed) => fixed.1.clone(),
            _ => ProxyEnv::from_env().map_err(|e| {
                unresolved("The proxy environment variables can't be used").detail(e)
            })?,
        };
        Ok(match env.is_configured() {
            true => ProxyConfig::from_records(vec![env.to_record()]),
            false => config,
        })
    }
}

/// A desktop of the GNOME family always has the settings. Not finding them there means that a
/// proxy could be set which we don't see.
fn is_gnome() -> bool {
    let value = |name| std::env::var(name).unwrap_or_default();
    match value("XDG_CURRENT_DESKTOP") {
        desktop if desktop.trim().is_empty() => names_gnome(&value("DESKTOP_SESSION")),
        desktop => names_gnome(&desktop),
    }
}

/// `names` as in `XDG_CURRENT_DESKTOP`, for example `ubuntu:GNOME`.
fn names_gnome(names: &str) -> bool {
    names.split(':').any(|name| {
        let name = name.trim().to_ascii_lowercase();
        let family = ["unity", "cinnamon", "x-cinnamon", "mate", "pantheon"];
        name.starts_with("gnome") || family.contains(&name.as_str())
    })
}

fn unusable(cause: impl std::fmt::Display) -> crate::http::EngineError {
    unresolved("The system proxy settings can't be used").detail(cause)
}

fn is_this_computer(host: &str) -> bool {
    match host.parse::<IpAddr>() {
        Ok(ip) => ip.to_canonical().is_loopback(),
        Err(_) => {
            let name = host.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
    }
}

/// The address of this computer in the network that leads outside. Nothing is sent for it.
fn own_address() -> Ipv4Addr {
    let ask = || {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        // An address that is reserved for examples (RFC 5737).
        socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9))?;
        socket.local_addr()
    };
    match ask().map(|address| address.ip()) {
        Ok(IpAddr::V4(own)) if !own.is_unspecified() => own,
        _ => Ipv4Addr::LOCALHOST,
    }
}

/// Nothing is skipped: a setting that can't be used is an error. Otherwise the request would
/// go out without the proxy.
fn answer(config: &ProxyConfig, target: &Target) -> Result<Answer> {
    match config.effective() {
        Effective::Direct => return Ok(Answer::Route(ProxyRoute::Direct)),
        Effective::Pac(PacSource::Url(url)) => {
            return Ok(Answer::Script(PacScript::Url(url.to_string())));
        }
        Effective::Pac(PacSource::Inline(script)) => {
            return Ok(Answer::Script(PacScript::Inline(script.clone())));
        }
        Effective::AutoDetect if cfg!(not(windows)) => {
            return Err(unresolved(
                "The system looks for a proxy by itself (WPAD), which is not supported",
            ));
        }
        _ => {}
    }
    // Path, query and login could leak to whoever answers for the proxy.
    let url = format!("{}://{}/", target.scheme.as_str(), target.authority());
    let url = proxy_watch::Url::parse(&url).map_err(unusable)?;
    let steps = resolve(config, &url).map_err(|e: Error| unusable(e))?;
    let steps: Vec<ProxyStep> = steps
        .iter()
        .map(|step| match step.endpoint() {
            None => Ok(ProxyStep::Direct),
            Some(endpoint) => proxy(endpoint).map(ProxyStep::Via),
        })
        .collect::<Result<_>>()?;
    Ok(Answer::Route(if steps == [ProxyStep::Direct] {
        ProxyRoute::Direct
    } else {
        ProxyRoute::Steps(steps)
    }))
}

#[cfg(not(windows))]
use proxy_watch::resolve;

/// Windows searches the network and runs the file that it finds, as for its own programs. When
/// there is none, the proxy that is set beside it counts, or the request goes out directly.
#[cfg(windows)]
fn resolve(
    config: &ProxyConfig,
    url: &proxy_watch::Url,
) -> std::result::Result<Vec<proxy_watch::ProxyStep>, Error> {
    use proxy_watch::pac::WinHttpPacResolver;
    use std::sync::OnceLock;

    /// The first search can take seconds. A search that finds nothing is remembered as long as
    /// this lives.
    static SEARCH: OnceLock<WinHttpPacResolver> = OnceLock::new();
    const LIMIT: Duration = Duration::from_secs(15);

    if config.effective() != Effective::AutoDetect {
        return proxy_watch::resolve(config, url);
    }
    let search = match SEARCH.get() {
        Some(search) => search,
        None => {
            let new = WinHttpPacResolver::with_timeout(LIMIT)?.with_wpad(true);
            SEARCH.get_or_init(|| new)
        }
    };
    search.resolve_config(config, url)
}

fn proxy(endpoint: &ProxyEndpoint) -> Result<Proxy> {
    let kind = match endpoint.scheme {
        ProxyScheme::Http => ProxyKind::Http,
        ProxyScheme::Https => ProxyKind::Https,
        ProxyScheme::Socks4 => ProxyKind::Socks4,
        ProxyScheme::Socks4a => ProxyKind::Socks4a,
        ProxyScheme::Socks5 => ProxyKind::Socks5,
        ProxyScheme::Socks5h => ProxyKind::Socks5h,
        other => return Err(unresolved(format!("Unknown proxy type {}", other.as_str()))),
    };
    Ok(Proxy {
        kind,
        host: endpoint
            .host
            .to_string()
            .trim_matches(['[', ']'])
            .to_string(),
        port: endpoint.port,
        // On macOS the password is in the keychain, which is not read here.
        login: endpoint.auth.as_ref().and_then(|auth| {
            let password = auth.password()?;
            Some((auth.username().to_string(), password.to_string()))
        }),
        tunnel: false,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::http::url::Url;
    use proxy_watch::{ManualProxy, ProxyConfigSource, ProxyEntry, Scheme, SourceRecord};

    fn target(url: &str) -> Target {
        Target::new(&Url::parse(url), true).unwrap()
    }

    fn system(record: SourceRecord, env: &[(&str, &str)]) -> SystemProxy {
        let config = ProxyConfig::from_records(vec![record]);
        let env = ProxyEnv::from_vars(env.iter().copied()).unwrap();
        SystemProxy::fixed(config, env, None)
    }

    fn manual(url: &str) -> SourceRecord {
        let endpoint = ProxyEndpoint::parse(url, 1).unwrap();
        let entries = [(Scheme::Https, ProxyEntry::Use(endpoint))];
        SourceRecord::manual(
            ProxyConfigSource::SystemConfigurationState,
            ManualProxy::new(entries.into(), Default::default()),
        )
    }

    fn direct() -> SourceRecord {
        SourceRecord::direct(ProxyConfigSource::SystemConfigurationState)
    }

    /// The proxies in a short form.
    async fn found(system: &SystemProxy, url: &str, use_environment: bool) -> String {
        match system.answer(&target(url), use_environment).await.unwrap() {
            Answer::Route(ProxyRoute::Direct) => "direct".into(),
            Answer::Route(ProxyRoute::Steps(steps)) => format!("{steps:?}"),
            Answer::Script(script) => format!("{script:?}"),
        }
    }

    #[tokio::test]
    async fn manual_settings_of_the_system() {
        let system = system(manual("socks5://127.0.0.1:1"), &[("http_proxy", "env:2")]);
        let via = "[Via(Socks5 127.0.0.1:1)]";
        assert_eq!(found(&system, "https://x.test/", false).await, via);
        assert_eq!(found(&system, "http://x.test/", false).await, "direct");
        // The system has a proxy, so the environment does not count, not even in parts.
        assert_eq!(found(&system, "http://x.test/", true).await, "direct");
        for own in ["localhost", "a.LOCALHOST.", "127.1.2.3", "[::1]"] {
            let url = format!("https://{own}/");
            assert_eq!(found(&system, &url, true).await, "direct", "{own}");
        }
    }

    #[tokio::test]
    async fn the_environment_counts_when_it_is_wanted() {
        let env = [
            ("HTTPS_PROXY", "http://us:pw@env:3128"),
            ("no_proxy", ".corp"),
        ];
        let system = system(direct(), &env);
        let url = "https://x.test/";
        assert_eq!(found(&system, url, false).await, "direct");
        assert_eq!(found(&system, url, true).await, "[Via(Http env:3128)]");
        assert_eq!(found(&system, "https://x.corp/", true).await, "direct");
        assert_eq!(found(&system, "http://x.test/", true).await, "direct");
    }

    #[tokio::test]
    async fn a_setting_that_cannot_be_used_stops_the_request() {
        #[cfg(not(windows))]
        let auto = SourceRecord::auto_detect(ProxyConfigSource::SystemConfigurationState);
        let bad = [("https_proxy", "ftp://x")];
        for (system, text) in [
            #[cfg(not(windows))]
            (system(auto, &[]), "(WPAD)"),
            (system(direct(), &bad), "can't be used"),
        ] {
            let error = system.answer(&target("https://x.test/"), true).await;
            assert!(error.unwrap_err().message.contains(text));
        }
        let unread = ProxyConfig::direct()
            .with_unreadable(vec![ProxyConfigSource::SystemConfigurationState]);
        let env = ProxyEnv::from_vars([("a", "b")]).unwrap();
        let system = SystemProxy::fixed(unread, env, None);
        let error = system.answer(&target("https://x.test/"), false).await;
        assert!(error.unwrap_err().message.contains("can't be read"));
    }

    /// Nothing in a network answers the search, unless somebody made it so. Then the proxy that
    /// is set beside it counts.
    #[cfg(windows)]
    #[tokio::test]
    async fn windows_looks_for_a_proxy_by_itself() {
        let auto = SourceRecord::auto_detect(ProxyConfigSource::SystemConfigurationState);
        let system_of = |record| system(record, &[]);
        let url = "https://x.test/";
        assert_eq!(found(&system_of(auto), url, false).await, "direct");
        let mut both = manual("http://127.0.0.1:1");
        both.settings.auto_detect = true;
        let via = "[Via(Http 127.0.0.1:1)]";
        assert_eq!(found(&system_of(both), url, false).await, via);
    }

    #[tokio::test]
    async fn files_are_named_by_their_address() {
        let url = proxy_watch::Url::parse("http://10.0.0.1/p.pac").unwrap();
        let record = SourceRecord::pac(ProxyConfigSource::SystemConfigurationState, url);
        let system = system(record, &[]);
        let script = "Url(\"http://10.0.0.1/p.pac\")";
        assert_eq!(found(&system, "https://x.test/", true).await, script);
        // One load is enough for all requests.
        for _ in 0..2 {
            let load = || async { Ok(Arc::from("text")) };
            assert_eq!(&*system.script("u", load).await.unwrap(), "text");
            let fail = || async { Err(unresolved("not again")) };
            assert_eq!(&*system.script("u", fail).await.unwrap(), "text");
            assert!(system.script("other", fail).await.is_err());
        }
    }

    #[test]
    fn the_desktops_with_settings_of_gnome_are_known() {
        for names in [
            "GNOME",
            "ubuntu:GNOME",
            "X-Cinnamon",
            "GNOME-Flashback:GNOME",
            "mate",
        ] {
            assert!(names_gnome(names), "{names}");
        }
        for names in ["", "KDE", "XFCE", "sway", "LXQt:other"] {
            assert!(!names_gnome(names), "{names}");
        }
    }

    /// Without the features of the library for Linux, every request there failed.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_settings_of_linux_desktops_are_read() {
        let folder = std::env::temp_dir().join(format!("proxy-of-kde-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let set = "[Proxy Settings]\nProxyType=1\nhttpsProxy=http://127.0.0.1 3128\n";
        std::fs::write(folder.join("kioslaverc"), set).unwrap();
        let read = |desktop: &str| {
            let vars = [
                ("XDG_CURRENT_DESKTOP", desktop.into()),
                ("XDG_CONFIG_HOME", folder.clone().into()),
            ];
            let vars = vars.map(|(name, value): (&str, std::ffi::OsString)| (name.into(), value));
            proxy_watch::read_in(&proxy_watch::CapturedEnv::from_vars(vars))
        };
        let config = read("KDE").unwrap();
        let Answer::Route(ProxyRoute::Steps(steps)) =
            answer(&config, &target("https://x.test/")).unwrap()
        else {
            panic!("{config:?}");
        };
        assert_eq!(format!("{steps:?}"), "[Via(Http 127.0.0.1:3128)]");
        // The settings of GNOME are not read when their feature is missing, on no computer.
        assert!(read("GNOME").is_ok());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_settings_of_this_computer_can_be_read() {
        let config = Source::System.read(true);
        assert!(config.is_ok(), "{config:?}");
        assert!(!own_address().is_unspecified());
    }
}
