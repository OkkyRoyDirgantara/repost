#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Random use of the store: collections, folders, requests, tabs and unsaved content are
//! created, moved, saved, deleted and brought back in any order, with restarts in between.
//! After every step the store is compared with what a user would expect to see.
//!
//! `CASES=500 cargo test -p api-store --test random_use` runs for some minutes.

mod common;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use api_core::json;
use api_store::{
    CollectionTree, Draft, ItemId, NewTab, Parent, Place, Position, Running, Step, StoreError,
    StoreHandle, TabKind, TabRow, Trust,
};
use proptest::prelude::*;

#[derive(Clone, Debug)]
enum Op {
    NewCollection,
    NewFolder {
        parent: usize,
        at: usize,
    },
    NewRequest {
        parent: usize,
        at: usize,
    },
    Rename {
        item: usize,
    },
    Move {
        node: usize,
        parent: usize,
        at: usize,
    },
    StepNode {
        node: usize,
        up: bool,
    },
    MoveCollection {
        collection: usize,
        at: usize,
    },
    StepCollection {
        collection: usize,
        up: bool,
    },
    Duplicate {
        item: usize,
    },
    Delete {
        item: usize,
    },
    Restore {
        deleted: usize,
    },
    RestoreLast,
    OpenTab {
        target: usize,
        preview: bool,
        replace: usize,
    },
    Type {
        tab: usize,
    },
    Save {
        tab: usize,
        parent: usize,
    },
    CloseTab {
        tab: usize,
        keep: bool,
    },
    ReopenTab {
        tab: usize,
    },
    MoveTab {
        tab: usize,
        at: usize,
    },
    Discard {
        tab: usize,
    },
    Restart,
}

fn op() -> impl Strategy<Value = Op> {
    let n = || 0usize..1000;
    prop_oneof![
        1 => Just(Op::NewCollection),
        3 => (n(), n()).prop_map(|(parent, at)| Op::NewFolder { parent, at }),
        4 => (n(), n()).prop_map(|(parent, at)| Op::NewRequest { parent, at }),
        2 => n().prop_map(|item| Op::Rename { item }),
        5 => (n(), n(), n()).prop_map(|(node, parent, at)| Op::Move { node, parent, at }),
        2 => (n(), any::<bool>()).prop_map(|(node, up)| Op::StepNode { node, up }),
        1 => (n(), n()).prop_map(|(collection, at)| Op::MoveCollection { collection, at }),
        1 => (n(), any::<bool>()).prop_map(|(collection, up)| Op::StepCollection { collection, up }),
        2 => n().prop_map(|item| Op::Duplicate { item }),
        3 => n().prop_map(|item| Op::Delete { item }),
        2 => n().prop_map(|deleted| Op::Restore { deleted }),
        1 => Just(Op::RestoreLast),
        4 => (n(), any::<bool>(), n())
            .prop_map(|(target, preview, replace)| Op::OpenTab { target, preview, replace }),
        4 => n().prop_map(|tab| Op::Type { tab }),
        3 => (n(), n()).prop_map(|(tab, parent)| Op::Save { tab, parent }),
        2 => (n(), any::<bool>()).prop_map(|(tab, keep)| Op::CloseTab { tab, keep }),
        1 => n().prop_map(|tab| Op::ReopenTab { tab }),
        1 => (n(), n()).prop_map(|(tab, at)| Op::MoveTab { tab, at }),
        1 => n().prop_map(|tab| Op::Discard { tab }),
        1 => Just(Op::Restart),
    ]
}

/// One line that the sidebar shows.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    id: String,
    parent: Parent,
    collection: String,
    is_folder: bool,
    name: String,
}

/// What the sidebar shows, built from the top like the UI does.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    collections: Vec<String>,
    lines: Vec<Line>,
}

