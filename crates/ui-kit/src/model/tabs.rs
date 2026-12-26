//! Tabs of the work area: preview, permanent, dirty (ui-spec section 5).

/// Stable identity of a tab. Never reused while the app runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub id: TabId,
    /// The item shown in the tab, for example a request ID.
    pub item: String,
    pub title: String,
    /// Method for the chip. Other pages use an icon.
    pub method: Option<String>,
    pub preview: bool,
    pub dirty: bool,
    pub conflict: bool,
    pub sending: bool,
}

/// What to do when a tab should close.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Close {
    /// The tab was removed.
    Closed(Tab),
    /// It has unsaved changes. Ask first, then call `discard`.
    Ask(TabId),
    Unknown,
}

/// How many closed tabs are remembered (ui-spec section 5).
pub const CLOSED_MAX: usize = 20;

#[derive(Debug, Clone, Default)]
pub struct Tabs {
    list: Vec<Tab>,
    /// Tabs by last use, the active one last.
    recent: Vec<TabId>,
    next: u64,
    /// Tabs that were closed, the newest last. One entry for each item.
    closed: Vec<Tab>,
}

impl Tabs {
    /// No tabs yet, and the first one gets this number. For a strip that takes the place of
    /// another, so that nothing meant for an old tab reaches a new one.
    pub fn numbered_from(next: u64) -> Self {
        Self {
            next,
            ..Self::default()
        }
    }

    /// The number of the next tab.
    pub fn next_number(&self) -> u64 {
        self.next
    }

    pub fn list(&self) -> &[Tab] {
        &self.list
    }

    pub fn active(&self) -> Option<TabId> {
        self.recent.last().copied()
    }

    pub fn get(&self, id: TabId) -> Option<&Tab> {
        self.list.iter().find(|t| t.id == id)
    }

