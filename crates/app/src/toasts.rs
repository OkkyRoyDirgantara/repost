//! Short messages at the bottom of the window, some with one button such as "Undo".
//!
//! Owner: the toasts author. Times and the limit of three are the kit's.

use std::collections::HashMap;

use api_ui_kit::model::toast::{ToastId, ToastKind, Toasts};
use api_ui_kit::widget::toast::{ToastEvent, toast_layer};
use iced::Element;

use crate::effect::{Effect, Step};
use crate::private::Hidden;

/// A message to show. The text may name an item, so it stays out of debug output.
#[derive(Debug, Clone)]
pub struct New {
    pub kind: ToastKind,
    pub text: Hidden<String>,
    /// The label of the button, and what pressing it asks for.
    pub action: Option<(String, Box<Effect>)>,
}

impl New {
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            kind: ToastKind::Info,
            text: Hidden(text.into()),
            action: None,
        }
    }

    pub fn danger(text: impl Into<String>) -> Self {
        Self {
            kind: ToastKind::Danger,
            ..Self::info(text)
        }
    }

    /// Adds the one button, for example "Undo".
    #[must_use]
    pub fn action(mut self, label: impl Into<String>, effect: Effect) -> Self {
        self.action = Some((label.into(), Box::new(effect)));
        self
    }
}

#[derive(Default)]
pub struct State {
    list: Toasts,
    /// What the button of a toast does.
    actions: HashMap<ToastId, Effect>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Msg {
    Event(ToastEvent),
}

impl State {
    pub fn show(&mut self, new: New) -> ToastId {
        let id = match &new.action {
            Some((label, _)) => {
                self.list
                    .push_with_action(new.kind, new.text.into_inner(), label.clone())
            }
            None => self.list.push(new.kind, new.text.into_inner()),
        };
        if let Some((_, effect)) = new.action {
            self.actions.insert(id, *effect);
        }
        // A toast that was pushed out by a newer one sends no event.
        let shown: Vec<ToastId> = self.list.list().iter().map(|toast| toast.id).collect();
        self.actions.retain(|id, _| shown.contains(id));
        id
    }

    /// Takes away the toasts whose button asks for something that is done already.
    pub fn withdraw(&mut self, done: impl Fn(&Effect) -> bool) {
        let list = &mut self.list;
        self.actions.retain(|id, effect| {
            let stays = !done(effect);
            if !stays {
                list.dismiss(*id);
            }
            stays
        });
    }

    /// Where the messages of now end, for [`Self::dialog`].
    pub fn mark(&self) -> ToastId {
        self.list.next_id()
    }

    /// A dialog opened, or the last one closed (`None`). Messages from before it would cover
    /// its buttons in a small window, so they wait and come back afterwards.
    pub fn dialog(&mut self, opened: Option<ToastId>) {
        match opened {
            Some(before) => self.list.hold_before(before),
            None => self.list.release(),
        }
    }

    /// The texts, oldest first. Those that wait for a dialog to close count as well.
    pub fn texts(&self) -> Vec<&str> {
        self.list
            .list()
            .iter()
            .map(|toast| toast.text.as_str())
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

pub fn update(state: &mut State, msg: Msg) -> Step<Msg> {
    let Msg::Event(event) = msg;
    let (ToastEvent::Action(id) | ToastEvent::Dismiss(id) | ToastEvent::Expired(id)) = event;
    state.list.dismiss(id);
    match (state.actions.remove(&id), event) {
        (Some(effect), ToastEvent::Action(_)) => Step::effect(effect),
        _ => Step::none(),
    }
}

/// Puts the toasts above `below`. Always part of the window, so that `below` keeps its place.
pub fn layer<'a, Message: Clone + 'a>(
    below: impl Into<Element<'a, Message>>,
    state: &'a State,
    wrap: impl Fn(Msg) -> Message + 'a,
) -> Element<'a, Message> {
    toast_layer(below, &state.list, move |event| wrap(Msg::Event(event)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::CommandId;

    #[test]
    fn the_button_of_a_toast_asks_for_its_effect_once() {
        let mut state = State::default();
        let id = state
            .show(New::info("Deleted \"Orders\"").action("Undo", Effect::Command(CommandId::Undo)));
        assert_eq!(state.texts(), ["Deleted \"Orders\""]);
        let step = update(&mut state, Msg::Event(ToastEvent::Action(id)));
        assert!(matches!(
            step.effects.as_slice(),
            [Effect::Command(CommandId::Undo)]
        ));
        assert!(state.is_empty());
        let again = update(&mut state, Msg::Event(ToastEvent::Action(id)));
        assert!(again.effects.is_empty());
    }

    #[test]
    fn a_toast_that_ends_by_itself_asks_for_nothing() {
        let mut state = State::default();
        let id = state.show(New::info("x").action("Undo", Effect::Command(CommandId::Undo)));
        let step = update(&mut state, Msg::Event(ToastEvent::Expired(id)));
        assert!(step.effects.is_empty());
        assert!(state.actions.is_empty());
    }

    #[test]
    fn a_toast_that_was_pushed_out_leaves_no_action_behind() {
        let mut state = State::default();
        for _ in 0..8 {
            state.show(New::info("x").action("Undo", Effect::Command(CommandId::Undo)));
        }
        assert_eq!(state.actions.len(), state.list.list().len());
    }

    #[test]
    fn an_offer_that_is_done_already_goes_and_the_others_stay() {
        let mut state = State::default();
        state.show(New::info("a").action("Undo", Effect::Command(CommandId::Undo)));
        state.show(New::info("b").action("Redo", Effect::Command(CommandId::Redo)));
        state.show(New::info("c"));
        state.withdraw(|effect| matches!(effect, Effect::Command(CommandId::Undo)));
        assert_eq!(state.texts(), ["b", "c"]);
        assert_eq!(state.actions.len(), 1);
    }

    #[test]
    fn the_text_stays_out_of_debug_output() {
        let new = New::danger("Could not save \"my secret plan\"");
        assert!(!format!("{new:?}").contains("secret plan"));
    }
}
