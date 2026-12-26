//! Keyboard focus: order, areas, dialogs and groups.
//!
//! iced knows focusable widgets and can go to the next one, but it has no
//! areas (`F6`), no dialog that keeps `Tab` inside, and it does not scroll to
//! what gets the focus. All moves here go through one operation that first
//! looks at the whole window and then applies the result.

mod group;
mod scope;

use iced::advanced::widget::operation::{
    Focusable, Outcome, Scrollable, scrollable::AbsoluteOffset,
};
use iced::advanced::widget::{Id, Operation, operate};
use iced::keyboard::{Event, Key, key::Named};
use iced::{Rectangle, Task, Vector};
use std::any::Any;

pub use group::{Group, group};
pub(crate) use scope::mark_trap;
pub use scope::{Area, AreaId, Trap, area, trap};

use group::GroupState;
use scope::{AreaMark, Remembered, TrapMark};

/// Focus state of a widget that is not a text field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FocusState {
    focused: bool,
    ring: bool,
}

impl FocusState {
    /// The ring is hidden after a mouse click, like in every native app.
    pub fn shows_ring(self) -> bool {
        self.focused && self.ring
    }

    pub fn is_focused(self) -> bool {
        self.focused
    }

    /// Focus after a mouse click.
    pub fn click(&mut self) {
        *self = Self {
            focused: true,
            ring: false,
        };
    }

    /// Any key press makes the ring visible.
    pub fn show_ring(&mut self) {
        self.ring = true;
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

impl Focusable for FocusState {
    fn is_focused(&self) -> bool {
        self.focused
    }

    fn focus(&mut self) {
        *self = Self {
            focused: true,
            ring: true,
        };
    }

    fn unfocus(&mut self) {
        self.clear();
    }
}

/// Where the focus should go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Move {
    Next,
    Previous,
    NextArea,
    PreviousArea,
    /// A certain area, for commands like "Show Items".
    Area(AreaId),
    /// A certain widget.
    To(Id),
    /// The first widget of the topmost dialog, or of the window.
    First,
    Clear,
}

/// The move that belongs to a key press, if any.
pub fn move_for_key(event: &Event) -> Option<Move> {
    let Event::KeyPressed {
        key: Key::Named(named),
        modifiers,
        ..
    } = event
    else {
        return None;
    };
    if modifiers.control() || modifiers.logo() || modifiers.alt() {
        return None;
    }
    Some(match (named, modifiers.shift()) {
        (Named::Tab, false) => Move::Next,
        (Named::Tab, true) => Move::Previous,
        (Named::F6, false) => Move::NextArea,
        (Named::F6, true) => Move::PreviousArea,
        _ => return None,
    })
}

/// Moves the focus. The result is the ID of the widget that had it before, so
/// a dialog can give it back when it closes.
pub fn go(to: Move) -> Task<Option<Id>> {
    operate(operation(to))
}

/// The widget that has the keyboard focus now. It always answers, with `None`
/// when nothing has the focus or the widget has no ID. An app asks this before
/// it replaces a part of the window, to give the focus back later.
pub fn current() -> Task<Option<Id>> {
    operate(Current(None))
}

struct Current(Option<Id>);

impl Operation<Option<Id>> for Current {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Option<Id>>)) {
        operate(self);
    }

    fn focusable(&mut self, id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        if state.is_focused() {
            self.0 = id.cloned();
        }
    }

    fn finish(&self) -> Outcome<Option<Id>> {
        Outcome::Some(self.0.clone())
    }
}

/// The same as [`go`], for code that drives the widget tree itself.
pub fn operation(to: Move) -> impl Operation<Option<Id>> {
    Survey {
        to,
        entries: vec![],
        areas: vec![],
        scrolls: vec![],
        path: Path::default(),
        traps: 0,
    }
}

/// One focusable widget, in tree order.
struct Entry {
    id: Option<Id>,
    focused: bool,
    bounds: Rectangle,
    area: Option<usize>,
    trap: usize,
    scrolls: Vec<usize>,
}

struct AreaInfo {
    id: AreaId,
    last: Option<Remembered>,
}

struct ScrollInfo {
    bounds: Rectangle,
    content: Rectangle,
    translation: Vector,
}

/// Position in the tree while walking it.
#[derive(Default, Clone)]
struct Path {
    areas: Vec<usize>,
    traps: Vec<usize>,
    scrolls: Vec<usize>,
    /// Set between `scrollable` and the `traverse` that enters its content.
    entering: Option<usize>,
}

impl Path {
    fn traverse(&mut self) -> Option<usize> {
        let entered = self.entering.take();
        self.scrolls.extend(entered);
        entered
    }
}

