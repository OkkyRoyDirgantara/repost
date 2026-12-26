//! Sending requests: HTTP, authentication, cookies. No iced and no SQLite here.
//!
//! [`Engine`] is what the application uses: it takes a collection item with its variables and
//! settings ([`ExecutionContext`]), sends it, and reports through [`EngineEvent`]s and a
//! [`SendSummary`]. Below it, [`http`] is the engine for requests that are already built.
//!
//! Call [`init`] first in `main`.

pub mod auth;
mod context;
pub mod cookies;
mod event;
mod failure;
pub mod http;
pub mod mask;
mod oauth2;
mod plan;
mod scripts;
mod send;
mod snippet;

pub use context::{
    AnyFile, Certificate, CertificateFiles, ExecutionContext, FileAccess, GrantedFiles, NoSecrets,
    SecretSource,
};
pub use event::{
    BodyHandle, BodyPreview, ConsoleEntry, ConsoleLevel, DownloadProgress, EngineEvent, ExchangeId,
    HeaderLine, HeaderSource, LoginStep, Purpose, ReceivedResponse, ResponseHead, Revealed,
    SendOutcome, SendSummary, SentRequest, TokenEvent,
};
pub use failure::{app_error, codes};
pub use http::connect::ConnectionInfo;
pub use http::progress::Timings;
pub use http::sse::{SseEvent, SseParser};
pub use http::store::{StoredBody, remove_old_bodies};
pub use http::system_proxy::SystemProxy;
pub use http::tls::{CertificateInfo, TlsInfo};
pub use http::{Hold, PausedId, Stage, Version};
pub use oauth2::{LOGIN_WAIT, NewToken, RenewableToken, Renewal, TokenError};
pub use scripts::ScriptSetup;
pub use send::{Engine, ResumeTarget};
pub use snippet::ShowSecrets;

/// Stops OpenSSL from reading a settings file of the system. Call it first in `main`, before
/// anything else uses TLS. Later calls do nothing.
pub fn init() {
    http::tls::init();
}
