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
use std::hash::{Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rusqlite::Connection;

use crate::drafts::{self, Draft, DraftTimer};
use crate::events::{Hub, StoreEvent, StoreEvents};
use crate::reply::{self, Answer, Reply};
use crate::secrets::keeper::{KeeperHome, KeeperOnDuty};
use crate::secrets::key_thread::Desk;
use crate::{Result, StoreError, db};

type Job = Box<dyn FnOnce(&mut Store) + Send>;

enum Command {
    Draft(Draft, Instant),
    Run {
        job: Job,
        drafts_first: bool,
    },
    Flush(Answer<()>),
    Stop(Answer<()>),
    /// Ends the thread as a crash would: nothing is written, nobody is told.
    Die,
}

/// The drafts that are not on disk yet, by their tab.
pub(crate) type PendingDrafts = HashMap<String, (Draft, DraftTimer)>;

/// What a command can use: the database and the drafts that are not in it yet.
/// Both together, so that saving an item and dropping its draft is one step.
pub struct Store {
    pub conn: Connection,
    pub(crate) pending: PendingDrafts,
    /// Seals what is written and opens what is sent.
    pub(crate) keeper: KeeperOnDuty,
    outbox: Vec<StoreEvent>,
    hub: Hub,
    dir: PathBuf,
}

impl Store {
    /// The draft is saved into its item, or thrown away by the user.
    pub fn forget_draft(&mut self, tab_id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM draft WHERE tab_id = ?1", [tab_id])?;
        self.pending.remove(tab_id);
        Ok(())
    }

    /// The newest draft of a tab: the one still waiting in memory, else the stored one. Its
    /// secrets are markers in both cases.
    pub fn newest_draft(&mut self, tab_id: &str) -> Result<Option<Draft>> {
        let draft = match self.pending.get(tab_id) {
            Some((draft, _)) => Some(draft.clone()),
            None => drafts::load(&self.conn, tab_id)?,
        };
        Ok(draft.map(|mut draft| {
            draft.doc = self.keeper.hide(&self.conn, draft.doc, Some(tab_id));
            draft
        }))
    }

    /// Tell the UI. Sent when the command has ended well, dropped when it failed.
    pub fn emit(&mut self, event: StoreEvent) {
        if !self.outbox.contains(&event) {
            self.outbox.push(event);
        }
    }

    /// The events of a command are out before its answer, so whoever gets the answer can
    /// rely on them being in the queue.
    fn send_events(&mut self, ended_well: bool) {
        self.settle_secrets();
        for event in self.outbox.drain(..) {
            if ended_well {
                self.hub.emit(event);
            }
        }
    }

    /// Writes secrets that waited for the key, and tells the UI when their state is new. What
    /// cannot be written stays in memory until the next command.
    fn settle_secrets(&mut self) {
        let _ = self.keeper.write_waiting(&mut self.conn);
        if let Some(status) = self.keeper.news() {
            self.hub.emit(StoreEvent::SecretsChanged(status));
        }
    }

    /// The data folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

/// What the handles own together. It goes with the last of them, also when a thread that only
/// has a [`WeakStore`] is using the inside at that moment.
struct Shared(Arc<Inner>);

impl std::ops::Deref for Shared {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.0
    }
}

struct Inner {
    /// Tells two stores of one process apart.
    id: u64,
    dir: PathBuf,
    worker: Mutex<Running>,
    hub: Hub,
    /// Set by [`StoreHandle::shutdown`]: after that the thread is not started again.
    stopped: AtomicBool,
    keeper: KeeperHome,
    desk: Desk,
}

struct Running {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Shared {
    /// The last handle is gone. The thread writes the waiting drafts and ends, and the drop
    /// waits for that: a process that ends right afterwards must not cut the write short.
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        let thread = {
            let mut worker = self.worker();
            // The thread ends when the sending side of its channel is gone.
            let (closed, _) = mpsc::channel();
            drop(std::mem::replace(&mut worker.commands, closed));
            worker.thread.take()
        };
        let Some(thread) = thread else {
            return;
        };
        // A command may have held the last handle; the thread cannot wait for itself.
        if thread.thread().id() != std::thread::current().id() {
            let _ = thread.join();
        }
    }
}

/// Cheap to clone. When the last handle is dropped, the thread writes all drafts and ends,
/// and the drop waits for it. [`StoreHandle::shutdown`] does the same and also says whether
/// every draft could be written.
///
/// Two handles are equal when they belong to the same store, so a handle can be the
/// identity of an event subscription.
#[derive(Clone)]
pub struct StoreHandle {
    shared: Arc<Shared>,
    drafts_first: bool,
}

impl PartialEq for StoreHandle {
    fn eq(&self, other: &Self) -> bool {
        self.shared.id == other.shared.id
    }
}

impl Eq for StoreHandle {}

impl Hash for StoreHandle {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.shared.id.hash(state);
    }
}

