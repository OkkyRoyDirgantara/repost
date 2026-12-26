//! Quit and close: the drafts go to disk before the process ends.
//!
//! "Ask to quit" comes in, an answer goes out:
//!
//! ```text
//! Cmd+Q, menu, palette   -> QuitFlow::ask(QuitBy::Command, flush)     \
//! red button             -> QuitFlow::ask(QuitBy::CloseButton, flush)  > flush, one step later
//! Dock, logout, shutdown -> QuitFlow::ask(QuitBy::System, flush)      /
//! the store has written  -> QuitFlow::flushed(saved).perform()
//! ```
//!
//! The app never asks the user, because all drafts come back (FR-APP-04). The one exception: if
//! the drafts could not be written, the quit is refused and the shell shows "Unsaved changes
//! will be lost" with "Quit anyway" ([`QuitFlow::quit_anyway`]) and Cancel.

use iced::Task;

/// Who wants the app to end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitBy {
    /// Our own Quit command: menu item, shortcut or palette.
    Command,
    /// The red button of the main window. The window setting `exit_on_close_request` must be
    /// off, or iced ends the app before the last key press is saved.
    CloseButton,
    /// macOS itself: Dock, logout, restart, shut down. It waits for an answer, and it reaches
    /// us only through [`super::install_quit_hook`].
    System,
}

/// What follows from a flush.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "call `perform`, or the app neither ends nor answers macOS"]
pub enum QuitAction {
    /// Nobody is waiting: the answer to a request that was settled already.
    Nothing,
    /// End iced's event loop. `run()` returns, so threads can be joined. One exception: if
    /// macOS asked to quit at the same moment, it gets its yes and the process ends inside
    /// AppKit, as with `AllowSystem`.
    Exit,
    /// Tell macOS to go on. The process ends inside AppKit: `run()` does not return and
    /// destructors do not run.
    AllowSystem,
    /// The drafts are not on disk, so the app stays. With `tell_system`, macOS is told that the
    /// quit (and with it a logout) is off.
    Stay { tell_system: bool },
}

impl QuitAction {
    /// Whether to show "Unsaved changes will be lost".
    pub fn stays(self) -> bool {
        matches!(self, Self::Stay { .. })
    }

    pub fn perform<Message>(self) -> Task<Message> {
        match self {
            Self::Nothing | Self::Stay { tell_system: false } => Task::none(),
            Self::Exit => {
                // A quit from macOS that crossed ours must not wait for an app that is gone.
                super::exit_started();
                iced::exit()
            }
            Self::AllowSystem => {
                super::answer_quit(true);
                Task::none()
            }
            Self::Stay { tell_system: true } => {
                super::answer_quit(false);
                Task::none()
            }
        }
    }
}

/// Remembers who is waiting for the drafts to reach the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QuitFlow {
    own: bool,
    system: bool,
}

impl QuitFlow {
    pub fn new() -> Self {
        Self::default()
    }

    /// Somebody wants to quit. The task hands `flush` to `update` one step later; the shell then
    /// gives the newest drafts to the store, asks it to flush, and calls [`Self::flushed`].
    ///
    /// One step later, because a quit from the system overtakes key presses of the same turn.
    /// While a flush is under way, a further request only joins the wait and the task is empty.
    pub fn ask<Message>(&mut self, by: QuitBy, flush: Message) -> Task<Message>
    where
        Message: Send + 'static,
    {
        if self.record(by) {
            Task::done(flush)
        } else {
            Task::none()
        }
    }

    /// `true` if a flush has to start.
    fn record(&mut self, by: QuitBy) -> bool {
        let idle = !self.is_waiting();
        match by {
            QuitBy::Command | QuitBy::CloseButton => self.own = true,
            QuitBy::System => self.system = true,
        }
        idle
    }

    /// Whether a quit waits for the flush.
    pub fn is_waiting(&self) -> bool {
        self.own || self.system
    }

    /// The store has answered. `saved` is `false` if the drafts could not be written.
    pub fn flushed(&mut self, saved: bool) -> QuitAction {
        let Self { own, system } = std::mem::take(self);
        match (saved, system, own) {
            (_, false, false) => QuitAction::Nothing,
            (true, true, _) => QuitAction::AllowSystem,
            (true, false, true) => QuitAction::Exit,
            (false, tell_system, _) => QuitAction::Stay { tell_system },
        }
    }

    /// "Quit anyway" after a refused quit. macOS was told no at that time, so the app now ends
    /// on its own.
    pub fn quit_anyway(&mut self) -> QuitAction {
        *self = Self::default();
        QuitAction::Exit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_own_quit_ends_the_event_loop_after_the_flush() {
        for by in [QuitBy::Command, QuitBy::CloseButton] {
            let mut quit = QuitFlow::new();
            assert!(quit.record(by));
            assert!(quit.is_waiting());
            assert_eq!(quit.flushed(true), QuitAction::Exit);
            assert!(!quit.is_waiting());
        }
    }

    #[test]
    fn a_quit_from_the_system_is_answered_not_exited() {
        let mut quit = QuitFlow::new();
        assert!(quit.record(QuitBy::System));
        assert_eq!(quit.flushed(true), QuitAction::AllowSystem);
        assert!(!quit.is_waiting());
    }

    #[test]
    fn requests_during_a_flush_join_the_wait() {
        let mut quit = QuitFlow::new();
        assert!(quit.record(QuitBy::Command));
        assert!(!quit.record(QuitBy::Command), "no second flush");
        assert!(!quit.record(QuitBy::System));
        // macOS is waiting too, so it gets the answer.
        assert_eq!(quit.flushed(true), QuitAction::AllowSystem);
        // The next request starts over.
        assert!(quit.record(QuitBy::CloseButton));
    }

    #[test]
    fn a_failed_flush_keeps_the_app_and_tells_a_waiting_system() {
        let mut quit = QuitFlow::new();
        assert!(quit.record(QuitBy::Command));
        let action = quit.flushed(false);
        assert_eq!(action, QuitAction::Stay { tell_system: false });
        assert!(action.stays());
        assert!(!quit.is_waiting());

        assert!(quit.record(QuitBy::System));
        assert!(!quit.record(QuitBy::Command));
        assert_eq!(quit.flushed(false), QuitAction::Stay { tell_system: true });

        // The user reads the warning and quits anyway.
        assert_eq!(quit.quit_anyway(), QuitAction::Exit);
        assert!(!QuitAction::Exit.stays());
    }

    #[test]
    fn a_late_second_answer_does_nothing() {
        let mut quit = QuitFlow::new();
        assert!(quit.record(QuitBy::System));
        assert_eq!(quit.flushed(true), QuitAction::AllowSystem);
        assert_eq!(quit.flushed(true), QuitAction::Nothing);
        assert_eq!(quit.flushed(false), QuitAction::Nothing);
    }
}
