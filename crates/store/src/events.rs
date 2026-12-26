//! What the UI hears from storage without asking.

use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use api_core::error::AppError;
use api_core::settings::Key;

use crate::secrets::SecretsStatus;
use crate::variables::VariableOwner;

/// Something that can be renamed, deleted and brought back.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ItemId {
    Collection(String),
    /// A folder or a request.
    Node(String),
    /// A saved response.
    Example(String),
    /// The globals are none: they can't be renamed or deleted.
    Environment(String),
}

impl ItemId {
    pub fn id(&self) -> &str {
        match self {
            Self::Collection(id) | Self::Node(id) | Self::Example(id) | Self::Environment(id) => id,
        }
    }
}

/// Every subscriber gets every event, also the one whose command caused it. Events of a
/// command are sent after it was committed, and not at all when it failed.
#[derive(Clone, Debug, PartialEq)]
pub enum StoreEvent {
    /// The newest text of the tab is on disk.
    DraftSaved {
        tab_id: String,
    },
    /// The draft stays in memory and is tried again.
    DraftFailed {
        tab_id: String,
        error: AppError,
    },
    /// Workspaces were added, renamed or deleted.
    WorkspacesChanged,
    /// Collections of the workspace were added, removed, renamed or put in another order.
    CollectionsChanged {
        workspace_id: String,
    },
    /// Folders, requests or saved responses of the collection were added, removed, renamed or
    /// moved.
    TreeChanged {
        collection_id: String,
    },
    /// Environments of the workspace were added, removed, renamed or got another color, or
    /// another one is active.
    EnvironmentsChanged {
        workspace_id: String,
    },
    /// Variables were added, removed or changed. `list` has them.
    VariablesChanged {
        owner: VariableOwner,
    },
    Renamed {
        item: ItemId,
        name: String,
    },
    /// New content was saved. Tabs that loaded an older `rev` are now in conflict.
    Saved {
        item: ItemId,
        rev: i64,
    },
    Deleted {
        item: ItemId,
    },
    Restored {
        item: ItemId,
    },
    /// Tabs were opened, closed, moved or changed by a command.
    TabsChanged {
        workspace_id: String,
    },
    SettingsChanged {
        keys: Vec<Key>,
    },
    /// Secrets can be read and stored now, or cannot any more, or some are only in memory.
    SecretsChanged(SecretsStatus),
    /// Entries were added to or removed from the history of the workspace.
    HistoryChanged {
        workspace_id: String,
    },
    CookiesChanged {
        workspace_id: String,
    },
    /// OAuth 2.0 tokens of the workspace were added, renewed or removed.
    TokensChanged {
        workspace_id: String,
    },
    /// The storage thread has ended on its own, and what was not on disk yet is gone from its
    /// memory. The next command starts it again: send one, for example a flush.
    Crashed,
    /// The storage thread had ended and runs again. Drafts that were not on disk yet are
    /// gone from its memory: send the newest text of every unsaved tab again.
    Restarted,
    /// Storage has ended for good. Nothing can be saved any more.
    Stopped,
}

struct Queue {
    state: Mutex<QueueState>,
    arrived: Condvar,
}

struct QueueState {
    events: VecDeque<StoreEvent>,
    waker: Option<Waker>,
    closed: bool,
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, QueueState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wake(&self, waker: Option<Waker>) {
        self.arrived.notify_all();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

/// Hands every event to every subscriber that is still listening.
#[derive(Clone, Default)]
pub(crate) struct Hub {
    state: Arc<Mutex<HubState>>,
}

#[derive(Default)]
struct HubState {
    queues: Vec<Weak<Queue>>,
    /// Storage has ended for good: whoever subscribes now gets a stream that has ended.
    closed: bool,
}

impl Hub {
    fn state(&self) -> MutexGuard<'_, HubState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn subscribe(&self) -> StoreEvents {
        let mut hub = self.state();
        let queue = Arc::new(Queue {
            state: Mutex::new(QueueState {
                events: VecDeque::new(),
                waker: None,
                closed: hub.closed,
            }),
            arrived: Condvar::new(),
        });
        if !hub.closed {
            hub.queues.push(Arc::downgrade(&queue));
        }
        StoreEvents { queue }
    }

    pub(crate) fn emit(&self, event: StoreEvent) {
        let mut hub = self.state();
        // Subscribers that were dropped are forgotten here.
        hub.queues.retain(|queue| match queue.upgrade() {
            Some(queue) => {
                let waker = {
                    let mut state = queue.lock();
                    state.events.push_back(event.clone());
                    state.waker.take()
                };
                queue.wake(waker);
                true
            }
            None => false,
        });
    }

    /// No more events will come: streams end after what they still hold.
    pub(crate) fn close(&self) {
        let queues = {
            let mut hub = self.state();
            hub.closed = true;
            std::mem::take(&mut hub.queues)
        };
        for queue in queues.iter().filter_map(Weak::upgrade) {
            let waker = {
                let mut state = queue.lock();
                state.closed = true;
                state.waker.take()
            };
            queue.wake(waker);
        }
    }
}

/// The events from the moment of subscribing on. A stream for the UI
/// (`Subscription::run_with(store, |store| store.events())`), with blocking calls for tests
/// and tools. It ends when storage has stopped.
pub struct StoreEvents {
    queue: Arc<Queue>,
}

impl StoreEvents {
    /// The next event, if one is waiting.
    pub fn try_next(&self) -> Option<StoreEvent> {
        self.queue.lock().events.pop_front()
    }

    /// Block for at most `limit`. `None` when nothing came, or when storage has stopped.
    pub fn next_timeout(&self, limit: Duration) -> Option<StoreEvent> {
        let end = Instant::now() + limit;
        let mut state = self.queue.lock();
        loop {
            if let Some(event) = state.events.pop_front() {
                return Some(event);
            }
            let left = end.saturating_duration_since(Instant::now());
            if state.closed || left.is_zero() {
                return None;
            }
            state = self
                .queue
                .arrived
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Block until an event comes that `wanted` accepts, and return it. Others are dropped.
    pub fn wait_for(
        &self,
        limit: Duration,
        mut wanted: impl FnMut(&StoreEvent) -> bool,
    ) -> Option<StoreEvent> {
        let end = Instant::now() + limit;
        loop {
            let event = self.next_timeout(end.saturating_duration_since(Instant::now()))?;
            if wanted(&event) {
                return Some(event);
            }
        }
    }
}

impl futures_core::Stream for StoreEvents {
    type Item = StoreEvent;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<StoreEvent>> {
        let mut state = self.queue.lock();
        if let Some(event) = state.events.pop_front() {
            return Poll::Ready(Some(event));
        }
        if state.closed {
            return Poll::Ready(None);
        }
        state.waker = Some(context.waker().clone());
        Poll::Pending
    }
}
