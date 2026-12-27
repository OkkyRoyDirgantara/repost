//! Keeps a decoded body: small ones in memory, large ones in a private temporary file.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bytes::Bytes;
use tokio::fs::File;
use tokio::io::AsyncWriteExt;

use crate::http::body::random_boundary;
use crate::http::error::{EngineError, ErrorKind, Result, Stage};

/// Larger bodies go to a file. macOS keeps a freed block of 2 MiB or more until the same size is
/// asked for again, so bodies of a few MB in one block would add up (trial U3).
pub const MEMORY_LIMIT: usize = 1024 * 1024;

/// Deleted when the last handle is dropped.
#[derive(Debug)]
pub struct TempFile(PathBuf);

impl TempFile {
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A finished or paused body. Cheap to clone. A download that goes on only appends to the
/// file, so the handle of the first part stays valid.
#[derive(Clone)]
pub enum StoredBody {
    Memory(Bytes),
    File {
        file: Arc<TempFile>,
        len: u64,
    },
    /// The user chose this file.
    Saved {
        path: PathBuf,
        len: u64,
    },
}

/// Only the size: a body can repeat a secret of the request.
impl std::fmt::Debug for StoredBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let place = match self {
            Self::Memory(_) => "memory",
            Self::File { .. } => "temporary file",
            Self::Saved { .. } => "saved file",
        };
        write!(f, "StoredBody({place}, {} bytes)", self.len())
    }
}

impl Default for StoredBody {
    fn default() -> Self {
        Self::Memory(Bytes::new())
    }
}