impl Shown {
    fn of(trees: &[CollectionTree]) -> Self {
        let mut lines = Vec::new();
        for tree in trees {
            let mut waiting = vec![None::<String>];
            while let Some(parent) = waiting.pop() {
                for row in tree.nodes.iter().filter(|row| row.parent_id == parent) {
                    lines.push(Line {
                        id: row.id.clone(),
                        parent: match &parent {
                            Some(folder) => Parent::Folder(folder.clone()),
                            None => Parent::Collection(tree.collection.id.clone()),
                        },
                        collection: tree.collection.id.clone(),
                        is_folder: row.is_folder,
                        name: row.name.clone().unwrap_or_default(),
                    });
                    if row.is_folder {
                        waiting.push(Some(row.id.clone()));
                    }
                }
            }
        }
        Self {
            collections: trees
                .iter()
                .map(|tree| tree.collection.id.clone())
                .collect(),
            lines,
        }
    }

    fn places(&self) -> Vec<Parent> {
        let collections = self.collections.iter().cloned().map(Parent::Collection);
        let folders = self.lines.iter().filter(|line| line.is_folder);
        collections
            .chain(folders.map(|line| Parent::Folder(line.id.clone())))
            .collect()
    }

    fn children(&self, parent: &Parent) -> Vec<String> {
        let inside = self.lines.iter().filter(|line| line.parent == *parent);
        inside.map(|line| line.id.clone()).collect()
    }

    fn line(&self, id: &str) -> Option<&Line> {
        self.lines.iter().find(|line| line.id == id)
    }

    /// The item and everything inside.
    fn below(&self, id: &str) -> HashSet<String> {
        let mut found = HashSet::from([id.to_owned()]);
        loop {
            let more: Vec<String> = self
                .lines
                .iter()
                .filter(|line| match &line.parent {
                    Parent::Folder(folder) => found.contains(folder) && !found.contains(&line.id),
                    Parent::Collection(_) => false,
                })
                .map(|line| line.id.clone())
                .collect();
            if more.is_empty() {
                return found;
            }
            found.extend(more);
        }
    }
}

/// A position among `siblings`, and the order that it must give for `id`.
fn position(siblings: &[String], at: usize, id: &str) -> (Position, Vec<String>) {
    let mut after = siblings.to_vec();
    let neighbour = (!siblings.is_empty()).then(|| (at / 4) % siblings.len());
    let position = match (at % 4, neighbour) {
        (0, _) => {
            after.insert(0, id.to_owned());
            Position::First
        }
        (2, Some(n)) => {
            after.insert(n, id.to_owned());
            Position::Before(siblings[n].clone())
        }
        (3, Some(n)) => {
            after.insert(n + 1, id.to_owned());
            Position::After(siblings[n].clone())
        }
        _ => {
            after.push(id.to_owned());
            Position::Last
        }
    };
    (position, after)
}

fn marker(doc: &str) -> Option<String> {
    let doc = json::parse(doc).ok()?;
    Some(doc.get("marker")?.as_str()?.to_owned())
}

struct World {
    dir: tempfile::TempDir,
    running: Option<Running>,
    workspace: String,
    counter: u32,
    /// What is in the trash, with the collection of a folder or request.
    deleted: Vec<(ItemId, String)>,
    /// The mark in the newest unsaved content of a tab.
    typed: HashMap<String, String>,
}

impl World {
    fn new() -> Self {
        let dir = common::folder();
        let running = common::start(dir.path());
        Self {
            workspace: common::first_workspace(&running),
            dir,
            running: Some(running),
            counter: 0,
            deleted: Vec::new(),
            typed: HashMap::new(),
        }
    }

    fn store(&self) -> &StoreHandle {
        &self.running.as_ref().unwrap().store
    }

    fn next(&mut self) -> u32 {
        self.counter += 1;
        self.counter
    }

    fn shown(&self) -> Shown {
        Shown::of(&self.store().sidebar(&*self.workspace).wait().unwrap())
    }

    fn tabs(&self) -> Vec<TabRow> {
        self.store().tabs(&*self.workspace).wait().unwrap()
    }

    fn closed(&self) -> Vec<TabRow> {
        self.store().closed_tabs(&*self.workspace).wait().unwrap()
    }

    fn ids(tabs: &[TabRow]) -> Vec<String> {
        tabs.iter().map(|tab| tab.id.clone()).collect()
    }

