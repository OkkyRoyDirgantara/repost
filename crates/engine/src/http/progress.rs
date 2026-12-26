//! Shared state of one send: the running stage, and whether it was cancelled.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use crate::http::error::{EngineError, Result, Stage};

#[derive(Debug, Default)]
pub struct Progress {
    stage: AtomicU8,
    /// Set when an event stream starts: it has no time limit.
    endless: AtomicBool,
    sent_at: Mutex<Option<Instant>>,
}

impl Progress {
    pub fn stage(&self) -> Stage {
        const ALL: [Stage; 9] = [
            Stage::Prepare,
            Stage::ProxyLookup,
            Stage::Dns,
            Stage::Connect,
            Stage::ProxyHandshake,
            Stage::Tls,
            Stage::Send,
            Stage::Wait,
            Stage::Download,
        ];
        ALL[usize::from(self.stage.load(Ordering::SeqCst)).min(ALL.len() - 1)]
    }

    pub fn enter(&self, stage: Stage) {
        self.stage.store(stage as u8, Ordering::SeqCst);
    }

    /// The last step before the first byte leaves. The stage is stored first and the token is
    /// read after it. A caller that cancels first and reads the stage after it, and still sees
    /// an earlier stage, can therefore be sure that nothing is sent.
    pub fn enter_send(&self, cancel: &CancellationToken) -> Result<()> {
        *self.sent() = None;
        self.enter(Stage::Send);
        if cancel.is_cancelled() {
            return Err(EngineError::cancelled(Stage::Send));
        }
        Ok(())
    }

    fn sent(&self) -> std::sync::MutexGuard<'_, Option<Instant>> {
        self.sent_at.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The last byte of the request has left.
    pub fn request_sent(&self) {
        self.sent().get_or_insert_with(Instant::now);
        if self.stage() == Stage::Send {
            self.enter(Stage::Wait);
        }
    }

    pub fn sent_at(&self) -> Option<Instant> {
        *self.sent()
    }

    pub fn set_endless(&self) {
        self.endless.store(true, Ordering::SeqCst);
    }

    pub fn is_endless(&self) -> bool {
        self.endless.load(Ordering::SeqCst)
    }
}

/// Times of one exchange. Steps that did not run are zero, for example all connection steps of
/// a reused connection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Timings {
    pub dns: Duration,
    pub connect: Duration,
    pub proxy: Duration,
    pub tls: Duration,
    pub send: Duration,
    /// From the last request byte to the response head.
    pub wait: Duration,
    /// From the response head to the last body byte.
    pub download: Duration,
}

impl Timings {
    pub fn total(&self) -> Duration {
        self.dns + self.connect + self.proxy + self.tls + self.send + self.wait + self.download
    }
}