    fn get_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.list.iter_mut().find(|t| t.id == id)
    }

    /// Opens an item. One click opens a preview, two clicks a permanent tab.
    /// An item that is already open is activated instead.
    pub fn open(&mut self, item: &str, title: &str, method: Option<&str>, preview: bool) -> TabId {
        // It is open again, so it is no longer "recently closed".
        self.closed.retain(|t| t.item != item);
        if let Some(tab) = self.list.iter_mut().find(|t| t.item == item) {
            tab.preview &= preview;
            let id = tab.id;
            self.activate(id);
            return id;
        }
        let id = TabId(self.next);
        self.next += 1;
        let tab = Tab {
            id,
            item: item.into(),
            title: title.into(),
            method: method.map(Into::into),
            preview,
            dirty: false,
            conflict: false,
            sending: false,
        };
        // A preview takes the place of the old preview. It gets a new ID, so
        // no cursor or undo step of the old item can reach the new one.
        match self.list.iter().position(|t| t.preview).filter(|_| preview) {
            Some(at) => {
                let old = std::mem::replace(&mut self.list[at], tab);
                self.recent.retain(|r| *r != old.id);
            }
            None => {
                let at = self
                    .active()
                    .and_then(|a| self.list.iter().position(|t| t.id == a))
                    .map_or(self.list.len(), |at| at + 1);
                self.list.insert(at, tab);
            }
        }
        self.recent.push(id);
        id
    }

    pub fn activate(&mut self, id: TabId) {
        if self.get(id).is_some() {
            self.recent.retain(|r| *r != id);
            self.recent.push(id);
        }
    }

    /// Makes a preview permanent, for example after a double click or Send.
    pub fn keep(&mut self, id: TabId) {
        if let Some(tab) = self.get_mut(id) {
            tab.preview = false;
        }
    }

    /// Records whether the tab differs from what is saved. An edited tab is kept.
    pub fn set_dirty(&mut self, id: TabId, dirty: bool) {
        if let Some(tab) = self.get_mut(id) {
            tab.dirty = dirty;
            tab.preview &= !dirty;
        }
    }

    /// Marks a tab whose item was changed elsewhere while the tab has
    /// changes of its own. The strip shows a warning sign in the tab.
    pub fn set_conflict(&mut self, id: TabId, conflict: bool) {
        if let Some(tab) = self.get_mut(id) {
            tab.conflict = conflict;
        }
    }

    pub fn set_sending(&mut self, id: TabId, sending: bool) {
        if let Some(tab) = self.get_mut(id) {
            tab.sending = sending;
            tab.preview &= !sending;
        }
    }

    pub fn close(&mut self, id: TabId) -> Close {
        match self.get(id) {
            None => Close::Unknown,
            Some(tab) if tab.dirty => Close::Ask(id),
            Some(_) => self.discard(id),
        }
    }

    /// Closes a tab without asking. The tab used before it becomes active.
    pub fn discard(&mut self, id: TabId) -> Close {
        let Some(at) = self.list.iter().position(|t| t.id == id) else {
            return Close::Unknown;
        };
        self.recent.retain(|r| *r != id);
        let tab = self.list.remove(at);
        // What is listed is the item as it was saved: the changes went with
        // "Don't save", and a new tab for it starts clean.
        self.closed.retain(|t| t.item != tab.item);
        self.closed.push(Tab {
            preview: false,
            dirty: false,
            conflict: false,
            sending: false,
            ..tab.clone()
        });
        if self.closed.len() > CLOSED_MAX {
            self.closed.remove(0);
        }
        Close::Closed(tab)
    }

    /// The tabs that were closed, the newest first, at most [`CLOSED_MAX`]:
    /// the second part of the list behind the arrow next to `+`. Open one
    /// again with [`Self::open`] and its `item`; that takes it off this
    /// list. A preview that was replaced by the next preview is not listed.
    pub fn recently_closed(&self) -> impl DoubleEndedIterator<Item = &Tab> {
        self.closed.iter().rev()
    }

    /// Takes an item off the list of closed tabs: it was deleted, or it was
    /// never saved, so there is nothing to open again.
    pub fn forget_closed(&mut self, item: &str) {
        self.closed.retain(|t| t.item != item);
    }

    pub fn index_of(&self, id: TabId) -> Option<usize> {
        self.list.iter().position(|t| t.id == id)
    }

    /// Moves a tab to the place `index` of the strip: dragging, and the menu
    /// commands "Move left" and "Move right". Returns true if it moved.
    pub fn move_to(&mut self, id: TabId, index: usize) -> bool {
        let Some(from) = self.index_of(id) else {
            return false;
        };
        let to = index.min(self.list.len() - 1);
        if from == to {
            return false;
        }
        let tab = self.list.remove(from);
        self.list.insert(to, tab);
        true
    }

    /// All tabs but this one, for "Close others".
    /// Closes those of `ids` that have nothing unsaved and returns them.
    /// The second list holds the tabs that stay open because they need the
    /// question first. Use this for "Close others" and "Close all", so no
    /// way of closing loses changes without asking.
    pub fn close_clean(&mut self, ids: &[TabId]) -> (Vec<Tab>, Vec<TabId>) {
        let (mut closed, mut ask) = (Vec::new(), Vec::new());
        for id in ids {
            match self.close(*id) {
                Close::Closed(tab) => closed.push(tab),
                Close::Ask(id) => ask.push(id),
                Close::Unknown => {}
            }
        }
        (closed, ask)
    }

    pub fn others(&self, id: TabId) -> Vec<TabId> {
        self.list
            .iter()
            .map(|t| t.id)
            .filter(|t| *t != id)
            .collect()
    }

    /// Changes what the tab shows after its item was renamed or its method
    /// changed.
    pub fn retitle(&mut self, id: TabId, title: &str, method: Option<&str>) {
        if let Some(tab) = self.get_mut(id) {
            tab.title = title.into();
            tab.method = method.map(Into::into);
        }
    }

    /// Neighbour of the active tab, wrapping around.
    pub fn neighbour(&self, forward: bool) -> Option<TabId> {
        let at = self.list.iter().position(|t| Some(t.id) == self.active());
        super::nav::cycle(at, self.list.len(), forward).map(|i| self.list[i].id)
    }
}

pub const TAB_MAX: f32 = 220.0;
pub const TAB_MIN: f32 = 140.0;

