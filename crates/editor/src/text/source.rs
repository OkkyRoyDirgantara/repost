//! Read-only bytes that live in memory or in a file.
//!
//! Text in memory is kept in pieces of 1 MiB and never as one block. On macOS
//! a freed block of 2 MiB or more stays in the footprint of the process until
//! another block of exactly the same size is asked for, so bodies of different
//! sizes kept as single blocks add up (measured, see `examples/memory_loop`).
//! Pieces all have one size, and the allocator reuses them.

use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

/// Block size used by jobs that walk a whole source, and the size of a piece.
pub const BLOCK: usize = 1 << 20;

/// Deletes its file when dropped.
#[derive(Debug)]
pub struct TempFile(pub PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The bytes of a body or of a text made from it. Cheap to clone.
#[derive(Clone)]
pub enum Source {
    Memory(Arc<Pieces>),
    /// One block that somebody else allocated, for example the engine.
    Shared(Shared),
    File(Arc<FileSource>),
}

pub type Shared = Arc<dyn AsRef<[u8]> + Send + Sync>;

fn shared(bytes: &Shared) -> &[u8] {
    AsRef::<[u8]>::as_ref(&**bytes)
}

// The content can hold a secret, so only the size is printed.
impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Memory(pieces) => write!(f, "Source::Memory({} bytes)", pieces.len),
            Self::Shared(bytes) => write!(f, "Source::Shared({} bytes)", shared(bytes).len()),
            Self::File(file) => write!(f, "Source::File({} bytes)", file.len),
        }
    }
}

/// Bytes in memory. Every piece but the last is [`BLOCK`] bytes long.
#[derive(Default)]
pub struct Pieces {
    pieces: Vec<Box<[u8]>>,
    len: u64,
}

pub struct FileSource {
    file: File,
    len: u64,
    _temp: Option<TempFile>,
}

impl Default for Source {
    fn default() -> Self {
        Self::Memory(Arc::default())
    }
}

impl Source {
    /// Copies `bytes` into pieces. A body that arrives in parts is better
    /// written to a [`MemoryWriter`], so that it never exists as one block.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let mut writer = MemoryWriter::new();
        writer.push(bytes);
        writer.finish()
    }

    pub fn from_vec(bytes: Vec<u8>) -> Self {
        Self::from_bytes(&bytes)
    }

    /// Uses a block that is already in memory without copying it, for
    /// example the `Bytes` of a response. The block is freed when the last
    /// clone of this source and its other owners are gone.
    pub fn from_shared(bytes: impl AsRef<[u8]> + Send + Sync + 'static) -> Self {
        Self::Shared(Arc::new(bytes))
    }

    /// Reads from `file` with positioned reads. `temp` removes the file from
    /// disk when the last clone of this source is dropped.
    pub fn from_file(file: File, temp: Option<TempFile>) -> io::Result<Self> {
        let len = file.metadata()?.len();
        Self::from_file_part(file, len, temp)
    }

    /// Like [`Source::from_file`], but only the first `len` bytes count, for
    /// a file that a download still appends to.
    pub fn from_file_part(file: File, len: u64, temp: Option<TempFile>) -> io::Result<Self> {
        let len = len.min(file.metadata()?.len());
        Ok(Self::File(Arc::new(FileSource {
            file,
            len,
            _temp: temp,
        })))
    }

    pub fn len(&self) -> u64 {
        match self {
            Self::Memory(pieces) => pieces.len,
            Self::Shared(bytes) => shared(bytes).len() as u64,
            Self::File(file) => file.len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_file(&self) -> bool {
        matches!(self, Self::File(_))
    }

    /// The bytes of a range that lies inside one piece in memory.
    fn borrowed(&self, start: u64, len: usize) -> Option<&[u8]> {
        let pieces = match self {
            Self::Memory(pieces) => pieces,
            Self::Shared(bytes) => {
                let start = start as usize;
                return Some(shared(bytes).get(start..start + len).unwrap_or(&[]));
            }
            Self::File(_) => return None,
        };
        let inside = (start % BLOCK as u64) as usize;
        if inside + len > BLOCK {
            return None;
        }
        let piece = pieces.pieces.get((start / BLOCK as u64) as usize);
        Some(
            piece
                .and_then(|p| p.get(inside..inside + len))
                .unwrap_or(&[]),
        )
    }

    /// Calls `f` with the bytes in `range`, clamped to the source. Memory is
    /// borrowed when the range lies in one piece; everything else is copied
    /// into `scratch`.
    pub fn with<R>(
        &self,
        range: Range<u64>,
        scratch: &mut Vec<u8>,
        f: impl FnOnce(&[u8]) -> R,
    ) -> io::Result<R> {
        let end = range.end.min(self.len());
        let start = range.start.min(end);
        let len = (end - start) as usize;
        if let Some(bytes) = self.borrowed(start, len) {
            return Ok(f(bytes));
        }
        fit(scratch, len);
        match self {
            Self::Memory(pieces) => {
                let mut at = (start % BLOCK as u64) as usize;
                for piece in pieces.pieces.iter().skip((start / BLOCK as u64) as usize) {
                    let need = len - scratch.len();
                    if need == 0 {
                        break;
                    }
                    let part = piece.get(at..).unwrap_or(&[]);
                    scratch.extend_from_slice(part.get(..need).unwrap_or(part));
                    at = 0;
                }
            }
            // Always borrowed above.
            Self::Shared(_) => {}
            Self::File(source) => {
                scratch.resize(len, 0);
                read_exact_at(&source.file, scratch, start)?;
            }
        }
        Ok(f(scratch))
    }

    /// Copies the bytes in `range` into a new vector.
    pub fn read(&self, range: Range<u64>) -> io::Result<Vec<u8>> {
        let end = range.end.min(self.len());
        let start = range.start.min(end);
        if let Some(bytes) = self.borrowed(start, (end - start) as usize) {
            return Ok(bytes.to_vec());
        }
        let mut scratch = Vec::new();
        self.with(start..end, &mut scratch, |_| ())?;
        Ok(scratch)
    }

    /// Reads the source from `start` to its end, for the stream formatters.
    pub fn reader(&self, start: u64) -> SourceReader<'_> {
        SourceReader {
            source: self,
            at: start.min(self.len()),
        }
    }
}

