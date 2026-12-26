//! The tree of the sidebar as the store gave it: what every row stands for, where it hangs,
//! and how a place in the tree is named for the store.

use std::collections::HashMap;

use api_store::{CollectionTree, ExampleLine, ItemId, Parent, Place, Position, TreeRow};
use api_ui_kit::model::tree::{self, DropPlace, Node, NodeId, NodeKind};

use crate::ids::Ids;

/// What a row stands for in the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Collection {
        id: String,
    },
    Folder {
        id: String,
    },
    Request {
        id: String,
    },
    /// A response that was saved with its request.
    Example {
        id: String,
    },
}

impl Item {
    /// The id of the item in the store.
    pub fn id(&self) -> &str {
        match self {
            Self::Collection { id }
            | Self::Folder { id }
            | Self::Request { id }
            | Self::Example { id } => id,
        }
    }

    pub fn item_id(&self) -> ItemId {
        match self {
            Self::Collection { id } => ItemId::Collection(id.clone()),
            Self::Folder { id } | Self::Request { id } => ItemId::Node(id.clone()),
            Self::Example { id } => ItemId::Example(id.clone()),
        }
    }

    pub fn is_collection(&self) -> bool {
        matches!(self, Self::Collection { .. })
    }

    pub fn is_request(&self) -> bool {
        matches!(self, Self::Request { .. })
    }

    pub fn is_example(&self) -> bool {
        matches!(self, Self::Example { .. })
    }
}

struct Entry {
    item: Item,
    parent: Option<NodeId>,
    /// The mark of this item alone: its scripts are not trusted.
    marked: bool,
    /// There are scripts in it, at some depth.
    has_scripts: bool,
}

/// How many items are inside a collection or folder, at every depth.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub requests: usize,
    pub folders: usize,
}

/// A move as the store takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveCall {
    Collection { id: String, position: Position },
    Node { id: String, place: Place },
}

/// What lies above the rows that are being added.
#[derive(Clone, Copy)]
struct Above {
    id: NodeId,
    /// Its scripts do not run, and so nothing in it does.
    off: bool,
}

/// All collections of the workspace with what is in them.
#[derive(Default)]
pub struct Forest {
    ids: Ids,
    roots: Vec<Node>,
    entries: HashMap<NodeId, Entry>,
}

impl Forest {
    /// Takes the trees as the store read them. An item keeps its number.
    pub fn set(&mut self, trees: &[CollectionTree]) {
        self.entries.clear();
        self.roots = trees
            .iter()
            .map(|tree| {
                let collection = &tree.collection;
                let id = self.ids.number(&collection.id);
                // The rows of a deleted folder are still in the list, so the tree is built
                // from the top: what hangs below a missing folder is never reached.
                let mut below: HashMap<&str, Vec<&TreeRow>> = HashMap::new();
                for row in &tree.nodes {
                    let parent = row.parent_id.as_deref().unwrap_or(&collection.id);
                    below.entry(parent).or_default().push(row);
                }
                let mut examples: HashMap<&str, Vec<&ExampleLine>> = HashMap::new();
                for line in &tree.examples {
                    examples.entry(&line.node_id).or_default().push(line);
                }
                self.entries.insert(
                    id,
                    Entry {
                        item: Item::Collection {
                            id: collection.id.clone(),
                        },
                        parent: None,
                        marked: collection.untrusted,
                        has_scripts: collection.has_scripts,
                    },
                );
                let above = Above {
                    id,
                    off: collection.untrusted,
                };
                let children = self.children(&collection.id, above, &below, &examples);
                Node {
                    id,
                    name: collection.name.clone(),
                    kind: NodeKind::Collection,
                    scripts_off: collection.untrusted && collection.has_scripts,
                    children,
                }
            })
            .collect();
    }

