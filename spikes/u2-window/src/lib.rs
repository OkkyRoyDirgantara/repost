//! Spike U2, window and macOS part.
//!
//! `commands`, `key_gate`, `title_bar`, `platform`, `draft` and `instance` are meant to be
//! ported. `testkit` only exists to drive the spike from inside its own process.
#![deny(unsafe_code)]

pub mod commands;
pub mod draft;
pub mod instance;
pub mod key_gate;
pub mod platform;
pub mod title_bar;

#[cfg(target_os = "macos")]
pub mod testkit;