    fn run(&mut self, op: &Op) {
        let shown = self.shown();
        let tabs = self.tabs();
        let pick = |n: usize, len: usize| (len > 0).then(|| n % len);
        match *op {
            Op::NewCollection => {
                let name = format!("c{}", self.next());
                let row = self
                    .store()
                    .create_collection(&*self.workspace, &*name)
                    .wait()
                    .unwrap();
                let mut expected = shown.collections.clone();
                expected.push(row.id);
                assert_eq!(self.shown().collections, expected);
            }
            Op::NewFolder { parent, at } | Op::NewRequest { parent, at } => {
                let places = shown.places();
                let Some(place) = pick(parent, places.len()) else {
                    return;
                };
                let parent = places[place].clone();
                let siblings = shown.children(&parent);
                let name = format!("n{}", self.next());
                let (position, _) = position(&siblings, at, "");
                let place = Place {
                    parent: parent.clone(),
                    position,
                };
                let row = if matches!(op, Op::NewFolder { .. }) {
                    self.store().create_folder(place, &*name).wait().unwrap()
                } else {
                    self.store().create_request(place, &*name).wait().unwrap()
                };
                let (_, expected) = crate::position(&siblings, at, &row.id);
                let now = self.shown();
                assert_eq!(now.children(&parent), expected);
                assert_eq!(now.line(&row.id).unwrap().name, name);
                assert_eq!(now.lines.len(), shown.lines.len() + 1);
            }
            Op::Rename { item } => {
                let count = shown.collections.len() + shown.lines.len();
                let Some(item) = pick(item, count) else {
                    return;
                };
                let n = self.next();
                if let Some(collection) = shown.collections.get(item) {
                    let item = ItemId::Collection(collection.clone());
                    self.store().rename(item, format!("c{n}")).wait().unwrap();
                    let trees = self.store().sidebar(&*self.workspace).wait().unwrap();
                    let tree = trees.iter().find(|t| t.collection.id == *collection);
                    assert_eq!(tree.unwrap().collection.name, format!("c{n}"));
                } else {
                    let line = &shown.lines[item - shown.collections.len()];
                    let item = ItemId::Node(line.id.clone());
                    self.store().rename(item, format!("n{n}")).wait().unwrap();
                    let mut expected = shown.clone();
                    expected.lines[item_index(&shown, &line.id)].name = format!("n{n}");
                    assert_eq!(self.shown(), expected);
                }
            }
            Op::Move { node, parent, at } => {
                let places = shown.places();
                let Some(node) = pick(node, shown.lines.len()) else {
                    return;
                };
                let line = shown.lines[node].clone();
                let parent = places[parent % places.len()].clone();
                let inside = shown.below(&line.id);
                let into_itself = matches!(&parent, Parent::Folder(f) if inside.contains(f));
                let mut siblings = shown.children(&parent);
                siblings.retain(|id| *id != line.id);
                let (position, expected) = position(&siblings, at, &line.id);
                let place = Place {
                    parent: parent.clone(),
                    position,
                };
                let moved = self.store().move_node(&*line.id, place).wait();
                let now = self.shown();
                if into_itself {
                    assert!(matches!(moved, Err(StoreError::Invalid(_))), "{moved:?}");
                    assert_eq!(now, shown);
                    return;
                }
                moved.unwrap();
                assert_eq!(now.children(&parent), expected);
                if line.parent != parent {
                    let mut left = shown.children(&line.parent);
                    left.retain(|id| *id != line.id);
                    assert_eq!(now.children(&line.parent), left);
                }
                // Everything inside came along, and nothing else changed its place.
                assert_eq!(now.below(&line.id), inside);
                assert_eq!(now.lines.len(), shown.lines.len());
                for other in shown.lines.iter().filter(|other| other.id != line.id) {
                    assert_eq!(now.line(&other.id).unwrap().parent, other.parent);
                }
            }
            Op::StepNode { node, up } => {
                let Some(node) = pick(node, shown.lines.len()) else {
                    return;
                };
                let line = &shown.lines[node];
                let mut expected = shown.children(&line.parent);
                let at = expected.iter().position(|id| *id == line.id).unwrap();
                let can = if up { at > 0 } else { at + 1 < expected.len() };
                if can {
                    expected.swap(at, if up { at - 1 } else { at + 1 });
                }
                let step = if up { Step::Up } else { Step::Down };
                assert_eq!(self.store().step_node(&*line.id, step).wait().unwrap(), can);
                assert_eq!(self.shown().children(&line.parent), expected);
            }
            Op::MoveCollection { collection, at } => {
                let Some(collection) = pick(collection, shown.collections.len()) else {
                    return;
                };
                let id = shown.collections[collection].clone();
                let mut others = shown.collections.clone();
                others.retain(|other| *other != id);
                let (position, expected) = position(&others, at, &id);
                self.store().move_collection(&*id, position).wait().unwrap();
                assert_eq!(self.shown().collections, expected);
            }
            Op::StepCollection { collection, up } => {
                let Some(at) = pick(collection, shown.collections.len()) else {
                    return;
                };
                let mut expected = shown.collections.clone();
                let can = if up { at > 0 } else { at + 1 < expected.len() };
                if can {
                    expected.swap(at, if up { at - 1 } else { at + 1 });
                }
                let step = if up { Step::Up } else { Step::Down };
                let id = &shown.collections[at];
                assert_eq!(
                    self.store().step_collection(&**id, step).wait().unwrap(),
                    can
                );
                assert_eq!(self.shown().collections, expected);
            }
            Op::Duplicate { item } => {
                let count = shown.collections.len() + shown.lines.len();
                let Some(item) = pick(item, count) else {
                    return;
                };
                if let Some(collection) = shown.collections.get(item) {
                    let copy = self
                        .store()
                        .duplicate_collection(&**collection)
                        .wait()
                        .unwrap();
                    let now = self.shown();
                    let mut expected = shown.collections.clone();
                    expected.insert(item + 1, copy.id.clone());
                    assert_eq!(now.collections, expected);
                    let count = |shown: &Shown, id: &str| {
                        shown.lines.iter().filter(|l| l.collection == id).count()
                    };
                    assert_eq!(count(&now, &copy.id), count(&shown, collection));
                } else {
                    let line = &shown.lines[item - shown.collections.len()];
                    let copy = self.store().duplicate_node(&*line.id).wait().unwrap();
                    let now = self.shown();
                    let mut expected = shown.children(&line.parent);
                    let at = expected.iter().position(|id| *id == line.id).unwrap();
                    expected.insert(at + 1, copy.id.clone());
                    assert_eq!(now.children(&line.parent), expected);
                    assert_eq!(now.below(&copy.id).len(), shown.below(&line.id).len());
                }
            }
            Op::Delete { item } => {
                let count = shown.collections.len() + shown.lines.len();
                let Some(item) = pick(item, count) else {
                    return;
                };
                let (item, collection, gone) = match shown.collections.get(item) {
                    Some(collection) => {
                        let inside = shown.lines.iter().filter(|l| l.collection == *collection);
                        let gone: HashSet<String> = inside.map(|l| l.id.clone()).collect();
                        (
                            ItemId::Collection(collection.clone()),
                            collection.clone(),
                            gone,
                        )
                    }
                    None => {
                        let line = &shown.lines[item - shown.collections.len()];
                        let gone = shown.below(&line.id);
                        (ItemId::Node(line.id.clone()), line.collection.clone(), gone)
                    }
                };
                let deleted = self.store().delete(item.clone()).wait().unwrap();
                let now = self.shown();
                let mut expected = shown.clone();
                expected.lines.retain(|line| !gone.contains(&line.id));
                if let ItemId::Collection(id) = &item {
                    expected.collections.retain(|other| other != id);
                }
                assert_eq!(now, expected);
                // Tabs of folders and collections that went away are closed, with their content.
                let open = Self::ids(&self.tabs());
                for tab in &tabs {
                    let closed = deleted.closed_tabs.contains(&tab.id);
                    assert_eq!(open.contains(&tab.id), !closed, "{tab:?}");
                    if closed {
                        assert_ne!(tab.kind, TabKind::Request);
                    }
                }
                self.deleted.push((item, collection));
            }
            Op::Restore { deleted } => {
                let Some(at) = pick(deleted, self.deleted.len()) else {
                    return;
                };
                let (item, collection) = self.deleted[at].clone();
                let restored = self.store().restore(item.clone()).wait();
                // A folder or request has nowhere to come back to while its collection is
                // in the trash. It stays there and can come back later.
                if matches!(item, ItemId::Node(_)) && !shown.collections.contains(&collection) {
                    assert!(
                        matches!(restored, Err(StoreError::NotFound(_))),
                        "{restored:?}"
                    );
                    assert_eq!(self.shown(), shown);
                    return;
                }
                let restored = restored.unwrap();
                self.deleted.remove(at);
                assert_eq!(restored.item, item);
                self.after_restore(&shown, &tabs, &item, &collection, &restored.reopened_tabs);
            }
            Op::RestoreLast => {
                let restored = self
                    .store()
                    .restore_last_deleted(&*self.workspace)
                    .wait()
                    .unwrap();
                assert_eq!(restored.is_some(), !self.deleted.is_empty());
                let Some(restored) = restored else { return };
                let at = self
                    .deleted
                    .iter()
                    .position(|(item, _)| *item == restored.item);
                let (item, collection) = self.deleted.remove(at.expect("it was deleted"));
                self.after_restore(&shown, &tabs, &item, &collection, &restored.reopened_tabs);
            }
            Op::OpenTab {
                target,
                preview,
                replace,
            } => {
                let id = format!("t{}", self.next());
                let count = 1 + shown.collections.len() + shown.lines.len();
                let target = target % count;
                let mut tab = NewTab {
                    id: id.clone(),
                    is_preview: preview,
                    ..NewTab::new(&*self.workspace, TabKind::Request)
                };
                if target > shown.collections.len() {
                    let line = &shown.lines[target - 1 - shown.collections.len()];
                    let rev = self.store().load_node(&*line.id).wait().unwrap().rev;
                    tab = tab.showing(&*line.id, rev);
                    if line.is_folder {
                        tab.kind = TabKind::Folder;
                    }
                } else if target > 0 {
                    let collection = &shown.collections[target - 1];
                    let rev = self
                        .store()
                        .load_collection(&**collection)
                        .wait()
                        .unwrap()
                        .rev;
                    tab = tab.showing(&**collection, rev);
                    tab.kind = TabKind::Collection;
                }
                let mut expected = Self::ids(&tabs);
                let old = pick(replace / 3, tabs.len()).filter(|_| replace % 3 == 0);
                match old {
                    Some(old) => {
                        tab.replaces = Some(tabs[old].id.clone());
                        tab.position = Position::After(tabs[old].id.clone());
                        // Only a preview tab without unsaved content gives up its place.
                        if tabs[old].is_preview && tabs[old].draft.is_none() {
                            expected[old] = id.clone();
                        } else {
                            expected.insert(old + 1, id.clone());
                        }
                    }
                    None => expected.push(id.clone()),
                }
                self.store().open_tab(tab).wait().unwrap();
                let now = self.tabs();
                assert_eq!(Self::ids(&now), expected);
                let active: Vec<&TabRow> = now.iter().filter(|tab| tab.is_active).collect();
                assert_eq!(active.len(), 1);
                assert_eq!(active[0].id, id);
                if let Some(old) = old
                    && let Some(kept) = now.iter().find(|tab| tab.id == tabs[old].id)
                {
                    assert_eq!(kept.draft, tabs[old].draft);
                    assert_eq!(
                        kept.is_preview,
                        tabs[old].is_preview && kept.draft.is_none()
                    );
                }
            }
            Op::Type { tab } => {
                let Some(tab) = pick(tab, tabs.len()) else {
                    return;
                };
                let tab = &tabs[tab];
                let n = self.next();
                let content = match tab.kind {
                    TabKind::Folder => r#""item":[]"#,
                    _ => r#""request":{"method":"POST","url":"https://example.com/typed"}"#,
                };
                let doc = format!(r#"{{"name":"n{n}","marker":"m{n}",{content}}}"#);
                let draft = Draft {
                    tab_id: tab.id.clone(),
                    doc,
                    trust: Trust::Trusted,
                };
                self.store().put_draft(draft, Instant::now()).unwrap();
                self.typed.insert(tab.id.clone(), format!("m{n}"));
            }
            Op::Save { tab, parent } => {
                let with_content: Vec<&TabRow> = tabs
                    .iter()
                    .filter(|tab| tab.draft.is_some() && tab.kind != TabKind::Collection)
                    .collect();
                let Some(tab) = pick(tab, with_content.len()) else {
                    return;
                };
                let tab = with_content[tab];
                let doc = tab.draft.as_ref().unwrap().doc.clone();
                let name = json::parse(&doc)
                    .unwrap()
                    .get("name")
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_owned();
                let shows = tab.target_id.as_ref().filter(|id| shown.line(id).is_some());
                let saved = if let Some(node) = shows {
                    let save = |rev| {
                        let tab = Some(tab.id.clone());
                        self.store().save_node(&**node, &*doc, rev, tab).wait()
                    };
                    let rev = match save(tab.base_rev.unwrap()) {
                        // Another tab saved the item in the meantime: "Overwrite".
                        Err(StoreError::Conflict { current_rev }) => save(current_rev).unwrap(),
                        other => other.unwrap(),
                    };
                    (node.clone(), rev)
                } else if tab.kind == TabKind::Request {
                    let places = shown.places();
                    let Some(place) = pick(parent, places.len()) else {
                        return;
                    };
                    let place = Place {
                        parent: places[place].clone(),
                        position: Position::Last,
                    };
                    let saved = self
                        .store()
                        .save_new_request(place.clone(), &*doc, Some(tab.id.clone()))
                        .wait()
                        .unwrap();
                    assert_eq!(
                        self.shown().children(&place.parent).last(),
                        Some(&saved.row.id)
                    );
                    (saved.row.id, saved.rev)
                } else {
                    // A folder that is in the trash cannot be saved.
                    let node = tab.target_id.clone().unwrap_or_default();
                    let refused = self
                        .store()
                        .save_node(node, &*doc, 1, Some(tab.id.clone()))
                        .wait();
                    assert!(refused.is_err());
                    assert_eq!(self.shown(), shown);
                    return;
                };
                self.typed.remove(&tab.id);
                let now = self.tabs();
                let after = now.iter().find(|other| other.id == tab.id).unwrap();
                assert_eq!(after.draft, None);
                assert_eq!(after.target_id.as_ref(), Some(&saved.0));
                assert_eq!(after.base_rev, Some(saved.1));
                assert_eq!(self.shown().line(&saved.0).unwrap().name, name);
                let stored = self.store().load_node(&*saved.0).wait().unwrap();
                assert_eq!((stored.doc, stored.rev), (doc, saved.1));
            }
            Op::CloseTab { tab, keep } => {
                let Some(tab) = pick(tab, tabs.len()) else {
                    return;
                };
                let tab = &tabs[tab];
                self.store().close_tab(&*tab.id, keep).wait().unwrap();
                if !keep {
                    self.typed.remove(&tab.id);
                }
                let mut expected = Self::ids(&tabs);
                expected.retain(|id| *id != tab.id);
                assert_eq!(Self::ids(&self.tabs()), expected);
                // It can come back when there is something to come back to.
                let comes_back = tab.target_id.is_some() || (keep && tab.draft.is_some());
                let closed = Self::ids(&self.closed());
                assert_eq!(closed.contains(&tab.id), comes_back, "{tab:?}");
            }
            Op::ReopenTab { tab } => {
                let closed = self.closed();
                let Some(tab) = pick(tab, closed.len()) else {
                    return;
                };
                let tab = &closed[tab];
                let row = self.store().reopen_tab(&*tab.id, true).wait().unwrap();
                assert_eq!(row.draft, tab.draft);
                let mut expected = Self::ids(&tabs);
                expected.push(tab.id.clone());
                let now = self.tabs();
                assert_eq!(Self::ids(&now), expected);
                assert!(now.last().unwrap().is_active);
            }
            Op::MoveTab { tab, at } => {
                let Some(tab) = pick(tab, tabs.len()) else {
                    return;
                };
                let id = tabs[tab].id.clone();
                let mut others = Self::ids(&tabs);
                others.retain(|other| *other != id);
                let (position, expected) = position(&others, at, &id);
                self.store().move_tab(&*id, position).wait().unwrap();
                assert_eq!(Self::ids(&self.tabs()), expected);
            }
            Op::Discard { tab } => {
                let Some(tab) = pick(tab, tabs.len()) else {
                    return;
                };
                let id = &tabs[tab].id;
                self.store().discard_draft(&**id).wait().unwrap();
                self.typed.remove(id);
                assert_eq!(self.tabs()[tab].draft, None);
            }
            Op::Restart => {
                let before = (self.shown(), self.tabs(), self.closed());
                let settings = self.store().settings().wait().unwrap();
                self.store().session_restored().wait().unwrap();
                let running = self.running.take().unwrap();
                // Everything that was typed is written by the end, also without a flush.
                running.store.shutdown().unwrap();
                drop(running);
                let running = common::start(self.dir.path());
                assert!(!running.startup.tabs_held_back);
                assert_eq!(running.startup.workspace_id, self.workspace);
                assert_eq!(running.startup.settings, settings);
                assert_eq!(Shown::of(&running.startup.sidebar), before.0);
                assert_eq!(running.startup.tabs, before.1);
                assert_eq!(running.startup.closed_tabs, before.2);
                self.running = Some(running);
            }
        }
    }

    fn after_restore(
        &mut self,
        shown: &Shown,
        tabs: &[TabRow],
        item: &ItemId,
        collection: &str,
        reopened: &[String],
    ) {
        let now = self.shown();
        match item {
            ItemId::Collection(id) => assert!(now.collections.contains(id)),
            // It is back when its collection is there. Its folder may still be in the trash;
            // then it stands at the top of the collection.
            ItemId::Node(id) => assert_eq!(
                now.line(id).is_some(),
                now.collections.iter().any(|c| c == collection)
            ),
            other => panic!("this test never deletes {other:?}"),
        }
        // Nothing that was there has gone or moved.
        for line in &shown.lines {
            assert_eq!(now.line(&line.id), Some(line));
        }
        let mut expected = Self::ids(tabs);
        expected.extend(reopened.iter().cloned());
        let mut open = Self::ids(&self.tabs());
        expected.sort();
        open.sort();
        assert_eq!(open, expected);
    }

    /// What must hold after every step.
    fn check(&self) {
        let trees = self.store().sidebar(&*self.workspace).wait().unwrap();
        let shown = Shown::of(&trees);
        let mut ids: Vec<&String> = trees
            .iter()
            .flat_map(|t| &t.nodes)
            .map(|row| &row.id)
            .collect();
        let count = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), count, "a line is listed twice");

