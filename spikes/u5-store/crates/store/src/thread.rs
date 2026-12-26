//! The `storage` thread: the only owner of the database connection.
//!
//! Commands are closures that run on the thread, so there is no message enum
//! to keep in step. Drafts are special: they are kept here until due, and due
//! drafts are written before the next command starts.
//!
//! No draft can be written while a command runs. So long commands go through
//! [`StoreHandle::after_drafts`]; otherwise a crash could cost the second that
//! a draft may wait plus the whole length of the command.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rusqlite::Connection;

use crate::drafts::{self, Draft, DraftTimer};
use crate::{Result, StoreError};

type Job = Box<dyn FnOnce(&mut Store) + Send>;

enum Command {
    Draft(Draft, Instant),
    Run { job: Job, drafts_first: bool },
    Flush(Sender<Result<()>>),
    Stop,
}

/// What a command can use: the database and the drafts that are not in it yet.
/// Both together, so that saving an item and dropping its draft is one step.
pub struct Store {
    pub conn: Connection,
    pending: HashMap<String, (Draft, DraftTimer)>,
}

impl Store {
    /// The draft is saved into its item, or thrown away by the user.
    pub fn forget_draft(&mut self, tab_id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM draft WHERE tab_id = ?1", [tab_id])?;
        self.pending.remove(tab_id);
        Ok(())
    }
}

/// Things the UI should hear about without asking.
#[derive(Debug)]
pub enum Event {
    DraftSaved {
        tab_id: String,
    },
    /// The draft stays in memory and is tried again.
    DraftFailed {
        tab_id: String,
        error: StoreError,
    },
}

/// Cheap to clone. The thread writes all drafts and ends when the last handle
/// is gone, or on [`StoreHandle::stop`].
#[derive(Clone)]
pub struct StoreHandle {
    commands: Sender<Command>,
    drafts_first: bool,
}

pub fn spawn(
    conn: Connection,
    events: impl Fn(Event) + Send + 'static,
) -> std::io::Result<(StoreHandle, JoinHandle<()>)> {
    let (commands, inbox) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("storage".into())
        .spawn(move || {
            Worker {
                store: Store {
                    conn,
                    pending: HashMap::new(),
                },
                events: Box::new(events),
            }
            .run(&inbox);
        })?;
    Ok((
        StoreHandle {
            commands,
            drafts_first: false,
        },
        thread,
    ))
}

impl StoreHandle {
    /// Hand over the newest text of a tab. `changed_at` is when the user typed
    /// it, so that time spent in the queue counts.
    pub fn put_draft(&self, draft: Draft, changed_at: Instant) -> Result<()> {
        self.send(Command::Draft(draft, changed_at))
    }

    /// For imports, permanent deletion and other work that may take longer than
    /// a moment: all waiting drafts are written before the job starts.
    /// `store.after_drafts().run(...)`
    pub fn after_drafts(&self) -> Self {
        Self {
            commands: self.commands.clone(),
            drafts_first: true,
        }
    }

    /// Run `job` on the thread and give its result to `reply`, also there.
    /// The UI passes a `reply` that sends a message to itself.
    pub fn run<T, J, R>(&self, job: J, reply: R) -> Result<()>
    where
        T: 'static,
        J: FnOnce(&mut Store) -> Result<T> + Send + 'static,
        R: FnOnce(Result<T>) + Send + 'static,
    {
        let job: Job = Box::new(move |store| {
            let result = catch_unwind(AssertUnwindSafe(|| job(store)));
            // A panic may have left a transaction open.
            if !store.conn.is_autocommit() {
                let _ = store.conn.execute_batch("ROLLBACK");
            }
            reply(result.unwrap_or(Err(StoreError::Panicked)));
        });
        self.send(Command::Run {
            job,
            drafts_first: self.drafts_first,
        })
    }

    /// Like [`run`](Self::run), but wait. Never call this from the UI thread.
    pub fn wait<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Store) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (reply, answer) = mpsc::channel();
        self.run(job, move |result| {
            let _ = reply.send(result);
        })?;
        answer.recv().map_err(|_| StoreError::Stopped)?
    }

    /// Write all drafts now. For Quit: fails when a draft could not be saved.
    pub fn flush(&self, limit: Duration) -> Result<()> {
        let (reply, answer) = mpsc::channel();
        self.send(Command::Flush(reply))?;
        answer
            .recv_timeout(limit)
            .map_err(|_| StoreError::Stopped)?
    }

    pub fn stop(&self) {
        let _ = self.commands.send(Command::Stop);
    }

    fn send(&self, command: Command) -> Result<()> {
        self.commands.send(command).map_err(|_| StoreError::Stopped)
    }
}

struct Worker {
    store: Store,
    events: Box<dyn Fn(Event)>,
}

impl Worker {
    fn run(&mut self, inbox: &Receiver<Command>) {
        loop {
            self.write_drafts(Some(Instant::now()));
            let next_due = self
                .store
                .pending
                .values()
                .map(|(_, timer)| timer.due())
                .min();
            let command = match next_due {
                Some(due) => inbox.recv_timeout(due.saturating_duration_since(Instant::now())),
                None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match command {
                Ok(Command::Draft(draft, at)) => self.remember(draft, at),
                Ok(Command::Run { job, drafts_first }) => {
                    if drafts_first {
                        // What fails here stays in memory and is tried again.
                        self.write_drafts(None);
                    }
                    job(&mut self.store);
                }
                Ok(Command::Flush(reply)) => {
                    let _ = reply.send(match self.write_drafts(None) {
                        0 => Ok(()),
                        failed => Err(StoreError::DraftsNotSaved(failed)),
                    });
                }
                Err(RecvTimeoutError::Timeout) => {}
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => {
                    self.write_drafts(None);
                    return;
                }
            }
        }
    }

    fn remember(&mut self, draft: Draft, at: Instant) {
        match self.store.pending.get_mut(&draft.tab_id) {
            Some((waiting, timer)) => {
                *waiting = draft;
                timer.changed(at);
            }
            None => {
                self.store
                    .pending
                    .insert(draft.tab_id.clone(), (draft, DraftTimer::started(at)));
            }
        }
    }

    /// Write drafts that are due at `now`, or all of them. Returns how many
    /// failed; those stay in memory and are tried again.
    fn write_drafts(&mut self, now: Option<Instant>) -> usize {
        let mut failed = 0;
        let Store { conn, pending } = &mut self.store;
        let events = &self.events;
        let is_due = |timer: &DraftTimer| now.is_none_or(|now| timer.due() <= now);
        let due: Vec<&Draft> = pending
            .values()
            .filter(|(_, t)| is_due(t))
            .map(|(d, _)| d)
            .collect();
        // Several together need one disk flush instead of one each. When that
        // fails, each is tried alone, so one bad draft does not stop the rest.
        let together = due.len() > 1 && drafts::write_all(conn, &due).is_ok();
        pending.retain(|tab_id, (draft, timer)| {
            if !is_due(timer) {
                return true;
            }
            let tab_id = tab_id.clone();
            match if together {
                Ok(())
            } else {
                drafts::write(conn, draft)
            } {
                Ok(()) => {
                    events(Event::DraftSaved { tab_id });
                    false
                }
                Err(error) => {
                    timer.retry(Instant::now());
                    failed += 1;
                    events(Event::DraftFailed { tab_id, error });
                    true
                }
            }
        });
        failed
    }
}
