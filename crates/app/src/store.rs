//! The way from the window to storage and back.
//!
//! - Calls: a part asks the [`api_store::StoreHandle`] (from [`Bridge::handle`]) and turns the
//!   answer into one of its own messages with [`ask`]. Nothing here blocks; the storage
//!   thread does the work.
//! - Events: [`Bridge::events`] is the subscription; every event arrives as
//!   `Message::Store`.
//! - Drafts: only `tabs` hands drafts over, through [`Bridge::put_draft`], and only for a tab
//!   that the store has opened and not closed yet.
//! - A dead storage thread: the handle starts it again with the next command and says so with
//!   `Restarted`; the tabs then send their unsaved content again. That command comes right
//!   after `Crashed`, so the content does not wait for the next key. When writing still fails,
//!   [`Bridge::trouble`] holds the reason and the window shows "Changes can't be saved right
//!   now".

use std::collections::HashSet;
use std::fmt;
use std::time::{Duration, Instant};

use api_core::error::AppError;
use api_store::{Draft, Reply, StoreError, StoreEvent, StoreHandle};
use iced::{Subscription, Task};

/// An event of the store as a message. Its debug output names the kind of event and the
/// ids, never a name that the user typed.
#[derive(Clone, PartialEq)]
pub struct Event(pub StoreEvent);

impl fmt::Debug for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            StoreEvent::Renamed { item, .. } => write!(f, "Renamed {{ item: {item:?}, .. }}"),
            StoreEvent::DraftFailed { tab_id, error } => {
                write!(
                    f,
                    "DraftFailed {{ tab_id: {tab_id:?}, code: {} }}",
                    error.code
                )
            }
            other => other.fmt(f),
        }
    }
}

/// What the top level has to do after an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reaction {
    Nothing,
    /// Storage runs again and has forgotten what was not on disk: the tabs send their
    /// unsaved content once more.
    ResendDrafts,
    /// Writing works again. What failed meanwhile, for example a new tab, is not tried again
    /// by the store.
    CatchUp,
    /// Storage has died. It starts again with the next command, so one has to be sent.
    Wake,
}

/// Storage that dies again within this time is not started again by the app alone; the next
/// change of the user tries it.
const CRASH_LOOP: Duration = Duration::from_secs(10);

pub struct Bridge {
    handle: StoreHandle,
    workspace: String,
    /// Tabs whose newest content could not be written.
    failed_drafts: HashSet<String>,
    /// Why changes cannot be saved right now.
    trouble: Option<AppError>,
    /// Content was handed over after the last flush was asked for.
    newer_than_flush: bool,
    /// When storage died last.
    crashed: Option<Instant>,
}

impl Bridge {
    pub fn new(handle: StoreHandle, workspace: impl Into<String>) -> Self {
        Self {
            handle,
            workspace: workspace.into(),
            failed_drafts: HashSet::new(),
            trouble: None,
            newer_than_flush: false,
            crashed: None,
        }
    }

    pub fn handle(&self) -> &StoreHandle {
        &self.handle
    }

    /// The workspace on the screen.
    pub fn workspace(&self) -> &str {
        &self.workspace
    }

    /// Another workspace is shown. What could not be written of the one before still waits
    /// in the store.
    pub(crate) fn keep_trouble_of(&mut self, before: Self) {
        self.failed_drafts = before.failed_drafts;
        self.trouble = before.trouble;
        self.newer_than_flush = before.newer_than_flush;
        self.crashed = before.crashed;
    }

    /// Everything the store reports without being asked.
    pub fn events(&self) -> Subscription<Event> {
        Subscription::run_with(self.handle.clone(), |handle| handle.events()).map(Event)
    }

    /// Set while "Changes can't be saved right now" has to be shown.
    pub fn trouble(&self) -> Option<&AppError> {
        self.trouble.as_ref()
    }

