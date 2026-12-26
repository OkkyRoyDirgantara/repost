//! Output that starts in memory and moves to a private temporary file once it
//! grows past a limit.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::source::{MemoryWriter, Source, TempFile};

pub struct Sink {
    memory_limit: u64,
    dir: PathBuf,
    memory: MemoryWriter,
    file: Option<(File, Option<TempFile>)>,
    written: u64,
}

impl Sink {
    /// `dir` must be a folder only this user can read. It is not created here.
    pub fn new(memory_limit: usize, dir: &Path) -> Self {
        Self {
            memory_limit: memory_limit as u64,
            dir: dir.to_path_buf(),
            memory: MemoryWriter::new(),
            file: None,
            written: 0,
        }
    }

    pub fn written(&self) -> u64 {
        self.written
    }

    pub fn finish(self) -> io::Result<Source> {
        match self.file {
            Some((file, temp)) => Source::from_file(file, temp),
            None => Ok(self.memory.finish()),
        }
    }
}

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some((file, _)) = &mut self.file {
            file.write_all(bytes)?;
        } else if self.written + bytes.len() as u64 <= self.memory_limit {
            self.memory.push(bytes);
        } else {
            let (mut file, temp) = create_private(&self.dir)?;
            self.memory.each_piece(|piece| file.write_all(piece))?;
            file.write_all(bytes)?;
            self.memory = MemoryWriter::new();
            self.file = Some((file, temp));
        }
        self.written += bytes.len() as u64;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Names tried before giving up. A process that was killed can leave files,
/// and a later one can get its number.
const NAMES: usize = 10_000;

/// A new file that only this user can read. On Unix its name is removed at
/// once, so that nothing stays on the disk whatever happens to the process.
fn create_private(dir: &Path) -> io::Result<(File, Option<TempFile>)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut tries = 0;
    loop {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("text-{}-{number}.tmp", std::process::id()));
        match options.open(&path) {
            Ok(file) => {
                let gone = cfg!(unix) && std::fs::remove_file(&path).is_ok();
                return Ok((file, (!gone).then(|| TempFile(path))));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && tries < NAMES => {
                tries += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("editor-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn files(dir: &Path) -> usize {
        std::fs::read_dir(dir).unwrap().count()
    }

    #[test]
    fn small_output_stays_in_memory_and_large_output_moves_to_a_file() {
        let dir = folder("sink");
        let mut small = Sink::new(100, &dir);
        small.write_all(b"hello").unwrap();
        let small = small.finish().unwrap();
        assert!(!small.is_file());
        assert_eq!(small.read(0..99).unwrap(), b"hello");

        let mut large = Sink::new(100, &dir);
        for _ in 0..30 {
            large.write_all(b"0123456789").unwrap();
        }
        assert_eq!(large.written(), 300);
        let large = large.finish().unwrap();
        assert!(large.is_file());
        assert_eq!(large.len(), 300);
        assert_eq!(large.read(95..105).unwrap(), b"5678901234");
        assert_eq!(files(&dir), usize::from(!cfg!(unix)));
        drop(large);
        assert_eq!(files(&dir), 0);
        let _ = std::fs::remove_dir(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn nobody_else_can_open_the_file() {
        use std::os::unix::fs::MetadataExt;
        let dir = folder("private");
        let (file, temp) = create_private(&dir).unwrap();
        let data = file.metadata().unwrap();
        assert_eq!(data.mode() & 0o777, 0o600);
        // Nothing is left behind when the process is killed now.
        assert_eq!(data.nlink(), 0);
        assert!(temp.is_none());
        assert_eq!(files(&dir), 0);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn files_that_an_older_process_left_are_not_in_the_way() {
        let dir = folder("left");
        for number in 0..2_000 {
            let name = format!("text-{}-{number}.tmp", std::process::id());
            std::fs::write(dir.join(name), b"old").unwrap();
        }
        let mut sink = Sink::new(0, &dir);
        sink.write_all(b"new").unwrap();
        let source = sink.finish().unwrap();
        assert_eq!(source.read(0..9).unwrap(), b"new");
        assert!(files(&dir) >= 2_000, "the old files were not touched");
        drop(source);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_that_is_gone_is_an_error_and_loses_nothing_silently() {
        let mut sink = Sink::new(4, Path::new("/nonexistent/editor"));
        sink.write_all(b"1234").unwrap();
        assert!(sink.write_all(b"5").is_err());
    }
}
