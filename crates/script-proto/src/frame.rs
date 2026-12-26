use std::io::{self, Read, Write};

/// Largest payload of the frames that are exchanged before the lock is proven.
pub const MAX_HANDSHAKE: usize = 64 << 10;

/// Header size: 4 length bytes and 1 kind byte.
pub const HEADER: usize = 5;

macro_rules! kinds {
    ($($(#[$m:meta])* $name:ident = $v:literal),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub enum Kind { $($(#[$m])* $name = $v),* }
        impl Kind {
            pub fn from_u8(b: u8) -> Option<Self> {
                match b { $($v => Some(Self::$name),)* _ => None }
            }
        }
    };
}

kinds! {
    // application -> host
    /// JSON `msg::Init`
    Init = 1,
    /// Flatted text `[event, ...args]`, passed to the sandbox as is
    RawEvent = 2,
    /// JSON `msg::Execute`; consumes the body collected from `BodyChunk`
    Execute = 3,
    /// Raw bytes, appended to the pending body
    BodyChunk = 4,
    /// JSON `msg::Reply`; may consume the pending body
    Reply = 5,
    /// JSON tool request (code snippet, PAC)
    Tool = 6,
    /// JSON `handshake::Hello`: always the first frame, read only behind the lock
    Hello = 7,
    /// JSON list of attacks. Only a test build answers it, every other build stops
    Probe = 8,
    /// JSON `page::Page` for `web-host`; consumes the HTML collected from `BodyChunk`
    ShowPage = 9,
    /// Empty: `web-host` brings its window to the front
    ShowWindow = 10,
    // host -> application
    /// JSON `msg::Ready`
    Ready = 64,
    /// Flatted text `[event, ...args]` from the sandbox
    Event = 65,
    /// JSON `msg::Fault`; the host exits after this
    Fault = 66,
    /// JSON tool result
    ToolResult = 67,
    /// JSON warning produced by the prelude (missing `Intl` and similar)
    Notice = 68,
    /// Flatted text of one `execution.console` event. Separate from `Event` so
    /// that the application can throw away entries it has no room for.
    Console = 69,
    /// JSON `handshake::Locked`: the lock is on and proven, the next frame may be `Init`
    Locked = 70,
    /// JSON `handshake::Refused`; the process ends after this with code 77
    Refused = 71,
    /// JSON answer to `Probe`
    ProbeReport = 72,
    /// JSON value that a script has just put into a variable with the mark "secret"
    Secret = 73,
    /// Empty: `web-host` has put the page into its window
    PageShown = 74,
    /// Empty: the user closed the window of `web-host`; the process ends after this
    WindowClosed = 75,
    /// JSON `page::Place`: a script of the page never ends, so the next page needs a new process
    PageStuck = 76,
}

#[derive(Debug)]
pub struct Frame {
    pub kind: Kind,
    pub payload: Vec<u8>,
}

#[derive(Debug)]
pub enum FrameError {
    /// Clean end of stream between two frames.
    Eof,
    Io(io::Error),
    UnknownKind(u8),
    TooLarge {
        kind: Kind,
        len: usize,
        limit: usize,
    },
}

impl From<io::Error> for FrameError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Eof => write!(f, "end of stream"),
            Self::Io(e) => write!(f, "pipe error: {e}"),
            Self::UnknownKind(k) => write!(f, "unknown frame kind {k}"),
            Self::TooLarge { kind, len, limit } => {
                write!(
                    f,
                    "{kind:?} frame of {len} bytes is above the limit of {limit}"
                )
            }
        }
    }
}

impl std::error::Error for FrameError {}

