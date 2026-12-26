//! HTTP engine for an API client.
//!
//! HTTP/1.1 has its own codec, so requests reach the server exactly as they were typed. HTTP/2
//! goes through hyper. TLS is OpenSSL. Every error names the stage that failed.

pub mod body;
pub mod builder;
pub mod connect;
pub mod cookie;
pub mod decode;
pub mod download;
pub mod engine;
pub mod error;
pub mod h1;
pub mod h2;
pub mod header;
pub mod io;
mod mime_table;
pub mod pool;
pub mod progress;
pub mod proxy;
pub mod request;
pub mod sse;
pub mod store;
#[cfg(feature = "system-proxy")]
pub mod system_proxy;
pub mod tls;
pub mod url;

pub use download::{Event, EventSender, PausedId};
pub use engine::{Engine, Exchange, Hold, Outcome, ResumeTarget, Summary, Version};
pub use error::{EngineError, ErrorKind, Hint, Result, Stage};
pub use request::{Auth, HttpVersion, Request, Settings};
