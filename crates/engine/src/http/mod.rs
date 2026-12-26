//! The HTTP engine below the request pipeline.
//!
//! HTTP/1.1 has its own codec, so requests reach the server exactly as they were typed. HTTP/2
//! goes through hyper. TLS is OpenSSL. Every error names the stage that failed.
//!
//! This layer takes a [`Request`] whose variables are already filled in. The functions in the
//! crate root build that request from a collection item.

pub mod body;
pub mod builder;
pub mod connect;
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
pub mod system_proxy;
pub mod tls;
mod tls_init;
pub mod url;

pub use download::{Event, EventSender, PausedId};
pub use engine::{Engine, Exchange, Hold, Outcome, ResumeTarget, Summary, Version};
pub use error::{EngineError, ErrorKind, Hint, Result, Stage};
pub use request::{AuthStep, HostCertificate, HttpVersion, Request, Settings};
