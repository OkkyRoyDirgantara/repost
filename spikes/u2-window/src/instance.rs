//! One running copy per data folder.
//!
//! The lock decides who is first. The socket only carries "come to the front". The operating
//! system drops the lock when the process dies, so a crash never locks the user out.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use fs4::TryLockError;
use interprocess::local_socket::{GenericFilePath, ListenerOptions, Name, Stream, prelude::*};

const HELLO: &[u8; 5] = b"show\n";
/// `sockaddr_un` holds 104 bytes on macOS and 108 on Linux.
const LONGEST_SOCKET_PATH: usize = 100;

pub enum Claim {
    /// This copy owns the data folder until the value is dropped.
    First(Owner),
    /// Another copy owns it. `reached` tells whether that copy confirmed the request.
    Second { reached: bool },
}

pub struct Owner {
    _lock: File,
    socket: PathBuf,
}

/// Call this before opening the database, migrating or cleaning up anything.
///
/// `on_show` runs on its own thread whenever another copy was started.
pub fn claim(folder: &Path, on_show: impl Fn() + Send + 'static) -> io::Result<Claim> {
    fs::create_dir_all(folder)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join("app.lock"))?;
    let socket = socket_path(folder);

    match fs4::FileExt::try_lock(&lock) {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            return Ok(Claim::Second {
                reached: ask_to_show(&socket),
            });
        }
        Err(TryLockError::Error(error)) => return Err(error),
    }

    // We hold the lock, so a socket file left here belongs to a dead process.
    let _ = fs::remove_file(&socket);
    let listener = ListenerOptions::new().name(name(&socket)?).create_sync()?;
    thread::Builder::new()
        .name("instance".into())
        .spawn(move || {
            for mut stream in listener.incoming().filter_map(Result::ok) {
                let _ = stream.set_recv_timeout(Some(Duration::from_secs(1)));
                let mut request = [0u8; HELLO.len()];
                if stream.read_exact(&mut request).is_ok() && &request == HELLO {
                    on_show();
                    let _ = stream.write_all(b"ok\n");
                }
            }
        })?;
    Ok(Claim::First(Owner {
        _lock: lock,
        socket,
    }))
}

impl Drop for Owner {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.socket);
    }
}

/// The first copy may still be between taking the lock and opening the socket, so keep trying.
fn ask_to_show(socket: &Path) -> bool {
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until {
        let answer = name(socket)
            .and_then(Stream::connect)
            .and_then(|mut stream| {
                stream.set_recv_timeout(Some(Duration::from_secs(1)))?;
                stream.write_all(HELLO)?;
                let mut answer = [0u8; 3];
                stream.read_exact(&mut answer)
            });
        if answer.is_ok() {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    false
}

fn name(socket: &Path) -> io::Result<Name<'_>> {
    socket.to_fs_name::<GenericFilePath>()
}

/// Next to the lock when the path is short enough, otherwise in the per-user temporary folder.
fn socket_path(folder: &Path) -> PathBuf {
    let near = folder.join("app.sock");
    if near.as_os_str().len() <= LONGEST_SOCKET_PATH {
        return near;
    }
    // FNV-1a: stable between builds, unlike the hasher of the standard library.
    let hash = folder
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
        });
    std::env::temp_dir().join(format!("app-{hash:016x}.sock"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn folder(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("u2-instance-{tag}-{}", std::process::id()))
    }

    #[test]
    fn second_claim_reaches_the_first_and_the_lock_is_released() {
        let dir = folder("a");
        let shown = Arc::new(AtomicU32::new(0));
        let counter = shown.clone();
        let first = claim(&dir, move || {
            counter.fetch_add(1, Ordering::SeqCst);
        })
        .expect("claim");
        assert!(matches!(first, Claim::First(_)));
        assert!(matches!(
            claim(&dir, || {}).expect("claim"),
            Claim::Second { reached: true }
        ));
        assert!(matches!(
            claim(&dir, || {}).expect("claim"),
            Claim::Second { reached: true }
        ));
        assert_eq!(shown.load(Ordering::SeqCst), 2);
        drop(first);
        assert!(matches!(
            claim(&dir, || {}).expect("claim"),
            Claim::First(_)
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn long_folder_names_get_a_short_socket_path() {
        let dir = folder("b").join("x".repeat(120));
        assert!(socket_path(&dir).as_os_str().len() <= LONGEST_SOCKET_PATH);
        assert!(matches!(
            claim(&dir, || {}).expect("claim"),
            Claim::First(_)
        ));
        let _ = fs::remove_dir_all(folder("b"));
    }
}
