//! The strip at the top: Back, Forward, Home, the search box and Settings (ui-spec
//! section 3).
//!
//! The strip is also the title bar; `app.rs` wraps it for that, so its empty parts drag the
//! window. Back and Forward walk through the tabs that were shown, as in a browser.

use api_ui_kit::layout::{Center, Element, Fill, Padding, boxed, row};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::tokens::{metric, size};
use api_ui_kit::widget::button::icon_button;
use api_ui_kit::widget::label::{icon, label};
use api_ui_kit::widget::pressable::{Look, pressable};
use api_ui_kit::widget::tabs::TabEvent;
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::{font, icon as icons};

use crate::commands::{self, CommandId, Os};
use crate::effect::{Effect, Step};
use crate::tabs;

pub const BACK: &str = "header-back";
pub const FORWARD: &str = "header-forward";
pub const HOME: &str = "header-home";
pub const SEARCH: &str = "header-search";
pub const SETTINGS: &str = "header-settings";

/// The search box is this wide while the window has room for it, and never narrower than the
/// other.
pub const SEARCH_WIDTH: f32 = 420.0;
const SEARCH_LEAST: f32 = 240.0;
/// The room for Back, Forward and Home.
const BUTTONS: f32 = 146.0;
/// The button of the workspace is never wider. A longer name ends in dots.
const WORKSPACE: f32 = 180.0;
const GAP: f32 = 4.0;
/// The room at the two ends of the strip.
const SIDE: f32 = 12.0;
/// How many tabs Back remembers.
const TRAIL: usize = 50;

