//! Isolation part of `script-host`: lock, proof of the lock, and (test builds) attacks on it.
pub mod fds;
pub mod lockdown;
pub mod selfcheck;

#[cfg(feature = "probes")]
pub mod probes;