/// Empties `scratch` and makes room for `len` bytes. Large blocks get a size
/// that repeats (a power of two), and a new block instead of a grown one,
/// because only those are reused by the macOS allocator.
pub(crate) fn fit(scratch: &mut Vec<u8>, len: usize) {
    scratch.clear();
    if scratch.capacity() < len {
        let capacity = if len >= BLOCK {
            len.next_power_of_two()
        } else {
            len
        };
        *scratch = Vec::new();
        scratch.reserve_exact(capacity);
    }
}

/// An empty vector with room for `len` bytes, sized like [`fit`] does.
pub(crate) fn with_room(len: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    fit(&mut bytes, len);
    bytes
}

/// Sequential reads over a [`Source`].
pub struct SourceReader<'a> {
    source: &'a Source,
    at: u64,
}

impl Read for SourceReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let left = self.source.len() - self.at;
        let count = (buffer.len() as u64).min(left) as usize;
        let Some(target) = buffer.get_mut(..count) else {
            return Ok(0);
        };
        match self.source {
            Source::Memory(pieces) => {
                let mut done = 0;
                while done < count {
                    let at = self.at + done as u64;
                    let piece = pieces
                        .pieces
                        .get((at / BLOCK as u64) as usize)
                        .map_or(&[][..], |p| p);
                    let part = piece.get((at % BLOCK as u64) as usize..).unwrap_or(&[]);
                    let take = part.len().min(count - done);
                    if take == 0 {
                        break;
                    }
                    if let (Some(to), Some(from)) =
                        (target.get_mut(done..done + take), part.get(..take))
                    {
                        to.copy_from_slice(from);
                    }
                    done += take;
                }
                self.at += done as u64;
                Ok(done)
            }
            Source::Shared(bytes) => {
                let from = shared(bytes).get(self.at as usize..).unwrap_or(&[]);
                let from = from.get(..count).unwrap_or(from);
                if let Some(to) = target.get_mut(..from.len()) {
                    to.copy_from_slice(from);
                }
                self.at += from.len() as u64;
                Ok(from.len())
            }
            Source::File(file) => {
                read_exact_at(&file.file, target, self.at)?;
                self.at += count as u64;
                Ok(count)
            }
        }
    }
}

/// Collects bytes into a [`Source`] in memory, piece by piece.
#[derive(Default)]
pub struct MemoryWriter {
    pieces: Vec<Box<[u8]>>,
    current: Vec<u8>,
    len: u64,
}

impl MemoryWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn push(&mut self, mut bytes: &[u8]) {
        self.len += bytes.len() as u64;
        while !bytes.is_empty() {
            let room = BLOCK - self.current.len();
            let (now, later) = bytes.split_at(bytes.len().min(room));
            let need = self.current.len() + now.len();
            if need > self.current.capacity() {
                // Never past one piece, so a full piece needs no copy.
                let capacity = need.max(self.current.capacity() * 2).clamp(4096, BLOCK);
                self.current.reserve_exact(capacity - self.current.len());
            }
            self.current.extend_from_slice(now);
            if self.current.len() == BLOCK {
                let full = std::mem::take(&mut self.current);
                self.pieces.push(full.into_boxed_slice());
            }
            bytes = later;
        }
    }

    /// Calls `f` with each piece written so far, in order.
    pub(crate) fn each_piece(&self, mut f: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
        for piece in &self.pieces {
            f(piece)?;
        }
        f(&self.current)
    }

    pub fn finish(mut self) -> Source {
        if !self.current.is_empty() {
            self.pieces.push(self.current.into_boxed_slice());
        }
        Source::Memory(Arc::new(Pieces {
            pieces: self.pieces,
            len: self.len,
        }))
    }
}