impl StoredBody {
    pub fn len(&self) -> u64 {
        match self {
            Self::Memory(data) => data.len() as u64,
            Self::File { len, .. } | Self::Saved { len, .. } => *len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Blocking.
    pub fn read_all(&self) -> io::Result<Bytes> {
        let (path, len) = match self {
            Self::Memory(data) => return Ok(data.clone()),
            Self::File { file, len } => (file.path(), *len),
            Self::Saved { path, len } => (path.as_path(), *len),
        };
        let mut data = Vec::new();
        io::Read::read_to_end(
            &mut io::Read::take(std::fs::File::open(path)?, len),
            &mut data,
        )?;
        Ok(data.into())
    }

    /// A body from a file that somebody else owns and may delete at any time. A small one
    /// goes to memory; a larger one gets a name of its own in `folder`, which costs no space
    /// where the disk can do that. Blocking.
    pub fn keep(from: &Path, len: u64, folder: &Path) -> io::Result<Self> {
        if len <= MEMORY_LIMIT as u64 {
            let saved = Self::Saved {
                path: from.to_owned(),
                len,
            };
            let data = saved.read_all()?;
            if data.len() as u64 != len {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            return Ok(Self::Memory(data));
        }
        std::fs::create_dir_all(folder)?;
        let file = TempFile(folder.join(format!("kept-{}", random_digits())));
        if std::fs::hard_link(from, file.path()).is_err() {
            std::fs::copy(from, file.path())?;
        }
        if std::fs::metadata(file.path())?.len() != len {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(Self::File {
            file: Arc::new(file),
            len,
        })
    }

    /// Writes the body to a file that the user chose. A file that is already there is replaced
    /// when everything is written, and not before. Blocking.
    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        let part = TempFile(part_path(path));
        let mut file = match self {
            Self::Memory(data) => {
                let mut file = std::fs::File::create_new(part.path())?;
                io::Write::write_all(&mut file, data)?;
                file
            }
            Self::Saved { path: saved, .. } if saved == path => return Ok(()),
            Self::File { file, .. } => copy(file.path(), part.path())?,
            Self::Saved { path: saved, .. } => copy(saved, part.path())?,
        };
        // A paused download goes on in the same file.
        file.set_len(self.len())?;
        io::Write::flush(&mut file)?;
        file.sync_all()?;
        put_in_place(&part, path)
    }
}

/// A new name next to the file. `<name>.part` can already be there and belong to the user.
fn part_path(path: &Path) -> PathBuf {
    path.with_file_name(format!(".download-{}.part", random_digits()))
}

/// Copies a private file to a new one with the usual permissions. The result is open for
/// appending.
fn copy(from: &Path, to: &Path) -> io::Result<std::fs::File> {
    // The system knows which permissions are usual.
    let usual = std::fs::File::create_new(to)?.metadata()?.permissions();
    std::fs::remove_file(to)?;
    // On APFS this is a clone and takes no time.
    std::fs::copy(from, to)?;
    std::fs::set_permissions(to, usual)?;
    std::fs::OpenOptions::new().append(true).open(to)
}

/// Gives a complete part its real name. A file that it replaces passes on its permissions.
fn put_in_place(part: &TempFile, path: &Path) -> io::Result<()> {
    if let Ok(old) = std::fs::metadata(path) {
        std::fs::set_permissions(part.path(), old.permissions())?;
    }
    std::fs::rename(part.path(), path)
}

enum Place {
    Memory(Vec<u8>),
    Temp(File, Arc<TempFile>),
    /// Written under a second name first, so a broken download never looks complete and the
    /// old file stays until then.
    Chosen {
        file: File,
        part: Arc<TempFile>,
        path: PathBuf,
    },
}

pub struct Store {
    place: Place,
    len: u64,
    folder: PathBuf,
    memory_limit: usize,
}

impl Store {
    pub fn new(folder: PathBuf) -> Self {
        Self::with_limit(folder, MEMORY_LIMIT)
    }

    /// A body above `memory_limit` bytes goes to a file in `folder`.
    pub fn with_limit(folder: PathBuf, memory_limit: usize) -> Self {
        Self {
            place: Place::Memory(Vec::new()),
            len: 0,
            folder,
            memory_limit,
        }
    }

    /// Decoded bytes so far.
    pub fn written(&self) -> u64 {
        self.len
    }

    /// When this fails or is dropped, the bytes of earlier calls are still there.
    pub async fn write(&mut self, data: &[u8]) -> Result<()> {
        if let Place::Memory(memory) = &self.place
            && memory.len() + data.len() > self.memory_limit
        {
            let (mut file, temp) = create(self.temp_path(), true).await?;
            file.write_all(memory).await.map_err(disk)?;
            self.place = Place::Temp(file, Arc::new(temp));
        }
        match &mut self.place {
            Place::Memory(memory) => {
                // Few different sizes, so freed blocks are used again.
                let need = memory.len() + data.len();
                if need > memory.capacity() {
                    memory.reserve_exact(need.next_power_of_two() - memory.len());
                }
                memory.extend_from_slice(data);
            }
            Place::Temp(file, _) | Place::Chosen { file, .. } => {
                file.write_all(data).await.map_err(disk)?;
            }
        }
        self.len += data.len() as u64;
        Ok(())
    }

    fn temp_path(&self) -> PathBuf {
        self.folder
            .join(format!("{TEMP_START}{}{TEMP_END}", random_digits()))
    }

    /// Moves what is there to the file that the user chose. The rest follows with `write`.
    pub async fn move_to(&mut self, path: &Path) -> Result<()> {
        if tokio::fs::metadata(path).await.is_ok_and(|m| m.is_dir()) {
            return Err(disk(io::ErrorKind::IsADirectory.into()));
        }
        let part = part_path(path);
        let (file, part) = match &mut self.place {
            Place::Memory(memory) => {
                let (mut file, part) = create(part, false).await?;
                file.write_all(memory).await.map_err(disk)?;
                (file, part)
            }
            Place::Temp(old, temp) => {
                old.flush().await.map_err(disk)?;
                let temp = temp.clone();
                blocking(move || {
                    let part = TempFile(part);
                    let file = copy(temp.path(), part.path())?;
                    Ok((file.into(), part))
                })
                .await?
            }
            Place::Chosen { .. } => return Ok(()),
        };
        self.place = Place::Chosen {
            file,
            part: Arc::new(part),
            path: path.to_path_buf(),
        };
        Ok(())
    }

    /// A handle for what is there now. More can follow.
    pub async fn snapshot(&mut self) -> Result<StoredBody> {
        match &mut self.place {
            Place::Memory(memory) => {
                return Ok(StoredBody::Memory(Bytes::copy_from_slice(memory)));
            }
            Place::Temp(file, _) | Place::Chosen { file, .. } => {
                file.flush().await.map_err(disk)?;
            }
        }
        Ok(self.unfinished())
    }

    /// The end of a complete body. A chosen file gets its real name.
    pub async fn finish(&mut self) -> Result<StoredBody> {
        match &mut self.place {
            Place::Memory(memory) => Ok(StoredBody::Memory(std::mem::take(memory).into())),
            Place::Temp(..) => self.snapshot().await,
            Place::Chosen { file, part, path } => {
                file.flush().await.map_err(disk)?;
                file.sync_all().await.map_err(disk)?;
                let (part, target) = (part.clone(), path.clone());
                blocking(move || put_in_place(&part, &target)).await?;
                Ok(StoredBody::Saved {
                    path: path.clone(),
                    len: self.len,
                })
            }
        }
    }

    /// What was received, after the body could not be completed. The part of a chosen file is
    /// a private file like any other then, and the file that the user chose is not touched.
    pub fn unfinished(&self) -> StoredBody {
        match &self.place {
            Place::Memory(memory) => StoredBody::Memory(Bytes::copy_from_slice(memory)),
            Place::Temp(_, file) | Place::Chosen { part: file, .. } => StoredBody::File {
                file: file.clone(),
                len: self.len,
            },
        }
    }
}

const TEMP_START: &str = "body-";
const TEMP_END: &str = ".tmp";

/// Deletes the body files that an earlier run left in `folder` because it was killed. Call it
/// before the first engine uses the folder, and not while another process of the application
/// uses it: its files would be deleted too. Returns how many files there were. Blocking.
pub fn remove_old_bodies(folder: &Path) -> io::Result<usize> {
    let mut count = 0;
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let digits = name
            .to_str()
            .and_then(|name| name.strip_prefix(TEMP_START)?.strip_suffix(TEMP_END));
        let ours = digits.is_some_and(|d| d.len() == 24 && d.bytes().all(|b| b.is_ascii_digit()));
        if ours && entry.file_type()?.is_file() {
            std::fs::remove_file(entry.path())?;
            count += 1;
        }
    }
    Ok(count)
}

/// 24 digits.
fn random_digits() -> String {
    random_boundary().trim_matches('-').to_string()
}

/// Runs file work on another thread. When the caller is gone before it ends, the result is
/// dropped there, and with it a [`TempFile`] that was just made.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T> {
    let done = tokio::task::spawn_blocking(work).await;
    done.unwrap_or_else(|e| Err(io::Error::other(e)))
        .map_err(disk)
}

/// A new file. Only this user can read a private one.
async fn create(path: PathBuf, private: bool) -> Result<(File, TempFile)> {
    blocking(move || {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if private {
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        }
        #[cfg(not(unix))]
        let _ = private; // A new file takes the rights of its folder there.
        let file = options.open(&path)?;
        Ok((file.into(), TempFile(path)))
    })
    .await
}

#[allow(clippy::needless_pass_by_value)]
fn disk(err: io::Error) -> EngineError {
    let mut out = EngineError::new(
        Stage::Download,
        ErrorKind::BodyNotStored,
        "The response can't be written to the disk",
    )
    .detail(&err);
    out.os_code = err.raw_os_error();
    out
}
