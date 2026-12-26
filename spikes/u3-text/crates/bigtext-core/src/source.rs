//! Read-only bytes that live in memory or in a file.

use std::fs::File;
use std::io;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

/// Block size used by jobs that walk a whole source.
pub const BLOCK: usize = 1 << 20;

/// Deletes its file when dropped.
#[derive(Debug)]
pub struct TempFile(pub PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[derive(Debug, Clone)]
pub enum Source {
    Memory(Arc<[u8]>),
    File(Arc<FileSource>),
    #[cfg(feature = "mmap")]
    Mapped(Arc<memmap2::Mmap>),
}

#[derive(Debug)]
pub struct FileSource {
    file: File,
    len: u64,
    _temp: Option<TempFile>,
}

impl Source {
    pub fn from_vec(bytes: Vec<u8>) -> Self {
        Self::Memory(bytes.into())
    }

    /// Reads from `file` with positioned reads. `temp` removes the file from
    /// disk when the last clone of this source is dropped.
    pub fn from_file(file: File, temp: Option<TempFile>) -> io::Result<Self> {
        let len = file.metadata()?.len();
        Ok(Self::File(Arc::new(FileSource {
            file,
            len,
            _temp: temp,
        })))
    }

    #[cfg(feature = "mmap")]
    pub fn map(file: &File) -> io::Result<Self> {
        // SAFETY: benchmark only. The file must not change while mapped.
        let map = unsafe { memmap2::Mmap::map(file)? };
        Ok(Self::Mapped(Arc::new(map)))
    }

    pub fn len(&self) -> u64 {
        match self {
            Self::Memory(bytes) => bytes.len() as u64,
            Self::File(file) => file.len,
            #[cfg(feature = "mmap")]
            Self::Mapped(map) => map.len() as u64,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Calls `f` with the bytes in `range`, clamped to the source. Memory is
    /// borrowed; file contents are read into `scratch`.
    pub fn with<R>(
        &self,
        range: Range<u64>,
        scratch: &mut Vec<u8>,
        f: impl FnOnce(&[u8]) -> R,
    ) -> io::Result<R> {
        let end = range.end.min(self.len());
        let start = range.start.min(end);
        let (from, to) = (start as usize, end as usize);
        match self {
            Self::Memory(bytes) => Ok(f(bytes.get(from..to).unwrap_or(&[]))),
            #[cfg(feature = "mmap")]
            Self::Mapped(map) => Ok(f(map.get(from..to).unwrap_or(&[]))),
            Self::File(source) => {
                scratch.resize(to - from, 0);
                read_exact_at(&source.file, scratch, start)?;
                Ok(f(scratch))
            }
        }
    }

    /// Copies the bytes in `range` into a new vector.
    pub fn read(&self, range: Range<u64>) -> io::Result<Vec<u8>> {
        let mut scratch = Vec::new();
        match self {
            Self::File(_) => {
                self.with(range, &mut scratch, |_| ())?;
                Ok(scratch)
            }
            _ => self.with(range, &mut scratch, <[u8]>::to_vec),
        }
    }
}

#[cfg(unix)]
fn read_exact_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buffer, offset)
}

#[cfg(windows)]
fn read_exact_at(file: &File, mut buffer: &mut [u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buffer.is_empty() {
        match file.seek_read(buffer, offset)? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            n => {
                buffer = &mut buffer[n..];
                offset += n as u64;
            }
        }
    }
    Ok(())
}