        // Search finds what the sidebar shows, and nothing that is in the trash.
        let hits = self
            .store()
            .search(&*self.workspace, "n", 100_000)
            .wait()
            .unwrap();
        let mut found: Vec<&str> = hits.iter().map(|hit| hit.node_id.as_str()).collect();
        let mut visible: Vec<&str> = shown.lines.iter().map(|line| line.id.as_str()).collect();
        found.sort_unstable();
        visible.sort_unstable();
        assert_eq!(found, visible, "search and sidebar differ");

        let (open, closed) = (self.tabs(), self.closed());
        assert!(open.iter().filter(|tab| tab.is_active).count() <= 1);
        assert!(open.iter().all(|tab| tab.closed_at.is_none()));
        assert!(
            closed
                .iter()
                .all(|tab| tab.closed_at.is_some() && !tab.is_active)
        );
        let mut all: Vec<&String> = open.iter().chain(&closed).map(|tab| &tab.id).collect();
        let count = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), count, "a tab is open and closed at once");

        // Unsaved content belongs to its tab until it is saved or thrown away.
        for (tab, mark) in &self.typed {
            let row = open.iter().chain(&closed).find(|row| row.id == *tab);
            let draft = row.and_then(|row| row.draft.as_ref());
            let found = draft.and_then(|draft| marker(&draft.doc));
            assert_eq!(found.as_ref(), Some(mark), "unsaved content of tab {tab}");
        }
        for tab in open.iter().chain(&closed) {
            if let Some(draft) = &tab.draft {
                assert_eq!(draft.tab_id, tab.id);
                let mark = marker(&draft.doc);
                assert_eq!(
                    mark.as_ref(),
                    self.typed.get(&tab.id),
                    "content of {}",
                    tab.id
                );
            }
            // What the tab says about its item is what the sidebar says.
            let (Some(id), Some(target)) = (&tab.target_id, &tab.target) else {
                continue;
            };
            match tab.kind {
                TabKind::Collection => {
                    assert_eq!(target.deleted, !shown.collections.contains(id), "{tab:?}");
                }
                _ => {
                    assert_eq!(target.deleted, shown.line(id).is_none(), "{tab:?}");
                    if let Some(line) = shown.line(id) {
                        assert_eq!(target.name.as_deref(), Some(&*line.name));
                        assert_eq!(target.collection_id, line.collection);
                    }
                }
            }
        }
    }
}

