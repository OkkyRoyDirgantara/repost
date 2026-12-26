//! The answer of the storage thread to one command.
//!
//! A [`Reply`] is a future without a runtime behind it: the storage thread wakes whoever
//! waits. So it works in an iced `Task`, and tests can simply block on it.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use crate::{Result, StoreError};

struct Slot<T> {
    state: Mutex<State<T>>,
    filled: Condvar,
}

struct State<T> {
    answer: Option<Result<T>>,
    waker: Option<Waker>,
    /// The command was dropped without an answer: the thread has ended.
    abandoned: bool,
}

impl<T> Slot<T> {
    fn lock(&self) -> MutexGuard<'_, State<T>> {
        // Nothing here can panic while the lock is held, so the state is always whole.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Resolves to what the command returned, or to [`StoreError::Stopped`] when the storage
/// thread ended before it ran.
#[must_use = "a reply does nothing unless it is awaited or waited for"]
pub struct Reply<T> {
    slot: Arc<Slot<T>>,
}

/// The sending half. Dropping it without an answer ends the wait with `Stopped`.
pub(crate) struct Answer<T> {
    slot: Arc<Slot<T>>,
}

pub(crate) fn channel<T>() -> (Answer<T>, Reply<T>) {
    let slot = Arc::new(Slot {
        state: Mutex::new(State {
            answer: None,
            waker: None,
            abandoned: false,
        }),
        filled: Condvar::new(),
    });
    (Answer { slot: slot.clone() }, Reply { slot })
}

impl<T> Answer<T> {
    pub(crate) fn send(self, answer: Result<T>) {
        let waker = {
            let mut state = self.slot.lock();
            state.answer = Some(answer);
            state.waker.take()
        };
        self.slot.filled.notify_all();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl<T> Drop for Answer<T> {
    fn drop(&mut self) {
        let waker = {
            let mut state = self.slot.lock();
            state.abandoned = true;
            state.waker.take()
        };
        self.slot.filled.notify_all();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl<T> Reply<T> {
    /// An answer that is known already.
    pub fn ready(answer: Result<T>) -> Self {
        let (sender, reply) = channel();
        sender.send(answer);
        reply
    }

    /// Block until the answer is there. Never call this on the UI thread.
    pub fn wait(self) -> Result<T> {
        let mut state = self.slot.lock();
        loop {
            if let Some(answer) = state.answer.take() {
                return answer;
            }
            if state.abandoned {
                return Err(StoreError::Stopped);
            }
            state = self
                .slot
                .filled
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Like [`wait`](Self::wait), but give up with [`StoreError::Timeout`] after `limit`.
    /// The command itself still runs.
    pub fn wait_timeout(self, limit: Duration) -> Result<T> {
        let end = Instant::now() + limit;
        let mut state = self.slot.lock();
        loop {
            if let Some(answer) = state.answer.take() {
                return answer;
            }
            if state.abandoned {
                return Err(StoreError::Stopped);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(StoreError::Timeout);
            }
            state = self
                .slot
                .filled
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

impl<T> Future for Reply<T> {
    type Output = Result<T>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self.slot.lock();
        if let Some(answer) = state.answer.take() {
            return Poll::Ready(answer);
        }
        if state.abandoned {
            return Poll::Ready(Err(StoreError::Stopped));
        }
        state.waker = Some(context.waker().clone());
        Poll::Pending
    }
}