/// The tabs that were shown, oldest first, and where in that list the user is.
#[derive(Debug, Default)]
pub struct State {
    trail: Vec<TabId>,
    at: usize,
    /// Back or Forward was pressed: the tab it goes to, and the tab that was shown then.
    /// The tabs switch one step later, and until then the old tab is not a new visit.
    step: Option<(TabId, Option<TabId>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Msg {
    Back,
    Forward,
    /// Show the start page, or go back to the tabs.
    Home(bool),
    Search,
    Settings,
}

impl State {
    pub fn can_go_back(&self) -> bool {
        self.at > 0 && !self.trail.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        self.at + 1 < self.trail.len()
    }

    /// Called after every message with the tab that is shown now. `open` says whether a
    /// tab still exists: a closed tab leaves the list.
    pub fn saw(&mut self, active: Option<TabId>, open: impl Fn(TabId) -> bool) {
        let mut kept: Vec<TabId> = Vec::with_capacity(self.trail.len());
        let mut at = 0;
        for (index, tab) in self.trail.iter().copied().enumerate() {
            // Closing the tab between two visits of the same tab leaves one visit.
            if open(tab) && kept.last() != Some(&tab) {
                kept.push(tab);
            }
            if index <= self.at {
                at = kept.len().saturating_sub(1);
            }
        }
        self.trail = kept;
        self.at = at;
        if self.step.is_some_and(|(to, _)| !open(to)) {
            self.step = None;
        }
        let Some(active) = active else {
            return;
        };
        if let Some((to, from)) = self.step {
            if active == to {
                self.step = None;
                return;
            }
            if Some(active) == from {
                // The switch has not happened yet.
                return;
            }
            // The user went somewhere else in between.
            self.step = None;
        }
        if self.trail.get(self.at) == Some(&active) {
            return;
        }
        // A new visit: what lay ahead is forgotten, as in a browser.
        self.trail.truncate(self.at + 1);
        self.trail.push(active);
        if self.trail.len() > TRAIL {
            let over = self.trail.len() - TRAIL;
            self.trail.drain(..over);
        }
        self.at = self.trail.len().saturating_sub(1);
    }

    fn go(&mut self, forward: bool, active: Option<TabId>) -> Option<TabId> {
        let at = if forward {
            self.at.checked_add(1)?
        } else {
            self.at.checked_sub(1)?
        };
        let to = *self.trail.get(at)?;
        self.at = at;
        self.step = Some((to, active));
        Some(to)
    }
}

/// `active` is the tab that is shown now.
pub fn update(state: &mut State, msg: Msg, active: Option<TabId>) -> Step<Msg> {
    match msg {
        Msg::Back | Msg::Forward => match state.go(msg == Msg::Forward, active) {
            // The tabs come to the front again if the start page lay over them.
            Some(tab) => Step::effect(Effect::Home(false))
                .with(Effect::Tabs(tabs::Msg::Strip(TabEvent::Activate(tab)))),
            None => Step::none(),
        },
        Msg::Home(on) => Step::effect(Effect::Home(on)),
        Msg::Search => Step::effect(Effect::Command(CommandId::Search)),
        Msg::Settings => Step::effect(Effect::Command(CommandId::Settings)),
    }
}

/// How wide the search box and the button of the workspace may get, in a window of this
/// width. The two sides of the strip are equal, so that the box stays in the middle.
fn widths(window: f32, inset: f32) -> (f32, f32) {
    let left = inset.max(SIDE) + BUTTONS + GAP;
    let search = (window - 2.0 * (left + WORKSPACE)).clamp(SEARCH_LEAST, SEARCH_WIDTH);
    let side = (window - search) / 2.0;
    (search, (side - left - GAP).clamp(0.0, WORKSPACE))
}

/// `inset` is where Back starts, from the left edge of the window: behind the window buttons
/// of the system. `picker` makes the button of the workspace, at most as wide as it is told.
pub fn view<'a, Message: 'a>(
    state: &State,
    home: bool,
    inset: f32,
    window: f32,
    picker: impl FnOnce(f32) -> Element<'a, Message>,
    wrap: impl Fn(Msg) -> Message + Copy + 'a,
) -> Element<'a, Message> {
    let (search_width, workspace) = widths(window, inset);
    let home_button = pressable(
        row![
            icon(icons::HOUSE, 15.0),
            label("Home").font(font::UI_MEDIUM)
        ]
        .spacing(6)
        .align_y(Center),
    )
    .id(HOME)
    .height(28)
    .padding([0, 8])
    .on_press(Msg::Home(!home))
    .look(move |t, s| Look {
        background: if home {
            Some(t.panel)
        } else {
            s.hovered.then_some(t.hover_ground)
        },
        edge: None,
        text: Some(t.text),
    });
    // A button without a message looks disabled and takes no press.
    let step = |id: &'static str, code: char, tip: &'static str, message: Option<Msg>| {
        let mut button = icon_button(code, 16.0, true).id(id);
        if let Some(message) = message {
            button = button.on_press(message);
        }
        tooltip(button, tip)
    };
    let buttons = row![
        step(
            BACK,
            icons::CHEVRON_LEFT,
            "Back",
            state.can_go_back().then_some(Msg::Back)
        ),
        step(
            FORWARD,
            icons::CHEVRON_RIGHT,
            "Forward",
            state.can_go_forward().then_some(Msg::Forward)
        ),
        home_button
    ]
    .spacing(GAP)
    .align_y(Center);
    let left = row![Element::from(buttons).map(wrap), picker(workspace)]
        .spacing(GAP)
        .align_y(Center);
    let shortcut = commands::command(CommandId::Search)
        .shortcut_label(Os::CURRENT)
        .unwrap_or_default();
    let search = pressable(
        row![
            icon(icons::SEARCH, 14.0).muted(),
            label("Search").muted().fill(),
            label(shortcut).size(size::TINY).muted()
        ]
        .spacing(8)
        .align_y(Center),
    )
    .id(SEARCH)
    .width(search_width)
    .height(metric::CONTROL)
    .padding([0, 10])
    .on_press(Msg::Search)
    .look(|t, _| Look {
        background: Some(t.panel),
        edge: Some(t.border_control),
        text: Some(t.text),
    });
    let settings = tooltip(
        icon_button(icons::SLIDERS_HORIZONTAL, 16.0, true)
            .id(SETTINGS)
            .on_press(Msg::Settings),
        commands::command(CommandId::Settings).tooltip(Os::CURRENT),
    );
    row![
        boxed(left)
            .width(Fill)
            .padding(Padding::ZERO.left((inset - SIDE).max(0.0))),
        Element::from(search).map(wrap),
        boxed(Element::from(settings).map(wrap)).align_right(Fill),
    ]
    .padding([0.0, SIDE])
    .height(metric::HEADER)
    .align_y(Center)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: TabId = TabId(1);
    const B: TabId = TabId(2);
    const C: TabId = TabId(3);

    fn visit(state: &mut State, tabs: &[TabId]) {
        for tab in tabs {
            state.saw(Some(*tab), |_| true);
        }
    }

    #[test]
    fn the_search_box_gives_way_before_the_workspace_does() {
        // A wide window has room for both, and the smallest one still shows a short name.
        assert_eq!(widths(1_440.0, 80.0), (SEARCH_WIDTH, WORKSPACE));
        let (search, workspace) = widths(960.0, 80.0);
        assert!((SEARCH_LEAST..SEARCH_WIDTH).contains(&search), "{search}");
        assert!(workspace >= 125.0, "{workspace}");
        assert!(2.0 * (80.0 + BUTTONS + 2.0 * GAP + workspace) + search <= 960.0);
    }

    /// Presses Back or Forward and lets the tabs follow one step later.
    fn press(state: &mut State, msg: Msg, active: TabId) -> Option<TabId> {
        let step = update(state, msg, Some(active));
        let to = step.effects.iter().find_map(|effect| match effect {
            Effect::Tabs(tabs::Msg::Strip(TabEvent::Activate(tab))) => Some(*tab),
            _ => None,
        });
        // The old tab is still shown for one message.
        state.saw(Some(active), |_| true);
        if let Some(to) = to {
            state.saw(Some(to), |_| true);
        }
        to
    }

    #[test]
    fn back_and_forward_walk_through_the_tabs_that_were_shown() {
        let mut state = State::default();
        assert!(!state.can_go_back() && !state.can_go_forward());
        visit(&mut state, &[A, B, C]);
        assert!(state.can_go_back() && !state.can_go_forward());

        assert_eq!(press(&mut state, Msg::Back, C), Some(B));
        assert_eq!(press(&mut state, Msg::Back, B), Some(A));
        assert!(!state.can_go_back());
        assert_eq!(press(&mut state, Msg::Back, A), None);
        assert_eq!(press(&mut state, Msg::Forward, A), Some(B));
        assert_eq!(press(&mut state, Msg::Forward, B), Some(C));
        assert!(!state.can_go_forward());
    }

    #[test]
    fn a_new_visit_forgets_what_lay_ahead() {
        let mut state = State::default();
        visit(&mut state, &[A, B]);
        assert_eq!(press(&mut state, Msg::Back, B), Some(A));
        visit(&mut state, &[C]);
        assert!(!state.can_go_forward());
        assert_eq!(press(&mut state, Msg::Back, C), Some(A));
    }

    #[test]
    fn the_same_tab_twice_is_one_visit() {
        let mut state = State::default();
        visit(&mut state, &[A, A, A]);
        assert!(!state.can_go_back());
    }

    #[test]
    fn a_closed_tab_leaves_the_list() {
        let mut state = State::default();
        visit(&mut state, &[A, B, A, C]);
        // B is closed: the two visits of A around it are one now.
        state.saw(Some(C), |tab| tab != B);
        assert_eq!(press(&mut state, Msg::Back, C), Some(A));
        assert!(!state.can_go_back());
    }

    #[test]
    fn closing_the_tab_that_is_shown_keeps_the_place_before_it() {
        let mut state = State::default();
        visit(&mut state, &[A, B, C]);
        // C is closed and the tabs show B.
        state.saw(Some(B), |tab| tab != C);
        assert!(!state.can_go_forward());
        assert_eq!(press(&mut state, Msg::Back, B), Some(A));
    }

    #[test]
    fn a_step_to_a_tab_that_was_closed_meanwhile_is_dropped() {
        let mut state = State::default();
        visit(&mut state, &[A, B]);
        let step = update(&mut state, Msg::Back, Some(B));
        assert_eq!(step.effects.len(), 2);
        // A is closed before the tabs switched.
        state.saw(Some(B), |tab| tab != A);
        assert!(!state.can_go_back());
        // B is a visit again, not a step that never landed.
        visit(&mut state, &[C]);
        assert_eq!(press(&mut state, Msg::Back, C), Some(B));
    }

    #[test]
    fn the_list_has_an_end() {
        let mut state = State::default();
        for index in 0..200 {
            state.saw(Some(TabId(index)), |_| true);
        }
        assert_eq!(state.trail.len(), TRAIL);
        assert_eq!(state.trail.last(), Some(&TabId(199)));
    }
}
