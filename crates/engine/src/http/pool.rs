//! Idle HTTP/1.1 connections and shared HTTP/2 connections.
//!
//! A connection is only reused when everything in [`PoolKey`] is equal.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use crate::http::connect::{Connected, ConnectionInfo};
use crate::http::h2::Sender;
use crate::http::proxy::ProxyStep;
use crate::http::tls::{Offer, TlsKey};
use crate::http::url::Scheme;

/// Node closes idle connections after 5 seconds, so ours end a little earlier. This avoids
/// most requests that are written to a connection the server is about to close.
pub const IDLE_LIMIT: Duration = Duration::from_secs(4);

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PoolKey {
    pub scheme: Scheme,
    pub host: String,
    pub port: u16,
    pub proxy: ProxyStep,
    /// Verification, CA set, client certificate, versions and ciphers.
    pub tls: Option<TlsKey>,
    pub server_name: String,
    pub offer: Offer,
    /// See [`crate::http::Settings::group`].
    pub group: Option<Arc<str>>,
}

/// Holds the one connection of an NTLM login between its requests, where no other request
/// can take it.
#[derive(Clone, Default)]
pub struct Pin(Arc<Mutex<Option<Pinned>>>);

struct Pinned {
    key: PoolKey,
    connection: Connected,
    server_limit: Option<u64>,
}

impl Pin {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Pinned>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The pinned connection, when it goes to the same place and is still open.
    pub fn take(&self, key: &PoolKey) -> Option<Connected> {
        let pinned = self.lock().take()?;
        (pinned.key == *key && pinned.connection.tcp.is_quiet()).then_some(pinned.connection)
    }

    pub fn keep(&self, key: PoolKey, connection: Connected, server_limit: Option<u64>) {
        *self.lock() = Some(Pinned {
            key,
            connection,
            server_limit,
        });
    }

    /// The login is over: the connection becomes an idle connection of its group.
    pub fn release(&self, pool: &Pool) {
        if let Some(pinned) = self.lock().take() {
            pool.put(pinned.key, pinned.connection, pinned.server_limit);
        }
    }
}

struct Idle {
    connection: Connected,
    until: Instant,
}

#[derive(Clone)]
pub struct Shared {
    pub sender: Sender,
    /// Cancelled when the connection ends.
    pub ended: CancellationToken,
    pub info: Arc<ConnectionInfo>,
    until: Instant,
}

#[derive(Default)]
struct State {
    idle: HashMap<PoolKey, Vec<Idle>>,
    shared: HashMap<PoolKey, Shared>,
}

#[derive(Default, Clone)]
pub struct Pool(Arc<Mutex<State>>);

pub enum Found {
    Http1(Connected),
    Http2(Shared),
}

impl Pool {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn take(&self, key: &PoolKey) -> Option<Found> {
        let mut state = self.lock();
        let now = Instant::now();
        if let Some(shared) = state.shared.get_mut(key) {
            if shared.sender.is_closed() {
                state.shared.remove(key);
            } else {
                shared.until = now + IDLE_LIMIT;
                return Some(Found::Http2(shared.clone()));
            }
        }
        let list = state.idle.get_mut(key)?;
        while let Some(idle) = list.pop() {
            if idle.until > now && idle.connection.tcp.is_quiet() {
                return Some(Found::Http1(idle.connection));
            }
        }
        state.idle.remove(key);
        None
    }

    /// `server_limit` comes from the `Keep-Alive` header of the response.
    pub fn put(&self, key: PoolKey, connection: Connected, server_limit: Option<u64>) {
        let hint = server_limit.map(|s| Duration::from_secs(s.saturating_sub(1)));
        let keep = hint.unwrap_or(IDLE_LIMIT).min(IDLE_LIMIT);
        if keep.is_zero() {
            return;
        }
        let until = Instant::now() + keep;
        self.lock()
            .idle
            .entry(key.clone())
            .or_default()
            .push(Idle { connection, until });
        self.sweep_after(key, keep);
    }

    pub fn share(
        &self,
        key: PoolKey,
        sender: Sender,
        ended: CancellationToken,
        info: Arc<ConnectionInfo>,
    ) {
        let until = Instant::now() + IDLE_LIMIT;
        self.lock().shared.insert(
            key.clone(),
            Shared {
                sender,
                ended,
                info,
                until,
            },
        );
        self.sweep_after(key, IDLE_LIMIT);
    }

    /// Called at the end of an HTTP/2 exchange: the idle time starts now.
    pub fn touch(&self, key: &PoolKey) {
        if let Some(shared) = self.lock().shared.get_mut(key) {
            shared.until = Instant::now() + IDLE_LIMIT;
            self.sweep_after(key.clone(), IDLE_LIMIT);
        }
    }

    /// A connection that holds back a response is not used by other requests: the held stream
    /// uses up their share of the HTTP/2 flow control window.
    pub fn retire(&self, id: u64) {
        self.lock().shared.retain(|_, s| s.info.id != id);
    }

    pub fn idle_count(&self) -> usize {
        let state = self.lock();
        state.idle.values().map(Vec::len).sum::<usize>() + state.shared.len()
    }

    /// Closes idle connections, so the application is silent when nobody uses it.
    fn sweep_after(&self, key: PoolKey, delay: Duration) {
        let state: Weak<Mutex<State>> = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            tokio::time::sleep(delay + Duration::from_millis(20)).await;
            let Some(state) = state.upgrade() else {
                return;
            };
            let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
            let now = Instant::now();
            if let Some(list) = state.idle.get_mut(&key) {
                list.retain(|idle| idle.until > now);
                if list.is_empty() {
                    state.idle.remove(&key);
                }
            }
            if state.shared.get(&key).is_some_and(|s| s.until <= now) {
                state.shared.remove(&key);
            }
        });
    }
}