/// Reads one frame. `limit` is asked with the kind before memory is reserved.
pub fn read_frame(r: &mut impl Read, limit: impl Fn(Kind) -> usize) -> Result<Frame, FrameError> {
    let mut head = [0u8; HEADER];
    let mut got = 0;
    while got < HEADER {
        match r.read(&mut head[got..]) {
            Ok(0) if got == 0 => return Err(FrameError::Eof),
            Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into()),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    let len = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
    let kind = Kind::from_u8(head[4]).ok_or(FrameError::UnknownKind(head[4]))?;
    let max = limit(kind);
    if len > max {
        return Err(FrameError::TooLarge {
            kind,
            len,
            limit: max,
        });
    }
    // Grow with the data that really arrives, not with the announced length.
    let mut payload = Vec::with_capacity(len.min(1 << 20));
    let n = r.take(len as u64).read_to_end(&mut payload)?;
    if n != len {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
    }
    Ok(Frame { kind, payload })
}

/// Like `read_frame`, but a frame of kind `skip` above its limit is read past
/// without storing it. The result then has an empty payload and its real size.
pub fn read_frame_or_skip(
    r: &mut impl Read,
    skip: Kind,
    limit: impl Fn(Kind) -> usize,
) -> Result<(Frame, usize), FrameError> {
    match read_frame(r, limit) {
        Ok(f) => {
            let n = f.payload.len();
            Ok((f, n))
        }
        Err(FrameError::TooLarge { kind, len, .. }) if kind == skip => {
            let n = io::copy(&mut r.take(len as u64), &mut io::sink())?;
            if n != len as u64 {
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
            }
            Ok((
                Frame {
                    kind,
                    payload: Vec::new(),
                },
                len,
            ))
        }
        Err(e) => Err(e),
    }
}

pub fn write_frame(w: &mut impl Write, kind: Kind, payload: &[u8]) -> io::Result<()> {
    let len = u32::try_from(payload.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame above 4 GiB"))?;
    let mut head = [0u8; HEADER];
    head[..4].copy_from_slice(&len.to_le_bytes());
    head[4] = kind as u8;
    w.write_all(&head)?;
    w.write_all(payload)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_limits() {
        let mut buf = Vec::new();
        write_frame(&mut buf, Kind::Event, b"abc").unwrap();
        let f = read_frame(&mut buf.as_slice(), |_| 10).unwrap();
        assert_eq!(
            (f.kind, f.payload.as_slice()),
            (Kind::Event, b"abc".as_slice())
        );
        assert!(matches!(
            read_frame(&mut buf.as_slice(), |_| 2),
            Err(FrameError::TooLarge { .. })
        ));
        assert!(matches!(
            read_frame(&mut [].as_slice(), |_| 2),
            Err(FrameError::Eof)
        ));
        assert!(matches!(
            read_frame(&mut [1, 0].as_slice(), |_| 2),
            Err(FrameError::Io(_))
        ));
        assert!(matches!(
            read_frame(&mut [0, 0, 0, 0, 99].as_slice(), |_| 2),
            Err(FrameError::UnknownKind(99))
        ));
        // Announces 4 GiB but sends nothing: must fail without a large allocation.
        assert!(read_frame(&mut [255, 255, 255, 255, 65].as_slice(), |_| usize::MAX).is_err());
    }

    /// Gives a few bytes at a time, as a pipe may do, with interruptions between them.
    struct Slowly<'a>(&'a [u8], usize, bool);

    impl Read for Slowly<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.2 = !self.2;
            if self.2 {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let n = self.1.min(buf.len()).min(self.0.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    const KINDS: [Kind; 4] = [Kind::Init, Kind::Tool, Kind::Console, Kind::Locked];

    proptest::proptest! {
        /// Whole frames arrive unchanged, and a frame that was cut is an error, never a shorter
        /// frame.
        #[test]
        fn cut_anywhere(
            frames in proptest::collection::vec((0..4usize, proptest::collection::vec(0..=255u8, 0..40)), 0..5),
            cut in 0..300usize,
            step in 1..9usize,
        ) {
            let mut bytes = Vec::new();
            let mut ends = vec![0];
            for (kind, payload) in &frames {
                write_frame(&mut bytes, KINDS[*kind], payload).unwrap();
                ends.push(bytes.len());
            }
            let cut = cut.min(bytes.len());
            let mut pipe = Slowly(&bytes[..cut], step, false);
            let whole = ends.iter().filter(|end| **end > 0 && **end <= cut).count();
            for (kind, payload) in &frames[..whole] {
                let frame = read_frame(&mut pipe, |_| 40).unwrap();
                proptest::prop_assert_eq!((frame.kind, &frame.payload), (KINDS[*kind], payload));
            }
            let is_eof = matches!(read_frame(&mut pipe, |_| 40), Err(FrameError::Eof));
            proptest::prop_assert_eq!(is_eof, ends.contains(&cut));
        }

        #[test]
        fn random_bytes(bytes in proptest::collection::vec(0..=255u8, 0..200), limit in 0..100usize) {
            let mut rest = bytes.as_slice();
            while let Ok(frame) = read_frame(&mut rest, |_| limit) {
                proptest::prop_assert!(frame.payload.len() <= limit);
            }
        }
    }
}