/// First pass: finds all focusable widgets and picks the target.
struct Survey {
    to: Move,
    entries: Vec<Entry>,
    areas: Vec<AreaInfo>,
    scrolls: Vec<ScrollInfo>,
    path: Path,
    traps: usize,
}

impl Operation<Option<Id>> for Survey {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Option<Id>>)) {
        let entered = self.path.traverse();
        operate(self);
        if entered.is_some() {
            self.path.scrolls.pop();
        }
    }

    fn scrollable(
        &mut self,
        _id: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        self.path.entering = Some(self.scrolls.len());
        self.scrolls.push(ScrollInfo {
            bounds,
            content,
            translation,
        });
    }

    fn focusable(&mut self, id: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
        self.entries.push(Entry {
            id: id.cloned(),
            focused: state.is_focused(),
            bounds,
            area: self.path.areas.last().copied(),
            trap: self.path.traps.last().copied().unwrap_or(0),
            scrolls: self.path.scrolls.clone(),
        });
    }

    fn custom(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Any) {
        if let Some(mark) = state.downcast_mut::<AreaMark>() {
            if mark.enter {
                self.path.areas.push(self.areas.len());
                self.areas.push(AreaInfo {
                    id: mark.id,
                    last: mark.last.clone(),
                });
            } else {
                self.path.areas.pop();
            }
        } else if let Some(mark) = state.downcast_mut::<TrapMark>() {
            if mark.enter {
                self.traps += 1;
                self.path.traps.push(self.traps);
            } else {
                self.path.traps.pop();
            }
        } else if let Some(group) = state.downcast_mut::<GroupState>()
            && let Move::To(id) = &self.to
        {
            // Lets a widget inside a group be focused by its ID.
            group.expose(id);
        }
    }

    fn finish(&self) -> Outcome<Option<Id>> {
        let target = self.target();
        let previous = self
            .entries
            .iter()
            .find(|e| e.focused)
            .and_then(|e| e.id.clone());
        let leaving = self.entries.iter().position(|e| e.focused).and_then(|at| {
            let area = self.entries[at].area?;
            Some((area, self.remember(at, area)))
        });
        let arriving = target.and_then(|at| {
            let area = self.entries[at].area?;
            Some((area, self.remember(at, area)))
        });
        // Nothing to go to: leave everything as it is.
        if target.is_none() && self.to != Move::Clear {
            return Outcome::Some(previous);
        }
        Outcome::Chain(Box::new(Apply {
            target,
            expose: match &self.to {
                Move::To(id) => Some(id.clone()),
                _ => None,
            },
            scrolls: target.map(|at| self.reveal(at)).unwrap_or_default(),
            areas: [leaving, arriving],
            previous,
            entry: 0,
            area: 0,
            scroll: 0,
        }))
    }
}

impl Survey {
    fn remember(&self, at: usize, area: usize) -> Remembered {
        let index = self.entries[..at]
            .iter()
            .filter(|e| e.area == Some(area))
            .count();
        Remembered {
            id: self.entries[at].id.clone(),
            index,
        }
    }

    fn target(&self) -> Option<usize> {
        // Only the topmost dialog takes part. The last one found is on top.
        let open: Vec<usize> = (0..self.entries.len())
            .filter(|i| self.entries[*i].trap == self.traps)
            .collect();
        let current = open.iter().position(|i| self.entries[*i].focused);
        match &self.to {
            Move::Clear => None,
            Move::First => open.first().copied(),
            Move::To(id) => open
                .iter()
                .copied()
                .find(|i| self.entries[*i].id.as_ref() == Some(id)),
            Move::Next | Move::Previous => {
                let forward = self.to == Move::Next;
                // Nothing focused in the window: start in the area used last.
                crate::model::nav::cycle(current, open.len(), forward).map(|i| open[i])
            }
            Move::NextArea | Move::PreviousArea => {
                let mut order: Vec<AreaId> = open
                    .iter()
                    .filter_map(|i| self.entries[*i].area.map(|a| self.areas[a].id))
                    .collect();
                order.sort_unstable();
                order.dedup();
                let here = current
                    .and_then(|i| self.entries[open[i]].area)
                    .and_then(|a| order.iter().position(|id| *id == self.areas[a].id));
                let next = crate::model::nav::cycle(here, order.len(), self.to == Move::NextArea)?;
                self.in_area(&open, order[next])
            }
            Move::Area(id) => self.in_area(&open, *id),
        }
    }