    /// Hands the newest content of a tab to the store, which writes it at most a second
    /// later. Only for a tab between a successful `open_tab` and its close; `tabs` sees to
    /// that.
    pub(crate) fn put_draft(&mut self, draft: Draft) {
        self.newer_than_flush = true;
        if let Err(error) = self.handle.put_draft(draft, Instant::now()) {
            self.trouble = Some(AppError::from(&error));
        }
    }

    /// Writes everything that was handed over until now.
    pub(crate) fn flush(&mut self) -> Reply<()> {
        self.newer_than_flush = false;
        self.handle.flush_drafts()
    }

    /// True if the last flush cannot have written everything: more came after it.
    pub(crate) fn needs_flush(&self) -> bool {
        self.newer_than_flush
    }

    pub fn on_event(&mut self, event: &StoreEvent) -> Reaction {
        match event {
            StoreEvent::DraftSaved { tab_id } => {
                self.failed_drafts.remove(tab_id);
                if self.failed_drafts.is_empty() && self.trouble.take().is_some() {
                    return Reaction::CatchUp;
                }
                Reaction::Nothing
            }
            StoreEvent::DraftFailed { tab_id, error } => {
                self.failed_drafts.insert(tab_id.clone());
                self.trouble = Some(error.clone());
                Reaction::Nothing
            }
            StoreEvent::Crashed => {
                let now = Instant::now();
                let before = self.crashed.replace(now);
                if before.is_some_and(|before| now.duration_since(before) < CRASH_LOOP) {
                    self.trouble = Some(AppError::from(StoreError::Stopped));
                    return Reaction::Nothing;
                }
                Reaction::Wake
            }
            StoreEvent::Restarted => Reaction::ResendDrafts,
            StoreEvent::Stopped => {
                self.trouble = Some(AppError::from(StoreError::Stopped));
                Reaction::Nothing
            }
            _ => Reaction::Nothing,
        }
    }

    /// A call failed. True if storage itself is in trouble, which belongs in the strip above
    /// the tab bar; false for an error of the one action, which belongs in a toast.
    pub fn note_failure(&mut self, error: &AppError) -> bool {
        let storage_itself = is_storage(error);
        if storage_itself {
            self.trouble = Some(error.clone());
        }
        storage_itself
    }

    /// Everything that waited was written when the user asked to try again: the strip
    /// goes away.
    pub fn works_again(&mut self) {
        self.failed_drafts.clear();
        self.trouble = None;
    }

    /// The tab is gone: a failed draft of it is no reason for the strip any more.
    pub(crate) fn forget_tab(&mut self, tab_id: &str) {
        if self.failed_drafts.remove(tab_id) && self.failed_drafts.is_empty() {
            self.trouble = None;
        }
    }
}

/// True for trouble of storage itself. The same call can work later.
pub fn is_storage(error: &AppError) -> bool {
    matches!(
        error.code.as_str(),
        "store.database" | "store.io" | "store.stopped" | "store.failed" | "store.timeout"
    )
}

/// Waits for the answer of a store call and makes a message of it.
pub fn ask<T, Msg>(
    reply: Reply<T>,
    done: impl FnOnce(Result<T, AppError>) -> Msg + Send + 'static,
) -> Task<Msg>
where
    T: Send + 'static,
    Msg: Send + 'static,
{
    Task::perform(reply, move |answer| done(answer.map_err(AppError::from)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event_text(event: StoreEvent) -> String {
        format!("{:?}", Event(event))
    }

    #[test]
    fn a_name_in_an_event_stays_out_of_debug_output() {
        let text = event_text(StoreEvent::Renamed {
            item: api_store::ItemId::Node("n1".into()),
            name: "payroll export".into(),
        });
        assert!(text.contains("n1"), "{text}");
        assert!(!text.contains("payroll"), "{text}");
        let text = event_text(StoreEvent::TreeChanged {
            collection_id: "c1".into(),
        });
        assert!(
            text.contains("TreeChanged") && text.contains("c1"),
            "{text}"
        );
    }
}
