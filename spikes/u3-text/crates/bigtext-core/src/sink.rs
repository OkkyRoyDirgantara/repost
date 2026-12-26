//! Output that starts in memory and moves to a private temporary file once it
//! grows past a limit.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::source::{Source, TempFile};

pub struct Sink {
    memory_limit: usize,
    dir: PathBuf,
    memory: Vec<u8>,
    file: Option<(File, TempFile)>,
    written: u64,
}

impl Sink {
    /// Like [`Sink::new`], for output of about `expected` bytes. Large output
    /// goes to the file at once: macOS keeps large freed blocks for a long
    /// time, and a buffer that grows to the limit leaves several of them.
    pub fn with_expected(memory_limit: usize, dir: &Path, expected: u64) -> Self {
        let limit = if expected > memory_limit as u64 {
            0
        } else {
            memory_limit
        };
        Self::new(limit, dir)
    }

    /// `dir` must be a folder only this user can read.
    pub fn new(memory_limit: usize, dir: &Path) -> Self {
        Self {
            memory_limit,
            dir: dir.to_path_buf(),
            memory: Vec::new(),
            file: None,
            written: 0,
        }
    }

    pub fn written(&self) -> u64 {
        self.written
    }

    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.written += bytes.len() as u64;
        if let Some((file, _)) = &mut self.file {
            return file.write_all(bytes);
        }
        if self.memory.len() + bytes.len() <= self.memory_limit {
            self.memory.extend_from_slice(bytes);
            return Ok(());
        }
        let (mut file, temp) = create_private(&self.dir)?;
        file.write_all(&self.memory)?;
        file.write_all(bytes)?;
        self.memory = Vec::new();
        self.file = Some((file, temp));
        Ok(())
    }

    pub fn finish(self) -> io::Result<Source> {
        match self.file {
            Some((file, temp)) => Source::from_file(file, Some(temp)),
            None => Ok(Source::from_vec(self.memory)),
        }
    }
}

fn create_private(dir: &Path) -> io::Result<(File, TempFile)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = format!(
        "body-{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let path = dir.join(name);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(&path)?;
    Ok((file, TempFile(path)))
}
