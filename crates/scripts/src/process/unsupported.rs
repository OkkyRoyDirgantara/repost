//! Systems without a proven lock: the same types, but there is never a process.

use super::{ErrorOutput, Patience};
use api_script_proto::{Frame, FrameError, Kind};
use std::convert::Infallible;
use std::fs::File;
use std::io;
use std::process::ExitStatus;
use std::time::Duration;

pub struct Helper {
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<ErrorOutput>,
    never: Infallible,
}

impl Helper {
    pub fn id(&self) -> i32 {
        match self.never {}
    }

    pub(crate) fn read_frame_before(
        &mut self,
        _patience: Patience,
        _limit: usize,
    ) -> Result<Frame, FrameError> {
        match self.never {}
    }

    pub(crate) fn has_output(&mut self, _wait: Duration) -> io::Result<bool> {
        match self.never {}
    }

    pub(crate) fn write_frame_before(
        &mut self,
        _patience: Patience,
        _kind: Kind,
        _payload: &[u8],
    ) -> io::Result<()> {
        match self.never {}
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        match self.never {}
    }

    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        match self.never {}
    }

    pub fn kill(&mut self) -> io::Result<()> {
        match self.never {}
    }
}