impl std::fmt::Debug for StoreHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StoreHandle({})", self.shared.id)
    }
}

/// Start the storage thread on an open database. `dir` is the data folder it lives in.
pub fn spawn(conn: Connection, dir: &Path) -> std::io::Result<StoreHandle> {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let hub = Hub::default();
    let keeper = KeeperHome::default();
    let worker = start_worker(conn, dir, hub.clone(), &keeper)?;
    Ok(StoreHandle {
        shared: Arc::new(Shared(Arc::new(Inner {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            dir: dir.to_owned(),
            worker: Mutex::new(worker),
            hub,
            stopped: AtomicBool::new(false),
            keeper,
            desk: Desk::default(),
        }))),
        drafts_first: false,
    })
}

fn start_worker(
    conn: Connection,
    dir: &Path,
    hub: Hub,
    keeper: &KeeperHome,
) -> std::io::Result<Running> {
    let (commands, inbox) = mpsc::channel();
    let dir = dir.to_owned();
    let keeper = keeper.send_out();
    let thread = std::thread::Builder::new()
        .name("storage".into())
        .spawn(move || {
            let mut worker = Worker {
                store: Store {
                    conn,
                    pending: HashMap::new(),
                    keeper,
                    outbox: Vec::new(),
                    hub: hub.clone(),
                    dir,
                },
                hub: hub.clone(),
            };
            let end = catch_unwind(AssertUnwindSafe(|| worker.run(&inbox)));
            if !matches!(end, Ok(End::Orderly)) {
                drop(worker);
                // First the channel: a command that is sent because of the event has to find
                // it closed.
                drop(inbox);
                hub.emit(StoreEvent::Crashed);
            }
        })?;
    Ok(Running {
        commands,
        thread: Some(thread),
    })
}

impl StoreHandle {
    /// Hand over the newest content of a tab. `changed_at` is when the user typed it, so
    /// that time spent in the queue counts. The tab must have been opened before.
    pub fn put_draft(&self, draft: Draft, changed_at: Instant) -> Result<()> {
        self.shared.send(Command::Draft(draft, changed_at))
    }

