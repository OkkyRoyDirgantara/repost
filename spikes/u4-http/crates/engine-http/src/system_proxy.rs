//! Reads the proxy settings of the operating system. It never writes them.
//!
//! `proxy-watch` is only used to read. Its own PAC support is not used: on macOS it goes
//! through CFNetwork, which drops `HTTPS` and `SOCKS5` entries without a word.

use proxy_watch::{
    Effective, Error, PacSource, ProxyConfig, ProxyConfigSource, ProxyEndpoint, ProxyScheme,
};

use crate::error::{EngineError, ErrorKind, Result, Stage};
use crate::proxy::{PacEvaluator, Proxy, ProxyKind, ProxyRoute, ProxyStep, resolve_pac};
use crate::url::Target;

/// Where the PAC script comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PacScript {
    Url(String),
    Inline(String),
}

/// What the settings say for one target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Route(ProxyRoute),
    Script(PacScript),
}

fn unresolved(message: impl Into<String>) -> EngineError {
    EngineError::new(Stage::ProxyLookup, ErrorKind::ProxyUnresolved, message)
}

/// Blocking. Takes far below a millisecond on macOS, so it runs for every request.
pub fn read() -> Result<ProxyConfig> {
    proxy_watch::read().map_err(|e| unresolved("The system proxy settings can't be read").detail(e))
}

/// Nothing is skipped: a setting that can't be used is an error. Otherwise the request would
/// go out without the proxy.
pub fn answer(config: &ProxyConfig, target: &Target) -> Result<Answer> {
    if config.sources.is_empty() && !config.unreadable.is_empty() {
        return Err(unresolved("The system proxy settings can't be read"));
    }
    match config.effective() {
        Effective::Direct => return Ok(Answer::Route(ProxyRoute::Direct)),
        Effective::Pac(PacSource::Url(url)) => {
            return Ok(Answer::Script(PacScript::Url(url.to_string())));
        }
        Effective::Pac(PacSource::Inline(script)) => {
            return Ok(Answer::Script(PacScript::Inline(script.clone())));
        }
        Effective::AutoDetect => {
            return Err(unresolved(
                "Automatic proxy discovery (WPAD) is not supported. Enter the PAC address",
            ));
        }
        _ => {}
    }
    let url = format!("{}://{}/", target.scheme.as_str(), target.authority());
    let url = proxy_watch::Url::parse(&url)
        .map_err(|e| unresolved("The system proxy settings don't fit this address").detail(e))?;
    let steps = proxy_watch::resolve(config, &url)
        .map_err(|e: Error| unresolved("The system proxy settings can't be used").detail(e))?;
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

/// The whole way: settings, then PAC script when there is one. `evaluators` makes an evaluator
/// for a script.
pub async fn route<E: PacEvaluator>(
    config: &ProxyConfig,
    target: &Target,
    evaluator: impl FnOnce(PacScript) -> E,
) -> Result<ProxyRoute> {
    match answer(config, target)? {
        Answer::Route(route) => Ok(route),
        Answer::Script(script) => resolve_pac(&evaluator(script), target).await,
    }
}

/// For the Console: which setting was used.
pub fn describe(config: &ProxyConfig) -> String {
    let kind = match config.effective() {
        Effective::Direct => "no proxy",
        Effective::Pac(_) => "PAC file",
        Effective::AutoDetect => "WPAD",
        Effective::Manual(_) => "manual",
        _ => "unknown",
    };
    let source = config.primary().map(|s| s.source);
    format!(
        "{kind}, from {}",
        source.map_or("nothing", ProxyConfigSource::name)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::url::Url;
    use proxy_watch::{ManualProxy, SourceRecord};

    fn target(url: &str) -> Target {
        Target::new(&Url::parse(url), true).expect("target")
    }

    struct Double(&'static str);
    impl PacEvaluator for Double {
        async fn find_proxy(&self, url: &str, host: &str) -> std::result::Result<String, String> {
            assert_eq!((url, host), ("https://api.test:8443/", "api.test"));
            Ok(self.0.to_string())
        }
    }

    #[tokio::test]
    async fn pac_keeps_https_and_socks5() {
        let url = proxy_watch::Url::parse("http://127.0.0.1/p.pac").expect("url");
        let config = ProxyConfig::from_records(vec![SourceRecord::pac(
            ProxyConfigSource::SystemConfigurationState,
            url,
        )]);
        let target = target("https://user:pw@api.test:8443/secret?token=1");
        let route = route(&config, &target, |script| {
            assert_eq!(script, PacScript::Url("http://127.0.0.1/p.pac".into()));
            Double("HTTPS secure:1; SOCKS5 socks:2")
        })
        .await
        .expect("route");
        let kinds: Vec<_> = route
            .steps()
            .iter()
            .map(|s| match s {
                ProxyStep::Via(p) => p.kind,
                ProxyStep::Direct => panic!("direct"),
            })
            .collect();
        assert_eq!(kinds, [ProxyKind::Https, ProxyKind::Socks5h]);
    }

    #[test]
    fn manual_settings() {
        let endpoint = ProxyEndpoint::parse("socks5://127.0.0.1:1", 1).expect("endpoint");
        let manual = ManualProxy::new(
            [(
                proxy_watch::Scheme::Https,
                proxy_watch::ProxyEntry::Use(endpoint),
            )]
            .into(),
            Default::default(),
        );
        let config = ProxyConfig::from_records(vec![SourceRecord::manual(
            ProxyConfigSource::SystemConfigurationState,
            manual,
        )]);
        let Answer::Route(ProxyRoute::Steps(steps)) =
            answer(&config, &target("https://x.test/")).expect("answer")
        else {
            panic!("no steps");
        };
        assert!(matches!(&steps[..], [ProxyStep::Via(p)] if p.kind == ProxyKind::Socks5));
        let plain = answer(&config, &target("http://x.test/")).expect("answer");
        assert_eq!(plain, Answer::Route(ProxyRoute::Direct));
    }
}
