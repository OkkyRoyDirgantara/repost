//! Light, dark, or what the system shows.
//!
//! With "System" the window gets no theme of its own, so iced lets it follow macOS and takes
//! its built-in light or dark theme. The kit chooses its colours by "is it dark", so its
//! palette holds in both. Never give the window a fixed theme for "System": a window with a
//! fixed look is no longer told when the system changes.

use api_core::error::AppError;
use api_core::settings::Theme as Choice;
use api_store::StoreHandle;
use api_ui_kit::theme as kit;
use iced::theme::Mode;
use iced::{Subscription, Task, Theme};

use crate::store;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    pub choice: Choice,
    /// What the system shows. Only "System" looks at it.
    pub system: Mode,
    /// Choices of this window that the store has not answered yet.
    writing: u32,
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// The system changed between light and dark, or told us at the start what it shows.
    System(Mode),
    Stored(Result<(), AppError>),
}

impl State {
    pub fn new(choice: Choice) -> Self {
        Self {
            choice,
            system: Mode::None,
            writing: 0,
        }
    }

    /// The theme for the window. `None` lets it follow the system.
    pub fn for_window(&self) -> Option<Theme> {
        match self.choice {
            Choice::System => None,
            Choice::Light => Some(kit::light()),
            Choice::Dark => Some(kit::dark()),
        }
    }

    /// The theme that is on the screen now. With "System" it is the one iced takes itself.
    pub fn shown(&self) -> Theme {
        self.for_window().unwrap_or(match self.system {
            Mode::Dark => Theme::Dark,
            Mode::Light | Mode::None => Theme::Light,
        })
    }

    pub fn is_dark(&self) -> bool {
        self.shown().extended_palette().is_dark
    }
}

/// Asks what the system shows now.
pub fn ask_system() -> Task<Msg> {
    iced::system::theme().map(Msg::System)
}

/// Tells when the system changes while the app runs.
pub fn subscription() -> Subscription<Msg> {
    iced::system::theme_changes().map(Msg::System)
}

/// The user chose a theme: it shows at once and is written to the settings.
pub fn choose(state: &mut State, choice: Choice, store: &StoreHandle) -> Task<Msg> {
    state.choice = choice;
    state.writing = state.writing.saturating_add(1);
    store::ask(
        store.update_settings(move |settings| settings.ui.theme = choice),
        |answer| Msg::Stored(answer.map(|_| ())),
    )
}

/// Returns an error that the top level has to show.
pub fn update(state: &mut State, msg: Msg) -> Option<AppError> {
    match msg {
        Msg::System(mode) => {
            state.system = mode;
            None
        }
        Msg::Stored(answer) => {
            state.writing = state.writing.saturating_sub(1);
            answer.err()
        }
    }
}

/// The settings were read again after they changed, here or in another place. A choice of
/// this window that is still on its way to the store is newer than what was read.
pub fn stored(state: &mut State, choice: Choice) {
    if state.writing == 0 {
        state.choice = choice;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use api_ui_kit::theme::tokens;

    #[test]
    fn system_leaves_the_window_free_and_still_gets_the_palette_of_the_kit() {
        let mut state = State::new(Choice::System);
        assert!(state.for_window().is_none());
        assert_eq!(*tokens(&state.shown()), *tokens(&kit::light()));
        assert_eq!(update(&mut state, Msg::System(Mode::Dark)), None);
        assert!(state.for_window().is_none());
        assert!(state.is_dark());
        assert_eq!(*tokens(&state.shown()), *tokens(&kit::dark()));
        update(&mut state, Msg::System(Mode::Light));
        assert!(!state.is_dark());
    }

    #[test]
    fn a_fixed_choice_does_not_look_at_the_system() {
        let mut state = State::new(Choice::Dark);
        update(&mut state, Msg::System(Mode::Light));
        assert!(state.is_dark());
        state.choice = Choice::Light;
        update(&mut state, Msg::System(Mode::Dark));
        assert!(!state.is_dark());
    }
}
