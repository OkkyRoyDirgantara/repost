//! Keeps a decoded body: small ones in memory, large ones in a private temporary file.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bytes::Bytes;
use tokio::fs::File;
use tokio::io::AsyncWriteExt;

use crate::body::random_boundary;
use crate::error::{EngineError, ErrorKind, Result, Stage};

/// Larger bodies go to a file.
pub const MEMORY_LIMIT: usize = 5 * 1024 * 1024;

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
#[derive(Debug, Clone)]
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
}

enum Place {
    Memory(Vec<u8>),
    Temp(File, Arc<TempFile>),
    /// Written under a second name first, so a broken download never looks complete.
    Chosen {
        file: File,
        part: TempFile,
        path: PathBuf,
    },
}

pub struct Store {
    place: Place,
    len: u64,
    folder: PathBuf,
}

impl Store {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            place: Place::Memory(Vec::new()),
            len: 0,
            folder,
        }
    }

    /// Decoded bytes so far.
    pub fn written(&self) -> u64 {
        self.len
    }

    pub async fn write(&mut self, data: &[u8]) -> Result<()> {
        if let Place::Memory(memory) = &mut self.place {
            if memory.len() + data.len() <= MEMORY_LIMIT {
                memory.extend_from_slice(data);
                self.len += data.len() as u64;
                return Ok(());
            }
            let memory = std::mem::take(memory);
            let path = self
                .folder
                .join(format!("body-{}.tmp", random_boundary().trim_matches('-')));
            let mut file = create(&path).await?;
            let temp = Arc::new(TempFile(path));
            file.write_all(&memory).await.map_err(disk)?;
            self.place = Place::Temp(file, temp);
        }
        match &mut self.place {
            Place::Temp(file, _) | Place::Chosen { file, .. } => {
                file.write_all(data).await.map_err(disk)?;
            }
            Place::Memory(_) => {}
        }
        self.len += data.len() as u64;
        Ok(())
    }

    /// Moves what is there to the file that the user chose. The rest follows with `write`.
    pub async fn move_to(&mut self, path: &Path) -> Result<()> {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(".part");
        let part = path.with_file_name(name);
        let file = match &mut self.place {
            Place::Memory(memory) => {
                let mut file = create(&part).await?;
                file.write_all(memory).await.map_err(disk)?;
                file
            }
            Place::Temp(old, temp) => {
                old.flush().await.map_err(disk)?;
                // On APFS this is a clone and takes no time.
                tokio::fs::copy(temp.path(), &part).await.map_err(disk)?;
                tokio::fs::OpenOptions::new()
                    .append(true)
                    .open(&part)
                    .await
                    .map_err(disk)?
            }
            Place::Chosen { .. } => return Ok(()),
        };
        self.place = Place::Chosen {
            file,
            part: TempFile(part),
            path: path.to_path_buf(),
        };
        Ok(())
    }

    /// A handle for what is there now. `complete` gives a chosen file its real name.
    pub async fn snapshot(&mut self, complete: bool) -> Result<StoredBody> {
        let len = self.len;
        Ok(match &mut self.place {
            Place::Memory(memory) if complete => StoredBody::Memory(std::mem::take(memory).into()),
            Place::Memory(memory) => StoredBody::Memory(Bytes::copy_from_slice(memory)),
            Place::Temp(file, temp) => {
                file.flush().await.map_err(disk)?;
                StoredBody::File {
                    file: temp.clone(),
                    len,
                }
            }
            Place::Chosen { file, part, path } => {
                file.flush().await.map_err(disk)?;
                if complete {
                    file.sync_all().await.map_err(disk)?;
                    tokio::fs::rename(part.path(), &*path).await.map_err(disk)?;
                }
                StoredBody::Saved {
                    path: path.clone(),
                    len,
                }
            }
        })
    }
}

async fn create(path: &Path) -> Result<File> {
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    options.open(path).await.map_err(disk)
}

#[allow(clippy::needless_pass_by_value)]
fn disk(err: io::Error) -> EngineError {
    let mut out = EngineError::new(
        Stage::Download,
        ErrorKind::FileUnreadable,
        "Can't write the response to the disk",
    )
    .detail(&err);
    out.os_code = err.raw_os_error();
    out
}