    fn children(
        &mut self,
        parent_id: &str,
        above: Above,
        below: &HashMap<&str, Vec<&TreeRow>>,
        examples: &HashMap<&str, Vec<&ExampleLine>>,
    ) -> Vec<Node> {
        let Some(rows) = below.get(parent_id) else {
            return Vec::new();
        };
        rows.iter()
            .map(|row| {
                let id = self.ids.number(&row.id);
                let (kind, item, children) = if row.is_folder {
                    let above = Above {
                        id,
                        off: above.off || row.untrusted,
                    };
                    let children = self.children(&row.id, above, below, examples);
                    (
                        NodeKind::Folder,
                        Item::Folder { id: row.id.clone() },
                        children,
                    )
                } else {
                    let method = row.method.clone().unwrap_or_default();
                    let saved = examples.get(row.id.as_str()).map_or(&[][..], |list| list);
                    (
                        NodeKind::Request { method },
                        Item::Request { id: row.id.clone() },
                        self.examples(id, saved),
                    )
                };
                self.entries.insert(
                    id,
                    Entry {
                        item,
                        parent: Some(above.id),
                        marked: row.untrusted,
                        has_scripts: row.has_scripts,
                    },
                );
                Node {
                    id,
                    name: row.name.clone().unwrap_or_default(),
                    kind,
                    // What lies in something with a shield does not get one of its own.
                    scripts_off: row.untrusted && row.has_scripts && !above.off,
                    children,
                }
            })
            .collect()
    }

    fn examples(&mut self, request: NodeId, saved: &[&ExampleLine]) -> Vec<Node> {
        saved
            .iter()
            .map(|line| {
                let id = self.ids.number(&line.id);
                let item = Item::Example {
                    id: line.id.clone(),
                };
                let parent = Some(request);
                let entry = Entry {
                    item,
                    parent,
                    marked: false,
                    has_scripts: false,
                };
                self.entries.insert(id, entry);
                let code = line.code.and_then(|code| u16::try_from(code).ok());
                Node {
                    id,
                    name: line.name.clone().unwrap_or_default(),
                    kind: NodeKind::Example { code },
                    scripts_off: false,
                    children: Vec::new(),
                }
            })
            .collect()
    }

    pub fn roots(&self) -> &[Node] {
        &self.roots
    }

    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    /// The number of rows if everything were open. Only the tests ask for it so far.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// The number that stands for this store id, also before the item is in the tree.
    pub fn number(&mut self, store_id: &str) -> NodeId {
        self.ids.number(store_id)
    }

    /// The store id behind a number, also of an item that left the tree.
    pub fn store_id(&self, id: NodeId) -> Option<&str> {
        self.ids.text(id)
    }

    /// The number of an item that is in the tree now.
    pub fn find(&self, store_id: &str) -> Option<NodeId> {
        let id = self.ids.find(store_id)?;
        self.entries.contains_key(&id).then_some(id)
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.entries.contains_key(&id)
    }

    pub fn item(&self, id: NodeId) -> Option<&Item> {
        self.entries.get(&id).map(|entry| &entry.item)
    }

    /// Whether something on the path down to the item, or the item itself, keeps its scripts
    /// from running.
    pub fn is_untrusted(&self, id: NodeId) -> bool {
        let marked = |id: &NodeId| self.entries.get(id).is_some_and(|entry| entry.marked);
        self.chain(id).iter().any(marked)
    }

    /// Whether there are scripts in the item, at some depth.
    pub fn has_scripts(&self, id: NodeId) -> bool {
        self.entries.get(&id).is_some_and(|entry| entry.has_scripts)
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.entries.get(&id)?.parent
    }

    /// The numbers from the collection down to the item itself.
    pub fn chain(&self, id: NodeId) -> Vec<NodeId> {
        let mut chain = Vec::new();
        let mut at = Some(id).filter(|id| self.entries.contains_key(id));
        while let Some(id) = at {
            chain.push(id);
            at = self.parent(id);
            // A loop cannot come from the store; this only keeps a mistake from hanging.
            if chain.len() > self.entries.len() {
                return Vec::new();
            }
        }
        chain.reverse();
        chain
    }

    /// True if `id` is `ancestor` or lies somewhere below it.
    pub fn is_inside(&self, id: NodeId, ancestor: NodeId) -> bool {
        self.chain(id).contains(&ancestor)
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        let mut nodes = &self.roots;
        let mut found = None;
        for step in self.chain(id) {
            let node = nodes.iter().find(|node| node.id == step)?;
            nodes = &node.children;
            found = Some(node);
        }
        found
    }

    /// The rows next to the item, the item included, in their order.
    pub fn siblings(&self, id: NodeId) -> &[Node] {
        match self.parent(id) {
            Some(parent) => self.node(parent).map_or(&[], |node| &node.children),
            None => &self.roots,
        }
    }

    /// The names from the collection down to the item with this store id.
    pub fn names(&self, store_id: &str) -> Vec<&str> {
        let Some(id) = self.find(store_id) else {
            return Vec::new();
        };
        let mut nodes = &self.roots;
        let mut names = Vec::new();
        for step in self.chain(id) {
            let Some(node) = nodes.iter().find(|node| node.id == step) else {
                break;
            };
            names.push(node.name.as_str());
            nodes = &node.children;
        }
        names
    }