impl Write for MemoryWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.push(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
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
                buffer = buffer.get_mut(n..).unwrap_or_default();
                offset += n as u64;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8).collect()
    }

    #[test]
    fn memory_reads_match_the_bytes_at_every_border() {
        let bytes = pattern(2 * BLOCK + 12_345);
        let mut writer = MemoryWriter::new();
        // Parts of odd sizes, as a response arrives.
        for part in bytes.chunks(16_001) {
            writer.push(part);
        }
        let source = writer.finish();
        assert_eq!(source.len(), bytes.len() as u64);
        let mut scratch = Vec::new();
        for (start, end) in [
            (0, 10),
            (BLOCK - 3, BLOCK),
            (BLOCK - 3, BLOCK + 3),
            (BLOCK, BLOCK + 1),
            (5, 2 * BLOCK + 7),
            (2 * BLOCK, bytes.len()),
            (bytes.len() - 1, bytes.len() + 50),
            (bytes.len() + 5, bytes.len() + 9),
        ] {
            let expected = &bytes[start.min(bytes.len())..end.min(bytes.len())];
            let got = source
                .with(start as u64..end as u64, &mut scratch, <[u8]>::to_vec)
                .unwrap();
            assert_eq!(got, expected, "{start}..{end}");
            assert_eq!(source.read(start as u64..end as u64).unwrap(), expected);
        }
        let mut all = Vec::new();
        source.reader(7).read_to_end(&mut all).unwrap();
        assert_eq!(all, &bytes[7..]);
    }

    #[test]
    fn file_reads_match_memory_and_the_temp_file_goes_away() {
        let bytes = pattern(300_000);
        let dir = std::env::temp_dir().join(format!("editor-source-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("body.tmp");
        std::fs::write(&path, &bytes).unwrap();
        let file = File::open(&path).unwrap();
        let source = Source::from_file(file, Some(TempFile(path.clone()))).unwrap();
        let copy = source.clone();
        assert_eq!(source.read(1000..2000).unwrap(), &bytes[1000..2000]);
        let mut all = Vec::new();
        source.reader(0).read_to_end(&mut all).unwrap();
        assert_eq!(all, bytes);
        drop(source);
        assert!(path.exists(), "a clone is still alive");
        drop(copy);
        assert!(!path.exists());
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn a_shared_block_is_read_in_place() {
        let bytes = pattern(70_000);
        let owner: Arc<[u8]> = bytes.clone().into();
        let source = Source::from_shared(owner.clone());
        assert_eq!(Arc::strong_count(&owner), 2, "no copy was made");
        assert_eq!(source.len(), 70_000);
        assert!(!source.is_file());
        let mut scratch = Vec::new();
        for (start, end) in [
            (0u64, 9u64),
            (69_990, 70_000),
            (69_990, 70_050),
            (80_000, 80_001),
        ] {
            let expected = &bytes[(start as usize).min(70_000)..(end as usize).min(70_000)];
            let got = source
                .with(start..end, &mut scratch, <[u8]>::to_vec)
                .unwrap();
            assert_eq!(got, expected, "{start}..{end}");
        }
        assert_eq!(scratch.capacity(), 0, "nothing was copied to the scratch");
        let mut all = Vec::new();
        source.reader(11).read_to_end(&mut all).unwrap();
        assert_eq!(all, &bytes[11..]);
        drop(source);
        assert_eq!(Arc::strong_count(&owner), 1);
    }

    #[test]
    fn a_part_of_a_growing_file_ends_where_it_was_told() {
        let dir = std::env::temp_dir().join(format!("editor-part-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("body.tmp");
        std::fs::write(&path, b"first part, and what came later").unwrap();
        let file = File::open(&path).unwrap();
        let source = Source::from_file_part(file, 10, Some(TempFile(path))).unwrap();
        assert_eq!(source.len(), 10);
        assert_eq!(source.read(6..40).unwrap(), b"part");
        let mut all = Vec::new();
        source.reader(0).read_to_end(&mut all).unwrap();
        assert_eq!(all, b"first part");
        drop(source);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn debug_output_shows_no_content() {
        let source = Source::from_bytes(b"token=hunter2");
        assert_eq!(format!("{source:?}"), "Source::Memory(13 bytes)");
        let source = Source::from_shared(b"token=hunter2".to_vec());
        assert_eq!(format!("{source:?}"), "Source::Shared(13 bytes)");
    }
}