    /// For imports, permanent deletion and other work that may take longer than
    /// a moment: all waiting drafts are written before the job starts.
    /// `store.after_drafts().call(...)`
    pub fn after_drafts(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            drafts_first: true,
        }
    }

    /// Run `job` on the thread and give its result to `reply`, also there.
    pub fn run<T, J, R>(&self, job: J, reply: R) -> Result<()>
    where
        T: 'static,
        J: FnOnce(&mut Store) -> Result<T> + Send + 'static,
        R: FnOnce(Result<T>) + Send + 'static,
    {
        self.shared.run(self.drafts_first, job, reply)
    }

    /// Run `job` on the thread. The answer is a future, for an iced `Task`.
    pub fn call<T, J>(&self, job: J) -> Reply<T>
    where
        T: Send + 'static,
        J: FnOnce(&mut Store) -> Result<T> + Send + 'static,
    {
        self.shared.call(self.drafts_first, job)
    }

    /// Like [`call`](Self::call), but wait. Never use this on the UI thread.
    pub fn wait<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Store) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.call(job).wait()
    }

    /// Write all drafts now. For Quit: answers [`StoreError::DraftsNotSaved`] when a draft
    /// could not be written, and then the app must keep running.
    pub fn flush_drafts(&self) -> Reply<()> {
        let (answer, reply) = reply::channel();
        match self.shared.send(Command::Flush(answer)) {
            Ok(()) => reply,
            Err(error) => Reply::ready(Err(error)),
        }
    }

    /// [`flush_drafts`](Self::flush_drafts), blocking for at most `limit`.
    pub fn flush(&self, limit: Duration) -> Result<()> {
        self.flush_drafts().wait_timeout(limit)
    }

    /// Everything that happens from now on.
    pub fn events(&self) -> StoreEvents {
        self.shared.hub.subscribe()
    }

    /// Write all drafts, end the thread and wait until the database is closed. Blocks; the
    /// answer says whether every draft was written. Other handles answer `Stopped` afterwards.
    pub fn shutdown(&self) -> Result<()> {
        self.shared.stopped.store(true, Ordering::SeqCst);
        let (answer, reply) = reply::channel();
        let thread = {
            let mut worker = self.shared.worker();
            if worker.commands.send(Command::Stop(answer)).is_err() {
                return Err(StoreError::Stopped);
            }
            worker.thread.take()
        };
        let result = reply.wait();
        if let Some(thread) = thread {
            let _ = thread.join();
        }
        result
    }

    /// Storage does not answer any more: the drop of the last handle does not wait for the
    /// thread. It goes on if the disk comes back, and it ends with the process.
    pub fn abandon(&self) {
        self.shared.worker().thread = None;
    }

    /// For tests of the restart: ends the thread as if it had crashed.
    #[doc(hidden)]
    pub fn end_thread_like_a_crash(&self) {
        let thread = {
            let mut worker = self.shared.worker();
            let _ = worker.commands.send(Command::Die);
            worker.thread.take()
        };
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }

    /// The data folder.
    pub(crate) fn dir(&self) -> &Path {
        &self.shared.dir
    }

    pub(crate) fn desk(&self) -> &Desk {
        &self.shared.desk
    }

    pub(crate) fn downgrade(&self) -> WeakStore {
        WeakStore(Arc::downgrade(&self.shared.0))
    }
}

/// For a thread that may have to wait for a long time: storage can end without it. Commands
/// answer `Stopped` after that.
pub(crate) struct WeakStore(Weak<Inner>);

impl WeakStore {
    pub(crate) fn call<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Store) -> Result<T> + Send + 'static,
    ) -> Reply<T> {
        self.send(false, job)
    }

    pub(crate) fn call_after_drafts<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Store) -> Result<T> + Send + 'static,
    ) -> Reply<T> {
        self.send(true, job)
    }

    fn send<T: Send + 'static>(
        &self,
        drafts_first: bool,
        job: impl FnOnce(&mut Store) -> Result<T> + Send + 'static,
    ) -> Reply<T> {
        match self.0.upgrade() {
            Some(inner) => inner.call(drafts_first, job),
            None => Reply::ready(Err(StoreError::Stopped)),
        }
    }
}

impl Inner {
    fn run<T, J, R>(&self, drafts_first: bool, job: J, reply: R) -> Result<()>
    where
        T: 'static,
        J: FnOnce(&mut Store) -> Result<T> + Send + 'static,
        R: FnOnce(Result<T>) + Send + 'static,
    {
        let job: Job = Box::new(move |store| {
            let result = catch_unwind(AssertUnwindSafe(|| job(store)));
            // A panic or an early return may have left a transaction open.
            if !store.conn.is_autocommit() {
                let _ = store.conn.execute_batch("ROLLBACK");
            }
            let result = result.unwrap_or(Err(StoreError::Panicked));
            store.send_events(result.is_ok());
            reply(result);
        });
        self.send(Command::Run { job, drafts_first })
    }