    /// The widget used last in an area, or its first one.
    fn in_area(&self, open: &[usize], id: AreaId) -> Option<usize> {
        let is_here = |i: &usize| {
            self.entries[*i]
                .area
                .is_some_and(|a| self.areas[a].id == id)
        };
        let inside: Vec<usize> = open.iter().copied().filter(is_here).collect();
        let last = self
            .areas
            .iter()
            .filter(|a| a.id == id)
            .find_map(|a| a.last.as_ref());
        let known = last.and_then(|last| match &last.id {
            Some(id) => inside
                .iter()
                .copied()
                .find(|i| self.entries[*i].id.as_ref() == Some(id)),
            None => inside.get(last.index).copied(),
        });
        known.or_else(|| inside.first().copied())
    }

    /// How far each scroll area around the target has to move.
    fn reveal(&self, at: usize) -> Vec<(usize, AbsoluteOffset)> {
        /// Room for a focus ring outside the widget.
        const MARGIN: f32 = 6.0;
        let entry = &self.entries[at];
        let mut bounds = entry.bounds;
        let mut moves = Vec::new();
        for &index in entry.scrolls.iter().rev() {
            let ScrollInfo {
                bounds: view,
                content,
                translation,
            } = &self.scrolls[index];
            let seen = *view + *translation;
            let axis = |start: f32, length: f32, from: f32, size: f32, limit: f32| {
                let (low, high) = (start - MARGIN, start + length + MARGIN);
                if low < from || length + 2.0 * MARGIN > size {
                    (low - from).max(-limit)
                } else {
                    (high - (from + size)).max(0.0)
                }
            };
            let x = if content.width > view.width {
                axis(bounds.x, bounds.width, seen.x, seen.width, translation.x)
            } else {
                0.0
            };
            let y = if content.height > view.height {
                axis(bounds.y, bounds.height, seen.y, seen.height, translation.y)
            } else {
                0.0
            };
            if x != 0.0 || y != 0.0 {
                moves.push((index, AbsoluteOffset { x, y }));
            }
            bounds = bounds - *translation - Vector::new(x, y);
        }
        moves
    }
}

/// Second pass: focuses the target, scrolls to it and updates the areas.
struct Apply {
    target: Option<usize>,
    /// Has to be repeated here, because a group forgets it between the passes.
    expose: Option<Id>,
    scrolls: Vec<(usize, AbsoluteOffset)>,
    areas: [Option<(usize, Remembered)>; 2],
    previous: Option<Id>,
    entry: usize,
    area: usize,
    scroll: usize,
}

impl Operation<Option<Id>> for Apply {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Option<Id>>)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        _id: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        _translation: Vector,
        state: &mut dyn Scrollable,
    ) {
        if let Some((_, by)) = self.scrolls.iter().find(|(index, _)| *index == self.scroll) {
            state.scroll_by(*by, bounds, content);
        }
        self.scroll += 1;
    }

    fn focusable(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        if self.target == Some(self.entry) {
            state.focus();
        } else if state.is_focused() {
            state.unfocus();
        }
        self.entry += 1;
    }

    fn custom(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Any) {
        if let Some(mark) = state.downcast_mut::<AreaMark>()
            && mark.enter
        {
            for (area, last) in self.areas.iter().flatten() {
                if *area == self.area {
                    mark.last = Some(last.clone());
                }
            }
            self.area += 1;
        } else if let (Some(group), Some(id)) = (state.downcast_mut::<GroupState>(), &self.expose) {
            group.expose(id);
        }
    }

    fn finish(&self) -> Outcome<Option<Id>> {
        Outcome::Some(self.previous.clone())
    }
}

/// Runs a small operation on part of the tree and returns its result.
pub(crate) fn inspect<O: Operation>(mut op: O, run: impl FnOnce(&mut dyn Operation)) -> O {
    run(&mut op);
    op
}

/// The dialogs and menus that lie over the window, for the harness.
#[cfg(feature = "testkit")]
#[derive(Default)]
pub(crate) struct Layers {
    path: Vec<usize>,
    pub count: usize,
    /// What has the focus, and in which layer. 0 is the window itself.
    pub focused: Vec<(usize, Option<Id>)>,
}

#[cfg(feature = "testkit")]
impl Operation for Layers {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn focusable(&mut self, id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        if state.is_focused() {
            let layer = self.path.last().copied().unwrap_or(0);
            self.focused.push((layer, id.cloned()));
        }
    }

    fn custom(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Any) {
        if let Some(mark) = state.downcast_mut::<TrapMark>() {
            if mark.enter {
                self.count += 1;
                self.path.push(self.count);
            } else {
                self.path.pop();
            }
        }
    }
}

/// Lists the focusable widgets below a point in the tree.
#[derive(Default)]
pub(crate) struct List {
    pub ids: Vec<Option<Id>>,
    pub focused: Option<usize>,
}

impl Operation for List {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn focusable(&mut self, id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        if state.is_focused() {
            self.focused = Some(self.ids.len());
        }
        self.ids.push(id.cloned());
    }
}