    pub fn counts(&self, id: NodeId) -> Counts {
        fn add(nodes: &[Node], counts: &mut Counts) {
            for node in nodes {
                match node.kind {
                    NodeKind::Request { .. } => counts.requests += 1,
                    NodeKind::Example { .. } => {}
                    _ => counts.folders += 1,
                }
                add(&node.children, counts);
            }
        }
        let mut counts = Counts::default();
        if let Some(node) = self.node(id) {
            add(&node.children, &mut counts);
        }
        counts
    }

    /// The end of a collection or folder, as the place for something new.
    pub fn end_of(&self, id: NodeId) -> Option<Place> {
        match self.item(id)? {
            Item::Collection { id } => Some(Place::in_collection(id.clone())),
            Item::Folder { id } => Some(Place::in_folder(id.clone())),
            Item::Request { .. } | Item::Example { .. } => None,
        }
    }

    /// What the store has to do to put `moved` next to or into `target`. `None` for a move
    /// that the shape of the tree does not allow.
    pub fn move_for(&self, moved: NodeId, target: NodeId, place: DropPlace) -> Option<MoveCall> {
        let source = self.item(moved)?;
        let onto = self.item(target)?;
        // An example belongs to its request and has no place that could be named.
        if source.is_example() || onto.is_example() {
            return None;
        }
        if moved == target || self.is_inside(target, moved) {
            return None;
        }
        let beside = |id: &str| match place {
            DropPlace::Before => Some(Position::Before(id.to_owned())),
            DropPlace::After => Some(Position::After(id.to_owned())),
            DropPlace::Into => None,
        };
        if let Item::Collection { id } = source {
            // A collection only moves among collections.
            let Item::Collection { id: other } = onto else {
                return None;
            };
            return Some(MoveCall::Collection {
                id: id.clone(),
                position: beside(other)?,
            });
        }
        let id = source.id().to_owned();
        if place == DropPlace::Into {
            return Some(MoveCall::Node {
                id,
                place: self.end_of(target)?,
            });
        }
        // Next to a collection is the top level, where only collections are.
        let parent = match self.item(self.parent(target)?)? {
            Item::Collection { id } => Parent::Collection(id.clone()),
            Item::Folder { id } => Parent::Folder(id.clone()),
            Item::Request { .. } | Item::Example { .. } => return None,
        };
        Some(MoveCall::Node {
            id,
            place: Place {
                parent,
                position: beside(onto.id())?,
            },
        })
    }

    /// Does the move in the tree here, before the store has answered. False, and nothing
    /// changes, for a move that is not allowed.
    pub fn apply_move(&mut self, moved: NodeId, target: NodeId, place: DropPlace) -> bool {
        let parent = match place {
            DropPlace::Into => Some(target),
            DropPlace::Before | DropPlace::After => self.parent(target),
        };
        if !tree::move_node(&mut self.roots, moved, target, place) {
            return false;
        }
        if let Some(entry) = self.entries.get_mut(&moved) {
            entry.parent = parent;
        }
        true
    }

    /// One place up or down among the siblings. False at the end of the list.
    pub fn apply_step(&mut self, id: NodeId, up: bool) -> bool {
        tree::move_step(&mut self.roots, id, up)
    }

