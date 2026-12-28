//! Starting `script-host` or `web-host`: a process with nothing but its three pipes, locked by
//! the operating system before it reads anything from outside (architecture sections 5.2 and 7.3).

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[cfg(any(target_os = "macos", windows))]
mod canary;
mod errors;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)] // A question to the system that the standard library does not have.
mod kernel;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)] // posix_spawn: the standard library leaves other files open in the child.
mod spawn;
#[cfg(not(any(target_os = "macos", windows)))]
#[path = "unsupported.rs"]
mod spawn;
#[cfg(windows)]
#[allow(unsafe_code)] // The standard library starts no process in a container.
mod windows;
#[cfg(windows)]
use windows::{kernel, spawn};

pub use errors::ErrorOutput;
pub use spawn::Helper;

#[derive(Debug)]
pub enum StartError {
    /// The program is missing, could not be started, or did not answer in time.
    Io(io::Error),
    /// The process could not prove its lock, so it refused to work. The text says which part.
    NotLocked(String),
    /// Scripts are not released on this system (architecture section 7.3).
    NotOnThisSystem,
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "The script process could not start: {error}"),
            Self::NotLocked(reason) => {
                write!(f, "The script process could not be isolated: {reason}")
            }
            Self::NotOnThisSystem => f.write_str("Scripts can't run on this system yet"),
        }
    }
}

impl std::error::Error for StartError {}

impl From<io::Error> for StartError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// How long somebody waits for a frame.
#[derive(Clone, Copy)]
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))] // Only what starts a process waits.
pub(crate) struct Patience<'a> {
    pub until: Instant,
    /// True when nobody wants the frame any more.
    pub lost: &'a dyn Fn() -> bool,
}

#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
impl Patience<'_> {
    pub fn until(until: Instant) -> Self {
        Self {
            until,
            lost: &|| false,
        }
    }

    fn left(&self) -> io::Result<Duration> {
        if (self.lost)() {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        let left = self.until.checked_duration_since(Instant::now());
        left.filter(|left| !left.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "it did not answer in time"))
    }
}

/// The helpers of the application. Each has its own lock and its own proof of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Program {
    ScriptHost,
    WebHost,
}

impl Program {
    /// Whether there is a lock for it on this system (architecture section 7.3).
    const fn has_lock(self) -> bool {
        cfg!(target_os = "macos") || (cfg!(windows) && matches!(self, Self::ScriptHost))
    }

    const fn file(self) -> &'static str {
        match (self, cfg!(windows)) {
            (Self::ScriptHost, true) => "script-host.exe",
            (Self::ScriptHost, false) => "script-host",
            (Self::WebHost, true) => "web-host.exe",
            (Self::WebHost, false) => "web-host",
        }
    }

    /// Where it is: in the bundle (`Contents/Helpers`), or next to the running program as in a
    /// cargo target folder. No variable or option names another place, because a program that
    /// only says that it is locked could then be put there. A test gives its own path.
    pub fn find(self) -> Result<PathBuf, StartError> {
        if !self.has_lock() {
            return Err(StartError::NotOnThisSystem);
        }
        // The real location, also when the application was started through a link.
        let exe = std::env::current_exe()?.canonicalize()?;
        self.find_from(&exe).ok_or_else(|| {
            let text = "its program is missing from the application";
            StartError::Io(io::Error::new(io::ErrorKind::NotFound, text))
        })
    }

    fn find_from(self, exe: &Path) -> Option<PathBuf> {
        let folder = exe.parent()?;
        let bundled = folder.ends_with("Contents/MacOS");
        let place = match folder.parent() {
            Some(contents) if bundled => contents.join("Helpers"),
            _ => folder.to_path_buf(),
        };
        Some(place.join(self.file())).filter(|p| p.is_file())
    }

    /// Starts it, and comes back when it is locked and has proved it, and when the system has
    /// confirmed the lock.
    #[cfg(any(target_os = "macos", windows))]
    pub fn start(self, path: &Path) -> Result<Helper, StartError> {
        if !self.has_lock() {
            return Err(StartError::NotOnThisSystem);
        }
        canary::start(self, path)
    }

    /// Nothing is started on a system without a proven lock.
    #[cfg(not(any(target_os = "macos", windows)))]
    pub fn start(self, _path: &Path) -> Result<Helper, StartError> {
        Err(StartError::NotOnThisSystem)
    }
}

/// Where `script-host` is.
pub fn find() -> Result<PathBuf, StartError> {
    Program::ScriptHost.find()
}

/// Starts `script-host` and comes back when it is locked. Nothing else was sent to it, so the
/// next frame it expects is `Init`. Blocks for some milliseconds, at most 10 seconds: call it on
/// a worker thread.
///
/// Dropping the [`Helper`] kills the process. It also ends by itself when this one ends.
pub fn start(program: &Path) -> Result<Helper, StartError> {
    Program::ScriptHost.start(program)
}

/// The same for `web-host`. The next frame it expects is `BodyChunk` or `ShowPage`.
pub fn start_window(program: &Path) -> Result<Helper, StartError> {
    Program::WebHost.start(program)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn found_next_to_the_program_or_in_the_bundle() {
        let root = std::env::temp_dir().join(format!("find-{}", crate::uuid()));
        let put = |path: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "").unwrap();
            path
        };
        let dev = put("target/debug/app");
        let bundled = put("Some.app/Contents/MacOS/app");
        let find_from = |exe: &Path| Program::WebHost.find_from(exe);
        let file = Program::WebHost.file();
        assert_eq!(find_from(&dev), None);
        // The other helper is not taken for this one.
        put(&format!("target/debug/{}", Program::ScriptHost.file()));
        assert_eq!(find_from(&dev), None);
        let next = put(&format!("target/debug/{file}"));
        // A bundle only takes the signed place, not a file that lies next to the application.
        put(&format!("Some.app/Contents/MacOS/{file}"));
        let before = find_from(&bundled);
        let inside = put(&format!("Some.app/Contents/Helpers/{file}"));
        let found = (find_from(&dev), before, find_from(&bundled));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found, (Some(next), None, Some(inside)));
    }
}