    fn call<T, J>(&self, drafts_first: bool, job: J) -> Reply<T>
    where
        T: Send + 'static,
        J: FnOnce(&mut Store) -> Result<T> + Send + 'static,
    {
        let (answer, reply) = reply::channel();
        match self.run(drafts_first, job, move |result| answer.send(result)) {
            Ok(()) => reply,
            Err(error) => Reply::ready(Err(error)),
        }
    }

    fn worker(&self) -> MutexGuard<'_, Running> {
        self.worker.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// When the thread has ended on its own, it is started again once and the command is
    /// handed to the new one (architecture section 5.1, rule 8). An error means that this
    /// did not work either: the UI then shows that changes can't be saved.
    fn send(&self, command: Command) -> Result<()> {
        let mut worker = self.worker();
        let Err(mpsc::SendError(command)) = worker.commands.send(command) else {
            return Ok(());
        };
        if self.stopped.load(Ordering::SeqCst) {
            return Err(StoreError::Stopped);
        }
        let conn = db::open(&self.dir)?;
        *worker = start_worker(conn, &self.dir, self.hub.clone(), &self.keeper)?;
        self.hub.emit(StoreEvent::Restarted);
        worker
            .commands
            .send(command)
            .map_err(|_| StoreError::Stopped)
    }
}

struct Worker {
    store: Store,
    hub: Hub,
}

/// Why the loop of the thread is over.
enum End {
    /// Everything was written, or its failure was reported.
    Orderly,
    /// See [`StoreHandle::end_thread_like_a_crash`].
    Died,
}

impl Worker {
    fn run(&mut self, inbox: &Receiver<Command>) -> End {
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
                Ok(Command::Flush(answer)) => answer.send(self.write_all_drafts()),
                Err(RecvTimeoutError::Timeout) => {}
                Ok(Command::Stop(answer)) => {
                    let written = self.write_all_drafts();
                    self.end();
                    answer.send(written);
                    return End::Orderly;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.write_drafts(None);
                    self.end();
                    return End::Orderly;
                }
                Ok(Command::Die) => return End::Died,
            }
        }
    }

    fn end(&self) {
        self.hub.emit(StoreEvent::Stopped);
        self.hub.close();
    }

    fn write_all_drafts(&mut self) -> Result<()> {
        match self.write_drafts(None) {
            0 => Ok(()),
            failed => Err(StoreError::DraftsNotSaved(failed)),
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
        let Store {
            conn,
            pending,
            keeper,
            ..
        } = &mut self.store;
        let hub = &self.hub;
        let is_due = |timer: &DraftTimer| now.is_none_or(|now| timer.due() <= now);
        let due: Vec<&Draft> = pending
            .values()
            .filter(|(_, t)| is_due(t))
            .map(|(d, _)| d)
            .collect();
        // Several together need one disk flush instead of one each. When that
        // fails, each is tried alone, so one bad draft does not stop the rest.
        let together = due.len() > 1 && drafts::write_all(conn, keeper, &due).is_ok();
        pending.retain(|tab_id, (draft, timer)| {
            if !is_due(timer) {
                return true;
            }
            let tab_id = tab_id.clone();
            match if together {
                Ok(())
            } else {
                drafts::write_all(conn, keeper, &[draft])
            } {
                Ok(()) => {
                    hub.emit(StoreEvent::DraftSaved { tab_id });
                    false
                }
                Err(error) => {
                    timer.retry(Instant::now());
                    failed += 1;
                    hub.emit(StoreEvent::DraftFailed {
                        tab_id,
                        error: (&error).into(),
                    });
                    true
                }
            }
        });
        self.store.settle_secrets();
        failed
    }
}
