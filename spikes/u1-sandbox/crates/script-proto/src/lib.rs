//! Messages between the application and `script-host`.
//!
//! Wire format: `u32` little-endian payload length, one kind byte, payload.
//! Everything read from the other side is untrusted: no function here panics
//! on bad input, and every reader takes a size limit.

pub mod flatted;
pub mod frame;
pub mod msg;
pub mod teleport;

pub use frame::{Frame, FrameError, Kind, read_frame, read_frame_or_skip, write_frame};
