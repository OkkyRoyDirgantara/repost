//! Messages between the application and its helpers, `script-host` and `web-host`.
//!
//! Wire format: `u32` little-endian payload length, one kind byte, payload.
//! Everything read from the other side is untrusted: no function here panics
//! on bad input, and every reader takes a size limit.

pub mod flatted;
pub mod frame;
pub mod handshake;
pub mod msg;
pub mod page;
#[cfg(feature = "probes")]
pub mod probes;
pub mod teleport;

pub use frame::{Frame, FrameError, Kind, read_frame, read_frame_or_skip, write_frame};