/// Tab widths for the space there is. Wide tabs shrink first, down to 140 px.
/// If that is not enough, the strip scrolls.
pub fn widths(natural: &[f32], gap: f32, available: f32) -> Vec<f32> {
    let natural: Vec<f32> = natural.iter().map(|w| w.min(TAB_MAX)).collect();
    let gaps = gap * natural.len().saturating_sub(1) as f32;
    let room = available - gaps;
    let sum = |cap: f32| natural.iter().map(|w| w.min(cap)).sum::<f32>();
    if sum(TAB_MAX) <= room {
        return natural;
    }
    if sum(TAB_MIN) >= room {
        return natural.iter().map(|w| w.min(TAB_MIN)).collect();
    }
    // Find the common cap. The sum grows with the cap, so halving works.
    let (mut low, mut high) = (TAB_MIN, TAB_MAX);
    for _ in 0..24 {
        let middle = (low + high) / 2.0;
        if sum(middle) > room {
            high = middle
        } else {
            low = middle
        }
    }
    natural.iter().map(|w| w.min(low.floor())).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn titles(tabs: &Tabs) -> Vec<&str> {
        tabs.list().iter().map(|t| t.title.as_str()).collect()
    }

    #[test]
    fn a_tab_moves_to_a_new_place_and_stays_active() {
        let mut t = Tabs::default();
        let a = t.open("a", "A", None, false);
        let b = t.open("b", "B", None, false);
        let c = t.open("c", "C", None, false);
        assert!(t.move_to(a, 2));
        assert_eq!(titles(&t), ["B", "C", "A"]);
        assert_eq!(t.active(), Some(c));
        // Past the end is the end; the same place and unknown tabs do nothing.
        assert!(t.move_to(b, 9));
        assert_eq!(titles(&t), ["C", "A", "B"]);
        assert!(!t.move_to(b, 2));
        assert!(!t.move_to(TabId(99), 0));
        assert_eq!(t.others(a), [c, b]);
        t.retitle(a, "Renamed", Some("PATCH"));
        assert_eq!(
            t.get(a)
                .map(|tab| (tab.title.as_str(), tab.method.as_deref())),
            Some(("Renamed", Some("PATCH")))
        );
    }

    #[test]
    fn a_preview_is_replaced_by_the_next_item() {
        let mut t = Tabs::default();
        let a = t.open("a", "A", Some("GET"), true);
        let b = t.open("b", "B", Some("GET"), true);
        assert_eq!(titles(&t), ["B"]);
        assert_ne!(a, b);
        assert!(t.get(a).is_none());
    }

    #[test]
    fn editing_double_click_and_sending_keep_a_preview() {
        let mut t = Tabs::default();
        let a = t.open("a", "A", None, true);
        t.set_dirty(a, true);
        let b = t.open("b", "B", None, true);
        t.keep(b);
        let c = t.open("c", "C", None, true);
        t.set_sending(c, true);
        t.open("d", "D", None, true);
        assert_eq!(titles(&t), ["A", "B", "C", "D"]);
        // Undoing the edit does not turn the tab into a preview again.
        t.set_dirty(a, false);
        assert!(!t.get(a).unwrap().preview);
    }

    #[test]
    fn opening_twice_activates_and_keeps() {
        let mut t = Tabs::default();
        let a = t.open("a", "A", None, true);
        t.open("b", "B", None, false);
        assert_eq!(t.open("a", "A", None, false), a);
        assert_eq!((t.list().len(), t.active()), (2, Some(a)));
        assert!(!t.get(a).unwrap().preview);
    }

    #[test]
    fn closing_asks_only_for_unsaved_tabs_and_returns_to_the_last_used() {
        let mut t = Tabs::default();
        let a = t.open("a", "A", None, false);
        let b = t.open("b", "B", None, false);
        let c = t.open("c", "C", None, false);
        t.activate(a);
        t.activate(c);
        t.set_dirty(c, true);
        assert_eq!(t.close(c), Close::Ask(c));
        assert!(matches!(t.discard(c), Close::Closed(_)));
        assert_eq!(t.active(), Some(a));
        assert!(matches!(t.close(b), Close::Closed(_)));
        assert_eq!(t.close(b), Close::Unknown);
        assert_eq!(t.neighbour(true), Some(a));
    }

    #[test]
    fn the_last_twenty_closed_tabs_can_be_opened_again() {
        let mut t = Tabs::default();
        let closed =
            |t: &Tabs| -> Vec<String> { t.recently_closed().map(|tab| tab.item.clone()).collect() };
        let ids: Vec<TabId> = (0..25)
            .map(|i| {
                t.open(
                    &format!("item {i}"),
                    &format!("Title {i}"),
                    Some("GET"),
                    false,
                )
            })
            .collect();
        // A tab that asks is not closed yet, so it is not listed.
        t.set_dirty(ids[0], true);
        assert_eq!(t.close(ids[0]), Close::Ask(ids[0]));
        assert!(closed(&t).is_empty());
        // "Don't save": listed without its changes.
        t.discard(ids[0]);
        let first = t.recently_closed().next().unwrap();
        assert_eq!((first.item.as_str(), first.dirty), ("item 0", false));
        assert_eq!(first.title, "Title 0");

        for id in &ids[1..23] {
            t.close(*id);
        }
        // The newest first, and only twenty of the 23.
        let list = closed(&t);
        assert_eq!(list.len(), CLOSED_MAX);
        assert_eq!(list[0], "item 22");
        assert_eq!(list[19], "item 3");

        // Opening one again takes it off the list, and closing it once more
        // lists it once, in front.
        let again = t.open("item 10", "Title 10", Some("GET"), false);
        assert!(!closed(&t).contains(&"item 10".to_owned()));
        assert_eq!(closed(&t).len(), CLOSED_MAX - 1);
        t.close(again);
        assert_eq!(closed(&t)[0], "item 10");
        assert_eq!(closed(&t).iter().filter(|i| *i == "item 10").count(), 1);

        // A preview that the next preview replaces was not closed by anyone.
        t.open("p1", "P1", None, true);
        t.open("p2", "P2", None, true);
        assert!(!closed(&t).contains(&"p1".to_owned()));
        t.forget_closed("item 10");
        assert_eq!(closed(&t)[0], "item 22");
    }

    #[test]
    fn closing_many_tabs_keeps_every_unsaved_one() {
        let mut t = Tabs::default();
        let ids: Vec<TabId> = ["a", "b", "c", "d"]
            .iter()
            .map(|item| t.open(item, item, None, false))
            .collect();
        t.set_dirty(ids[1], true);
        t.set_dirty(ids[3], true);
        let (closed, ask) = t.close_clean(&t.others(ids[0]));
        assert_eq!(
            closed.iter().map(|tab| tab.id).collect::<Vec<_>>(),
            [ids[2]]
        );
        assert_eq!(ask, [ids[1], ids[3]]);
        assert_eq!(titles(&t), ["a", "b", "d"]);
        // A second try changes nothing, and unknown tabs are left out.
        let (closed, ask) = t.close_clean(&[ids[1], ids[2], ids[3]]);
        assert!(closed.is_empty());
        assert_eq!(ask, [ids[1], ids[3]]);
        assert!(t.get(ids[1]).is_some_and(|tab| tab.dirty));
    }

    #[test]
    fn a_tab_with_changes_is_never_replaced_by_a_preview() {
        // Every order of "edit", "send", "keep" and "open again" on a
        // preview, then another preview arrives.
        for kept_by in 0..5 {
            let mut t = Tabs::default();
            let first = t.open("a", "A", None, true);
            match kept_by {
                0 => t.set_dirty(first, true),
                1 => t.set_sending(first, true),
                2 => t.keep(first),
                3 => {
                    t.open("a", "A", None, false);
                }
                _ => {
                    // Edited, then saved: it stays a permanent tab.
                    t.set_dirty(first, true);
                    t.set_dirty(first, false);
                }
            }
            let second = t.open("b", "B", None, true);
            assert_ne!(first, second);
            assert!(t.get(first).is_some(), "lost with {kept_by}");
            let third = t.open("c", "C", None, true);
            assert!(t.get(first).is_some() && t.get(second).is_none());
            assert_eq!(titles(&t), ["A", "C"]);
            assert_eq!(t.active(), Some(third));
        }
    }

    #[test]
    fn tab_widths() {
        assert_eq!(widths(&[100.0, 300.0], 4.0, 1_000.0), [100.0, 220.0]);
        let w = widths(&[100.0, 200.0, 220.0], 4.0, 428.0);
        assert_eq!(w[0], 100.0);
        assert!(w[1] == w[2] && (159.0..=160.0).contains(&w[1]), "{w:?}");
        assert_eq!(widths(&[200.0; 10], 4.0, 500.0), [140.0; 10]);
        assert!(widths(&[], 4.0, 500.0).is_empty());
    }
}