fn item_index(shown: &Shown, id: &str) -> usize {
    shown.lines.iter().position(|line| line.id == id).unwrap()
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: std::env::var("CASES").ok().and_then(|n| n.parse().ok()).unwrap_or(12),
        failure_persistence: None,
        max_shrink_iters: 400,
        ..ProptestConfig::default()
    })]

    #[test]
    fn the_store_keeps_its_promises_under_random_use(ops in prop::collection::vec(op(), 1..60)) {
        let mut world = World::new();
        // Something to work with, so that short runs are not only skipped steps.
        world.run(&Op::NewCollection);
        world.run(&Op::NewFolder { parent: 0, at: 1 });
        world.run(&Op::NewRequest { parent: 1, at: 1 });
        for op in &ops {
            world.run(op);
            world.check();
        }
        world.run(&Op::Restart);
        world.check();
        world.store().flush(Duration::from_secs(5)).unwrap();
        world.store().shutdown().unwrap();
    }
}

/// Always the same place, hundreds of times: the gap between two neighbours is used up
/// again and again, and the order must still be the one that was asked for. Sort keys are
/// not shown to anyone, so only the order can tell.
#[test]
fn the_same_place_can_be_used_again_and_again() {
    let mut world = World::new();
    world.run(&Op::NewCollection);
    let collection = world.shown().collections[0].clone();
    let parent = Parent::Collection(collection.clone());
    let mut expected: Vec<String> = Vec::new();
    let mut tabs: Vec<String> = Vec::new();
    for n in 0..400 {
        // First, last, directly after the first, directly before the last, and in the middle.
        let at = match n % 5 {
            0 => 0,
            1 => expected.len(),
            2 => 1.min(expected.len()),
            3 => expected.len().saturating_sub(1),
            _ => expected.len() / 2,
        };
        let position = |list: &[String]| match n % 5 {
            0 => Position::First,
            1 => Position::Last,
            _ if list.is_empty() => Position::Last,
            3 | 4 => Position::Before(list[at].clone()),
            _ => Position::After(list[at - 1].clone()),
        };
        let place = Place {
            parent: parent.clone(),
            position: position(&expected),
        };
        let name = format!("n{n}");
        let row = world.store().create_request(place, &*name).wait().unwrap();
        expected.insert(at.min(expected.len()), row.id);

        let at = at.min(tabs.len());
        let tab = NewTab {
            id: format!("t{n}"),
            position: position(&tabs),
            ..NewTab::new(&*world.workspace, TabKind::Request)
        };
        world.store().open_tab(tab).wait().unwrap();
        tabs.insert(at, format!("t{n}"));
    }
    assert_eq!(world.shown().children(&parent), expected);
    assert_eq!(World::ids(&world.tabs()), tabs);
    // Then one item is moved up and down the whole list.
    let walker = expected[200].clone();
    for _ in 0..200 {
        assert!(world.store().step_node(&*walker, Step::Up).wait().unwrap());
    }
    assert!(!world.store().step_node(&*walker, Step::Up).wait().unwrap());
    expected.remove(200);
    expected.insert(0, walker);
    assert_eq!(world.shown().children(&parent), expected);
    world.check();
    world.run(&Op::Restart);
    assert_eq!(world.shown().children(&parent), expected);
    assert_eq!(World::ids(&world.tabs()), tabs);
    world.store().shutdown().unwrap();
}
