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

#[derive(Debug, Clone, Default)]
pub struct Tabs {
    list: Vec<Tab>,
    /// Tabs by last use, the active one last.
    recent: Vec<TabId>,
    next: u64,
}

impl Tabs {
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
        let Some(at) = self.list.iter().position(|t| t.id == id) else { return Close::Unknown };
        self.recent.retain(|r| *r != id);
        Close::Closed(self.list.remove(at))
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
        if sum(middle) > room { high = middle } else { low = middle }
    }
    natural.iter().map(|w| w.min(low.floor())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(tabs: &Tabs) -> Vec<&str> {
        tabs.list().iter().map(|t| t.title.as_str()).collect()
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
    fn tab_widths() {
        assert_eq!(widths(&[100.0, 300.0], 4.0, 1_000.0), [100.0, 220.0]);
        let w = widths(&[100.0, 200.0, 220.0], 4.0, 428.0);
        assert_eq!(w[0], 100.0);
        assert!(w[1] == w[2] && (159.0..=160.0).contains(&w[1]), "{w:?}");
        assert_eq!(widths(&[200.0; 10], 4.0, 500.0), [140.0; 10]);
        assert!(widths(&[], 4.0, 500.0).is_empty());
    }
}
