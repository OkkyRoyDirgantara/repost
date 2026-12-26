//! One running app per data folder.
//!
//! The lock is held by the open file, so the system releases it when the
//! process ends for any reason. Nothing is ever written into the file.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use interprocess::local_socket::{
    ConnectOptions, GenericFilePath, Listener, ListenerOptions, prelude::*,
};

use crate::{Result, db};

const LOCK_FILE: &str = "app.lock";
const SOCKET_FILE: &str = "app.sock";
const SHOW: u8 = b'S';

/// Keep this value alive as long as the app uses the folder.
pub struct DataFolder {
    dir: PathBuf,
    _lock: File,
}

pub enum Outcome {
    /// We are the only copy.
    First(DataFolder),
    /// Another copy is running. `asked` tells whether it promised to show
    /// its window. The caller must exit and touch nothing.
    AlreadyRunning { asked: bool },
}

pub fn acquire(dir: &Path) -> Result<Outcome> {
    db::create_dir(dir)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK_FILE))?;
    match lock.try_lock() {
        Ok(()) => {
            // Only the copy that holds the lock changes anything, also the rights of a
            // folder that was there before the first start.
            db::make_private(dir);
            Ok(Outcome::First(DataFolder {
                dir: dir.to_owned(),
                _lock: lock,
            }))
        }
        Err(TryLockError::WouldBlock) => Ok(Outcome::AlreadyRunning {
            asked: ask_to_show(dir),
        }),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

impl DataFolder {
    pub fn path(&self) -> &Path {
        &self.dir
    }

    /// Call `show` each time a second copy is started. Without a socket the
    /// lock still works, so failing here is not fatal: a very long folder
    /// path does not fit in a socket address (104 bytes on macOS).
    pub fn listen(&self, show: impl Fn() + Send + 'static) -> std::io::Result<()> {
        let listener: Listener = ListenerOptions::new()
            .name(self.dir.join(SOCKET_FILE).to_fs_name::<GenericFilePath>()?)
            // A killed process leaves its socket file. We hold the lock, so
            // nobody else can be using it.
            .try_overwrite(true)
            .create_sync()?;
        std::thread::Builder::new()
            .name("single-instance".into())
            .spawn(move || {
                for mut peer in listener.incoming().flatten() {
                    let mut byte = [0];
                    // A silent peer must not block the next one for long.
                    let _ = peer.set_recv_timeout(Some(Duration::from_millis(500)));
                    if peer.read_exact(&mut byte).is_ok() && byte[0] == SHOW {
                        show();
                        let _ = peer.write_all(&[SHOW]);
                    }
                }
            })?;
        Ok(())
    }
}

fn ask_to_show(dir: &Path) -> bool {
    let ask = || -> std::io::Result<bool> {
        let mut peer = ConnectOptions::new()
            .name(dir.join(SOCKET_FILE).to_fs_name::<GenericFilePath>()?)
            .connect_sync()?;
        peer.set_recv_timeout(Some(Duration::from_secs(1)))?;
        peer.write_all(&[SHOW])?;
        let mut byte = [0];
        peer.read_exact(&mut byte)?;
        Ok(byte[0] == SHOW)
    };
    ask().unwrap_or(false)
}