    pub fn rename(&mut self, id: NodeId, name: &str) {
        fn find<'a>(nodes: &'a mut [Node], chain: &[NodeId]) -> Option<&'a mut Node> {
            let (first, rest) = chain.split_first()?;
            let node = nodes.iter_mut().find(|node| node.id == *first)?;
            if rest.is_empty() {
                Some(node)
            } else {
                find(&mut node.children, rest)
            }
        }
        let chain = self.chain(id);
        if let Some(node) = find(&mut self.roots, &chain) {
            name.clone_into(&mut node.name);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use api_store::CollectionRow;

    use super::*;

    fn row(id: &str, parent: Option<&str>, folder: bool) -> TreeRow {
        TreeRow {
            id: id.to_owned(),
            parent_id: parent.map(str::to_owned),
            is_folder: folder,
            name: Some(id.to_uppercase()),
            method: (!folder).then(|| "GET".to_owned()),
            url: None,
            untrusted: false,
            has_scripts: false,
        }
    }

    fn collection(id: &str, nodes: Vec<TreeRow>) -> CollectionTree {
        CollectionTree {
            collection: CollectionRow {
                id: id.to_owned(),
                workspace_id: "w".to_owned(),
                name: id.to_uppercase(),
                untrusted: false,
                has_scripts: false,
                rev: 1,
            },
            nodes,
            examples: Vec::new(),
        }
    }

    /// c1: f1 (r1, f2 (r2)), r3. c2: r4.
    fn sample() -> Forest {
        let mut forest = Forest::default();
        forest.set(&[
            collection(
                "c1",
                vec![
                    row("f1", None, true),
                    row("r1", Some("f1"), false),
                    row("f2", Some("f1"), true),
                    row("r2", Some("f2"), false),
                    row("r3", None, false),
                ],
            ),
            collection("c2", vec![row("r4", None, false)]),
        ]);
        forest
    }

    fn id(forest: &Forest, store_id: &str) -> NodeId {
        forest.find(store_id).unwrap()
    }

    fn names(nodes: &[Node]) -> Vec<&str> {
        nodes.iter().map(|node| node.name.as_str()).collect()
    }

    #[test]
    fn the_tree_is_built_from_the_top_in_the_order_of_the_store() {
        let forest = sample();
        assert_eq!(names(forest.roots()), ["C1", "C2"]);
        let c1 = &forest.roots()[0];
        assert_eq!(names(&c1.children), ["F1", "R3"]);
        assert_eq!(names(&c1.children[0].children), ["R1", "F2"]);
        assert_eq!(forest.names("r2"), ["C1", "F1", "F2", "R2"]);
        assert_eq!(forest.names("c2"), ["C2"]);
        assert!(forest.names("nothing").is_empty());
        assert_eq!(forest.len(), 8);
        assert_eq!(
            forest.counts(id(&forest, "c1")),
            Counts {
                requests: 3,
                folders: 2
            }
        );
        assert_eq!(forest.counts(id(&forest, "r3")), Counts::default());
    }

    #[test]
    fn a_top_level_row_may_name_its_collection_as_parent() {
        let mut forest = Forest::default();
        forest.set(&[collection("c1", vec![row("r1", Some("c1"), false)])]);
        assert_eq!(forest.names("r1"), ["C1", "R1"]);
    }

    #[test]
    fn rows_below_a_folder_that_is_gone_are_not_shown() {
        let mut forest = Forest::default();
        forest.set(&[collection(
            "c1",
            vec![row("r1", None, false), row("r9", Some("deleted"), false)],
        )]);
        assert_eq!(forest.len(), 2);
        assert!(forest.find("r9").is_none());
    }

    #[test]
    fn examples_hang_below_their_request_and_count_for_nothing() {
        let mut forest = sample();
        let mut tree = collection("c1", vec![row("r1", None, false), row("r2", None, false)]);
        let example = |id: &str, node: &str, code| ExampleLine {
            id: id.to_owned(),
            node_id: node.to_owned(),
            name: Some(id.to_uppercase()),
            code,
        };
        tree.examples = vec![
            example("e1", "r1", Some(200)),
            example("e2", "r1", None),
            example("e3", "gone", Some(404)),
        ];
        forest.set(&[tree]);
        assert_eq!(forest.names("e2"), ["C1", "R1", "E2"]);
        assert!(forest.find("e3").is_none(), "its request is in the trash");
        let (c1, r1, r2) = (id(&forest, "c1"), id(&forest, "r1"), id(&forest, "r2"));
        let e1 = id(&forest, "e1");
        let kind = &forest.node(e1).unwrap().kind;
        assert_eq!(*kind, NodeKind::Example { code: Some(200) });
        let counts = forest.counts(c1);
        assert_eq!((counts.requests, counts.folders), (2, 0));
        for place in [DropPlace::Before, DropPlace::After, DropPlace::Into] {
            assert_eq!(forest.move_for(e1, r2, place), None);
            assert_eq!(forest.move_for(r2, e1, place), None);
        }
        assert!(forest.end_of(r1).is_none());
        assert!(forest.end_of(e1).is_none());
    }

    #[test]
    fn an_item_keeps_its_number_when_the_tree_is_read_again() {
        let mut forest = sample();
        let before = id(&forest, "r2");
        forest.set(&[collection("c1", vec![row("r2", None, false)])]);
        assert_eq!(id(&forest, "r2"), before);
        assert!(forest.find("r1").is_none(), "gone from the tree");
        assert_eq!(forest.names("r2"), ["C1", "R2"]);
    }

    #[test]
    fn a_place_in_the_tree_is_named_for_the_store() {
        let forest = sample();
        let n = |store_id: &str| id(&forest, store_id);
        // Into a folder and into a collection: the end of it.
        assert_eq!(
            forest.move_for(n("r3"), n("f2"), DropPlace::Into),
            Some(MoveCall::Node {
                id: "r3".into(),
                place: Place::in_folder("f2")
            })
        );
        assert_eq!(
            forest.move_for(n("r1"), n("c2"), DropPlace::Into),
            Some(MoveCall::Node {
                id: "r1".into(),
                place: Place::in_collection("c2")
            })
        );
        // Next to a row: the parent of that row, before or after it.
        assert_eq!(
            forest.move_for(n("r3"), n("r2"), DropPlace::Before),
            Some(MoveCall::Node {
                id: "r3".into(),
                place: Place {
                    parent: Parent::Folder("f2".into()),
                    position: Position::Before("r2".into())
                }
            })
        );
        assert_eq!(
            forest.move_for(n("r2"), n("f1"), DropPlace::After),
            Some(MoveCall::Node {
                id: "r2".into(),
                place: Place {
                    parent: Parent::Collection("c1".into()),
                    position: Position::After("f1".into())
                }
            })
        );
        assert_eq!(
            forest.move_for(n("c2"), n("c1"), DropPlace::Before),
            Some(MoveCall::Collection {
                id: "c2".into(),
                position: Position::Before("c1".into())
            })
        );
    }

    #[test]
    fn moves_that_break_the_shape_of_the_tree_are_refused() {
        let mut forest = sample();
        let n = |store_id: &str| forest.find(store_id).unwrap();
        let refused = [
            // Onto itself, and into its own inside.
            (n("f1"), n("f1"), DropPlace::Into),
            (n("f1"), n("f2"), DropPlace::Into),
            (n("f1"), n("r2"), DropPlace::Before),
            // A request holds nothing.
            (n("r3"), n("r1"), DropPlace::Into),
            // Only collections are at the top, and a collection is never inside anything.
            (n("r3"), n("c2"), DropPlace::Before),
            (n("c2"), n("c1"), DropPlace::Into),
            (n("c2"), n("f1"), DropPlace::After),
        ];
        for (moved, target, place) in refused {
            assert_eq!(forest.move_for(moved, target, place), None, "{place:?}");
            assert!(!forest.apply_move(moved, target, place), "{place:?}");
        }
        assert_eq!(names(&forest.roots()[0].children), ["F1", "R3"]);
    }

    #[test]
    fn a_move_here_changes_the_tree_and_the_parent() {
        let mut forest = sample();
        let (r3, f2, c1) = (id(&forest, "r3"), id(&forest, "f2"), id(&forest, "c1"));
        assert_eq!(forest.parent(r3), Some(c1));
        assert!(forest.apply_move(r3, f2, DropPlace::Into));
        assert_eq!(forest.parent(r3), Some(f2));
        assert_eq!(forest.names("r3"), ["C1", "F1", "F2", "R3"]);
        assert_eq!(names(forest.siblings(r3)), ["R2", "R3"]);
        assert!(forest.apply_step(r3, true));
        assert_eq!(names(forest.siblings(r3)), ["R3", "R2"]);
        assert!(!forest.apply_step(r3, true), "already first");
        forest.rename(r3, "Renamed");
        assert_eq!(forest.names("r3"), ["C1", "F1", "F2", "Renamed"]);
    }

    #[test]
    fn two_thousand_rows_are_built_and_searched_quickly() {
        let mut nodes = Vec::new();
        for folder in 0..100 {
            let folder_id = format!("f{folder}");
            nodes.push(row(&folder_id, None, true));
            for request in 0..19 {
                nodes.push(row(
                    &format!("r{folder}-{request}"),
                    Some(&folder_id),
                    false,
                ));
            }
        }
        assert_eq!(nodes.len(), 2_000);
        let trees = [collection("c1", nodes)];
        let mut forest = Forest::default();
        let start = std::time::Instant::now();
        forest.set(&trees);
        let built = start.elapsed();
        let start = std::time::Instant::now();
        for folder in 0..100 {
            assert_eq!(forest.names(&format!("r{folder}-18")).len(), 3);
        }
        let searched = start.elapsed();
        assert_eq!(forest.len(), 2_001);
        // Far below a frame on any machine; the limits only catch a quadratic mistake.
        assert!(built.as_millis() < 50, "{built:?}");
        assert!(searched.as_millis() < 50, "{searched:?}");
    }
}
