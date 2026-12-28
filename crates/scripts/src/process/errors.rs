//! The error output of the process. It holds no values of a script, but the process may be in the
//! hands of one, so what comes out of it is limited and cleaned.

use std::fs::File;
use std::io::{self, Read};

/// Bytes that are passed on. More is read and thrown away, so that the process never waits.
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
const LIMIT: usize = 4 << 10;

pub struct ErrorOutput {
    pipe: File,
    left: usize,
}

impl ErrorOutput {
    #[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
    pub(super) fn new(pipe: File) -> Self {
        Self { pipe, left: LIMIT }
    }

    /// Waits for the end of the process and returns what it wrote, at most 4 KB.
    pub fn text(mut self) -> String {
        let mut bytes = Vec::new();
        let _ = self.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// Printable ASCII and line ends only: escape sequences could change a terminal.
fn clean(byte: &mut u8) {
    if !(byte.is_ascii_graphic() || matches!(byte, b' ' | b'\n')) {
        *byte = b'?';
    }
}

impl Read for ErrorOutput {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        while self.left == 0 {
            match self.pipe.read(&mut [0; 4096]) {
                Ok(0) => return Ok(0),
                Err(e) if e.kind() != io::ErrorKind::Interrupted => return Err(e),
                _ => {}
            }
        }
        let room = buf.len().min(self.left);
        let n = self.pipe.read(&mut buf[..room])?;
        self.left -= n;
        buf[..n].iter_mut().for_each(clean);
        Ok(n)
    }
}

#[cfg(all(test, target_os = "macos"))]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::super::Helper;
    use std::ffi::OsStr;
    use std::path::Path;

    #[test]
    fn a_flood_is_cut_and_cleaned() {
        let script = "printf '\\033[31mred\\007\\n' >&2; head -c 3000000 /dev/zero >&2; echo end";
        let args = ["-c", script].map(OsStr::new);
        let mut shell = Helper::spawn(Path::new("/bin/sh"), &args).unwrap();
        let text = shell.stderr.take().unwrap().text();
        assert!(text.starts_with("?[31mred?\n????"), "{text}");
        assert_eq!(text.len(), 4 << 10);
        // It was read to the end, so the process could finish.
        assert!(shell.wait().unwrap().success());
    }
}
