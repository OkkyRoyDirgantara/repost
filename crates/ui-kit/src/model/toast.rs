//! Short messages at the bottom of the window (ui-spec sections 4 and 9).

use std::time::Duration;

/// How long a message without a button stays.
pub const LIFE: Duration = Duration::from_secs(5);
/// How long a message with a button stays: "Undo" after deleting is offered
/// for 10 seconds.
pub const LIFE_WITH_ACTION: Duration = Duration::from_secs(10);
/// More messages than this push the oldest one out. A message with a button
/// stays as long as one without a button can go instead.
pub const MAX_SHOWN: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ToastId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub id: ToastId,
    pub kind: ToastKind,
    pub text: String,
    /// Text of the button, for example "Undo".
    pub action: Option<String>,
    /// Time on screen. The clock stops while the mouse or the focus is on it.
    pub life: Duration,
}

/// The messages that are on screen, oldest first.
#[derive(Debug, Clone, Default)]
pub struct Toasts {
    list: Vec<Toast>,
    next: u64,
    /// Messages with a lower number wait and are not drawn.
    held: u64,
}

impl Toasts {
    pub fn list(&self) -> &[Toast] {
        &self.list
    }

    /// The messages that are drawn: all but those that wait.
    pub fn shown(&self) -> impl Iterator<Item = &Toast> {
        self.list.iter().filter(|toast| toast.id.0 >= self.held)
    }

    /// The number that the next message gets, for [`Self::hold_before`].
    pub fn next_id(&self) -> ToastId {
        ToastId(self.next)
    }

    /// Lets the messages before `id` wait while a dialog is open, so that they do not
    /// cover its buttons. Those that come later are drawn above it.
    pub fn hold_before(&mut self, id: ToastId) {
        self.held = id.0;
    }

    /// The dialog has closed: the messages that waited are drawn again, for their full time.
    pub fn release(&mut self) {
        self.held = 0;
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Shows a message for [`LIFE`].
    pub fn push(&mut self, kind: ToastKind, text: impl Into<String>) -> ToastId {
        self.add(kind, text.into(), None)
    }

    /// Shows a message with a button for [`LIFE_WITH_ACTION`].
    pub fn push_with_action(
        &mut self,
        kind: ToastKind,
        text: impl Into<String>,
        action: impl Into<String>,
    ) -> ToastId {
        self.add(kind, text.into(), Some(action.into()))
    }

    fn add(&mut self, kind: ToastKind, text: String, action: Option<String>) -> ToastId {
        let id = ToastId(self.next);
        self.next += 1;
        let life = if action.is_some() {
            LIFE_WITH_ACTION
        } else {
            LIFE
        };
        self.list.push(Toast {
            id,
            kind,
            text,
            action,
            life,
        });
        if self.list.len() > MAX_SHOWN {
            // "Undo" is promised for its full time, so plain messages go
            // first. The new message itself is never the one that goes.
            let newest = self.list.len() - 1;
            let plain = self.list[..newest]
                .iter()
                .position(|toast| toast.action.is_none());
            self.list.remove(plain.unwrap_or(0));
        }
        id
    }

    /// Takes a message away: its time is over, its button or its close button
    /// was pressed. Returns it, so the caller can tell which one it was.
    pub fn dismiss(&mut self, id: ToastId) -> Option<Toast> {
        let at = self.list.iter().position(|t| t.id == id)?;
        Some(self.list.remove(at))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn undo_is_offered_for_ten_seconds_and_plain_messages_for_five() {
        let mut toasts = Toasts::default();
        let plain = toasts.push(ToastKind::Success, "Saved");
        let undo = toasts.push_with_action(ToastKind::Info, "Deleted \"Login\"", "Undo");
        assert_eq!(toasts.list()[0].life, Duration::from_secs(5));
        assert_eq!(toasts.list()[1].life, Duration::from_secs(10));
        assert_eq!(
            toasts.dismiss(undo).unwrap().action.as_deref(),
            Some("Undo")
        );
        assert_eq!(toasts.dismiss(undo), None);
        assert_eq!(toasts.list().len(), 1);
        assert_eq!(toasts.list()[0].id, plain);
    }

    #[test]
    fn a_fourth_message_pushes_the_oldest_out_and_ids_are_not_reused() {
        let mut toasts = Toasts::default();
        let ids: Vec<ToastId> = (0..4)
            .map(|i| toasts.push(ToastKind::Info, format!("{i}")))
            .collect();
        let shown: Vec<ToastId> = toasts.list().iter().map(|t| t.id).collect();
        assert_eq!(shown, ids[1..]);
        toasts.dismiss(ids[3]);
        assert_ne!(toasts.push(ToastKind::Info, "again"), ids[3]);
    }

    #[test]
    fn messages_wait_while_a_dialog_is_open_and_later_ones_do_not() {
        let mut toasts = Toasts::default();
        let undo = toasts.push_with_action(ToastKind::Info, "Imported \"Shop\"", "Undo");
        let mark = toasts.next_id();
        toasts.hold_before(mark);
        assert_eq!(toasts.shown().count(), 0);
        assert!(!toasts.is_empty());
        let copied = toasts.push(ToastKind::Info, "Copied");
        assert_eq!(copied, mark);
        let shown: Vec<ToastId> = toasts.shown().map(|t| t.id).collect();
        assert_eq!(shown, [copied]);
        toasts.release();
        let shown: Vec<ToastId> = toasts.shown().map(|t| t.id).collect();
        assert_eq!(shown, [undo, copied]);
    }

    #[test]
    fn plain_messages_go_before_a_message_with_a_button() {
        let mut toasts = Toasts::default();
        let undo = toasts.push_with_action(ToastKind::Info, "Deleted \"Login\"", "Undo");
        let saved: Vec<ToastId> = (0..5)
            .map(|_| toasts.push(ToastKind::Success, "Saved"))
            .collect();
        let shown: Vec<ToastId> = toasts.list().iter().map(|t| t.id).collect();
        assert_eq!(shown, [undo, saved[3], saved[4]]);

        // Only messages with buttons: the oldest goes, never the new one.
        let mut toasts = Toasts::default();
        let ids: Vec<ToastId> = (0..4)
            .map(|i| toasts.push_with_action(ToastKind::Info, format!("{i}"), "Undo"))
            .collect();
        let shown: Vec<ToastId> = toasts.list().iter().map(|t| t.id).collect();
        assert_eq!(shown, ids[1..]);
        let plain = toasts.push(ToastKind::Info, "plain");
        let shown: Vec<ToastId> = toasts.list().iter().map(|t| t.id).collect();
        assert_eq!(shown, [ids[2], ids[3], plain]);
    }
}
