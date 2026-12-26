//! Stand-in for the Store thread: writes the newest draft 500 ms after the last change, or 1 s
//! after the first unsaved one (NFR-04), and at once when asked to flush.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

const QUIET: Duration = Duration::from_millis(500);
const LONGEST: Duration = Duration::from_secs(1);

type Ack = Box<dyn FnOnce(io::Result<()>) + Send>;

enum Job {
    Put(String),
    Flush(Ack),
}

#[derive(Clone)]
pub struct DraftStore {
    jobs: Sender<Job>,
}

impl DraftStore {
    pub fn start(path: PathBuf) -> io::Result<Self> {
        let (jobs, inbox) = mpsc::channel();
        thread::Builder::new()
            .name("drafts".into())
            .spawn(move || {
                // Newest text, time of the first unsaved change, time of the last one.
                let mut dirty: Option<(String, Instant, Instant)> = None;
                loop {
                    let wait = match &dirty {
                        Some((_, first, last)) => (*last + QUIET)
                            .min(*first + LONGEST)
                            .saturating_duration_since(Instant::now()),
                        None => Duration::from_secs(3600),
                    };
                    match inbox.recv_timeout(wait) {
                        Ok(Job::Put(text)) => {
                            let now = Instant::now();
                            let first = dirty.as_ref().map_or(now, |(_, first, _)| *first);
                            dirty = Some((text, first, now));
                        }
                        Ok(Job::Flush(ack)) => {
                            let result = match &dirty {
                                Some((text, ..)) => write_atomic(&path, text),
                                None => Ok(()),
                            };
                            if result.is_ok() {
                                dirty = None;
                            }
                            ack(result);
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            if let Some((text, ..)) = &dirty
                                && write_atomic(&path, text).is_ok()
                            {
                                dirty = None;
                            } else if let Some((_, first, last)) = &mut dirty {
                                // Disk trouble: try again later instead of spinning.
                                (*first, *last) = (Instant::now(), Instant::now());
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => {
                            if let Some((text, ..)) = &dirty {
                                let _ = write_atomic(&path, text);
                            }
                            return;
                        }
                    }
                }
            })?;
        Ok(Self { jobs })
    }

    pub fn put(&self, text: String) {
        let _ = self.jobs.send(Job::Put(text));
    }

    /// `ack` runs on the store thread. If the thread is gone, the ack still runs, with an error.
    pub fn flush(&self, ack: impl FnOnce(io::Result<()>) + Send + 'static) {
        if let Err(mpsc::SendError(Job::Flush(ack))) = self.jobs.send(Job::Flush(Box::new(ack))) {
            ack(Err(io::Error::other("the store thread is not running")));
        }
    }
}

fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut file = File::create(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(&tmp, path)
}
