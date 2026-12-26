//! Flat list of the visible rows of a collection tree.

use std::collections::HashSet;

use super::nav::{NavKey, step};

pub type NodeId = u64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeKind {
    Collection,
    Folder,
    /// Its examples are its children.
    Request {
        method: String,
    },
    /// A response that was kept, with its status code.
    Example {
        code: Option<u16>,
    },
    /// In the list of environments, with the color that the user chose.
    Environment {
        color: Option<[u8; 3]>,
        active: bool,
    },
}

impl NodeKind {
    /// Collections and folders: other rows can be put into them.
    pub fn is_container(&self) -> bool {
        matches!(self, Self::Collection | Self::Folder)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: NodeId,
    pub name: String,
    pub kind: NodeKind,
    /// It has scripts that do not run until the user trusts them. The row shows a shield.
    pub scripts_off: bool,
    pub children: Vec<Node>,
}

/// One visible row. `node` is a path into the tree, found again by `Tree::node`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatRow {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub depth: u16,
    pub name: String,
    pub kind: NodeKind,
    pub scripts_off: bool,
    pub expanded: Option<bool>,
}

/// What a key does to the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeEffect {
    None,
    Select(usize),
    Expand(NodeId),
    Collapse(NodeId),
}

/// Lists the visible rows. A filter also shows the parents of every match and
/// ignores which rows are expanded.
pub fn flatten(roots: &[Node], expanded: &HashSet<NodeId>, filter: &str) -> Vec<FlatRow> {
    fn matches(node: &Node, filter: &str) -> bool {
        node.name.to_lowercase().contains(filter)
            || node.children.iter().any(|c| matches(c, filter))
    }
    fn walk(
        nodes: &[Node],
        parent: Option<NodeId>,
        depth: u16,
        expanded: &HashSet<NodeId>,
        filter: &str,
        rows: &mut Vec<FlatRow>,
    ) {
        for node in nodes {
            if !filter.is_empty() && !matches(node, filter) {
                continue;
            }
            let container = node.kind.is_container() || !node.children.is_empty();
            let open = !filter.is_empty() || expanded.contains(&node.id);
            rows.push(FlatRow {
                id: node.id,
                parent,
                depth,
                name: node.name.clone(),
                kind: node.kind.clone(),
                scripts_off: node.scripts_off,
                expanded: container.then_some(open),
            });
            if open {
                walk(
                    &node.children,
                    Some(node.id),
                    depth.saturating_add(1),
                    expanded,
                    filter,
                    rows,
                );
            }
        }
    }
    let mut rows = Vec::new();
    walk(roots, None, 0, expanded, &filter.to_lowercase(), &mut rows);
    rows
}

/// Keyboard pattern of an ARIA tree.
pub fn on_key(rows: &[FlatRow], current: Option<usize>, key: NavKey, page: usize) -> TreeEffect {
    let row = current.and_then(|i| rows.get(i));
    match (key, row) {
        (
            NavKey::Right,
            Some(FlatRow {
                id,
                expanded: Some(false),
                ..
            }),
        ) => TreeEffect::Expand(*id),
        (
            NavKey::Right,
            Some(FlatRow {
                id,
                expanded: Some(true),
                ..
            }),
        ) => {
            let next = current.map_or(0, |i| i + 1);
            match rows.get(next) {
                Some(child) if child.parent == Some(*id) => TreeEffect::Select(next),
                _ => TreeEffect::None,
            }
        }
        (NavKey::Right, Some(_)) => TreeEffect::None,
        (
            NavKey::Left,
            Some(FlatRow {
                id,
                expanded: Some(true),
                ..
            }),
        ) => TreeEffect::Collapse(*id),
        (NavKey::Left, Some(FlatRow { parent, .. })) => parent
            .and_then(|p| rows.iter().position(|r| r.id == p))
            .map_or(TreeEffect::None, TreeEffect::Select),
        _ => match step(current, rows.len(), key, page) {
            Some(next) if Some(next) != current => TreeEffect::Select(next),
            _ => TreeEffect::None,
        },
    }
}

/// Where a dragged row lands relative to the row below the mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropPlace {
    Before,
    After,
    /// As the last child of a collection or folder.
    Into,
}

/// A place where the dragged row may land.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DropTarget {
    /// Index of the row that shows the mark.
    pub row: usize,
    pub target: NodeId,
    pub place: DropPlace,
    /// The parent after the move. `None` for a collection.
    pub parent: Option<NodeId>,
    /// Level of the row after the move. The drop line starts there.
    pub depth: u16,
}

/// Finds where row `dragged` may land when the mouse is on row `over`, `part`
/// of the way down in it (0 to 1).
///
/// A collection only moves between collections. Requests and folders go
/// into a collection or folder, or before or after a request or folder.
/// Nothing can be dropped on itself or into its own children. An example stays
/// below its request, and stands for it when something else is dropped on it.
pub fn drop_target(
    rows: &[FlatRow],
    dragged: NodeId,
    over: usize,
    part: f32,
) -> Option<DropTarget> {
    let from = rows.iter().position(|r| r.id == dragged)?;
    let source = &rows[from];
    if matches!(source.kind, NodeKind::Example { .. }) {
        return None;
    }
    let row = rows.get(over)?;
    if let (NodeKind::Example { .. }, Some(parent)) = (&row.kind, row.parent) {
        let request = rows[..over].iter().rposition(|r| r.id == parent)?;
        return drop_target(rows, dragged, request, 1.0);
    }
    // The rows right after the dragged one that are deeper are its children.
    let own = rows[from + 1..]
        .iter()
        .take_while(|r| r.depth > source.depth)
        .count();
    if (from..=from + own).contains(&over) {
        return None;
    }
    if matches!(source.kind, NodeKind::Collection) {
        // Any row of a collection stands for that collection.
        let top = (0..=over).rev().find(|i| rows[*i].depth == 0)?;
        let place = if top == over && part < 0.5 {
            DropPlace::Before
        } else {
            DropPlace::After
        };
        let row = if place == DropPlace::After {
            // The line goes below the last visible row of the collection.
            top + rows[top + 1..].iter().take_while(|r| r.depth > 0).count()
        } else {
            top
        };
        if rows[top].id == dragged {
            return None;
        }
        return Some(DropTarget {
            row,
            target: rows[top].id,
            place,
            parent: None,
            depth: 0,
        });
    }
    let is_container = row.kind.is_container();
    let is_collection = matches!(row.kind, NodeKind::Collection);
    let open_with_children = row.expanded == Some(true)
        && rows
            .get(over + 1)
            .is_some_and(|next| next.depth > row.depth);
    let place = match (is_container, part) {
        // A request cannot stand next to a collection, only in it.
        (true, _) if is_collection => DropPlace::Into,
        (true, part) if part < 0.25 => DropPlace::Before,
        // Below an open folder is its first child, so the folder takes it.
        (true, part) if part > 0.75 && !open_with_children => DropPlace::After,
        (true, _) => DropPlace::Into,
        (false, part) if part < 0.5 => DropPlace::Before,
        (false, _) => DropPlace::After,
    };
    let (parent, depth) = match place {
        DropPlace::Into => (Some(row.id), row.depth.saturating_add(1)),
        _ => (row.parent, row.depth),
    };
    // Behind a request that shows its examples is below the last one of them.
    let examples = match place {
        DropPlace::After => rows[over + 1..]
            .iter()
            .take_while(|r| r.depth > row.depth)
            .count(),
        _ => 0,
    };
    Some(DropTarget {
        row: over + examples,
        target: row.id,
        place,
        parent,
        depth,
    })
}

/// State of one drag in the tree. Feed it the events of the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeDrag {
    dragged: Option<NodeId>,
    target: Option<DropTarget>,
}

impl TreeDrag {
    /// The row with this index is picked up.
    pub fn start(&mut self, rows: &[FlatRow], index: usize) {
        self.dragged = rows.get(index).map(|r| r.id);
        self.target = None;
    }

    /// The mouse is on row `over`. Below the last row the last row counts.
    pub fn over(&mut self, rows: &[FlatRow], over: Option<usize>, part: f32) {
        let Some(dragged) = self.dragged else { return };
        self.target = match over {
            Some(over) => drop_target(rows, dragged, over, part),
            None => rows
                .len()
                .checked_sub(1)
                .and_then(|last| drop_target(rows, dragged, last, 1.0)),
        };
    }

    /// The mouse left the list: a drop now moves nothing.
    pub fn out(&mut self) {
        self.target = None;
    }

    pub fn dragged(&self) -> Option<NodeId> {
        self.dragged
    }

    /// Where the row would land now. Show it with the drop mark of the list.
    pub fn target(&self) -> Option<DropTarget> {
        self.target
    }

    /// The closed folder or collection that the mouse rests on. Expand it.
    pub fn folder_to_open(&self, rows: &[FlatRow]) -> Option<NodeId> {
        let target = self.target.filter(|t| t.place == DropPlace::Into)?;
        let row = rows.get(target.row)?;
        (row.expanded == Some(false)).then_some(row.id)
    }

    /// The button was released: the row to move and where to. Ends the drag.
    pub fn finish(&mut self) -> Option<(NodeId, DropTarget)> {
        let dragged = self.dragged.take()?;
        self.target.take().map(|target| (dragged, target))
    }

    pub fn cancel(&mut self) {
        *self = Self::default();
    }
}

fn contains(node: &Node, id: NodeId) -> bool {
    node.id == id || node.children.iter().any(|c| contains(c, id))
}

fn take(nodes: &mut Vec<Node>, id: NodeId) -> Option<Node> {
    if let Some(at) = nodes.iter().position(|n| n.id == id) {
        return Some(nodes.remove(at));
    }
    nodes.iter_mut().find_map(|n| take(&mut n.children, id))
}

fn put(nodes: &mut Vec<Node>, node: Node, target: NodeId, place: DropPlace) -> Result<(), Node> {
    if let Some(at) = nodes.iter().position(|n| n.id == target) {
        match place {
            DropPlace::Before => nodes.insert(at, node),
            DropPlace::After => nodes.insert(at + 1, node),
            DropPlace::Into => nodes[at].children.push(node),
        }
        return Ok(());
    }
    let mut node = node;
    for parent in nodes.iter_mut() {
        match put(&mut parent.children, node, target, place) {
            Ok(()) => return Ok(()),
            Err(back) => node = back,
        }
    }
    Err(node)
}

/// Moves a node next to or into `target`. Returns false, and changes
/// nothing, when one of them is missing, `target` is inside the node, or
/// the tree would get a shape that cannot be saved: only collections are at
/// the top, a collection is never inside anything, and a request has only its
/// examples, which stay with it. [`drop_target`] offers only moves that are allowed here.
pub fn move_node(roots: &mut Vec<Node>, id: NodeId, target: NodeId, place: DropPlace) -> bool {
    let (Some(source), Some(onto)) = (find(roots, id), find(roots, target)) else {
        return false;
    };
    if id == target || contains(source, target) {
        return false;
    }
    let is_collection = |node: &Node| matches!(node.kind, NodeKind::Collection);
    let is_example = |node: &Node| matches!(node.kind, NodeKind::Example { .. });
    if is_example(source) || is_example(onto) {
        return false;
    }
    let allowed = match place {
        DropPlace::Into => !is_collection(source) && onto.kind.is_container(),
        // Next to a collection is the top level.
        DropPlace::Before | DropPlace::After => is_collection(source) == is_collection(onto),
    };
    if !allowed {
        return false;
    }
    let Some(node) = take(roots, id) else {
        return false;
    };
    put(roots, node, target, place).is_ok()
}

fn find(nodes: &[Node], id: NodeId) -> Option<&Node> {
    nodes.iter().find_map(|n| {
        if n.id == id {
            Some(n)
        } else {
            find(&n.children, id)
        }
    })
}

/// Moves a node one place up or down among its siblings: the menu commands
/// "Move up" and "Move down", which stand in for dragging.
pub fn move_step(roots: &mut [Node], id: NodeId, up: bool) -> bool {
    fn step(nodes: &mut [Node], id: NodeId, up: bool) -> Option<bool> {
        if let Some(at) = nodes.iter().position(|n| n.id == id) {
            let to = if up {
                at.checked_sub(1)
            } else {
                Some(at + 1).filter(|t| *t < nodes.len())
            };
            return Some(to.map(|to| nodes.swap(at, to)).is_some());
        }
        nodes.iter_mut().find_map(|n| step(&mut n.children, id, up))
    }
    step(roots, id, up).unwrap_or(false)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn sample() -> Vec<Node> {
        let request = |id, name: &str| Node {
            id,
            name: name.into(),
            kind: NodeKind::Request {
                method: "GET".into(),
            },
            scripts_off: false,
            children: vec![],
        };
        vec![Node {
            id: 1,
            name: "Toko API".into(),
            kind: NodeKind::Collection,
            scripts_off: false,
            children: vec![
                Node {
                    id: 2,
                    name: "Auth".into(),
                    kind: NodeKind::Folder,
                    scripts_off: false,
                    children: vec![request(3, "Login")],
                },
                request(4, "Status"),
            ],
        }]
    }

    #[test]
    fn collapsed_rows_are_hidden_and_a_filter_shows_parents() {
        let ids = |rows: Vec<FlatRow>| rows.into_iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(ids(flatten(&sample(), &HashSet::new(), "")), [1]);
        assert_eq!(ids(flatten(&sample(), &HashSet::from([1]), "")), [1, 2, 4]);
        assert_eq!(ids(flatten(&sample(), &HashSet::new(), "LOG")), [1, 2, 3]);
    }

    #[test]
    fn arrow_keys_follow_the_tree_pattern() {
        let rows = flatten(&sample(), &HashSet::from([1]), "");
        assert_eq!(
            on_key(&rows, Some(1), NavKey::Right, 9),
            TreeEffect::Expand(2)
        );
        assert_eq!(
            on_key(&rows, Some(0), NavKey::Right, 9),
            TreeEffect::Select(1)
        );
        assert_eq!(
            on_key(&rows, Some(2), NavKey::Left, 9),
            TreeEffect::Select(0)
        );
        assert_eq!(
            on_key(&rows, Some(0), NavKey::Left, 9),
            TreeEffect::Collapse(1)
        );
        assert_eq!(on_key(&rows, Some(2), NavKey::Down, 9), TreeEffect::None);
        assert_eq!(on_key(&rows, None, NavKey::Down, 9), TreeEffect::Select(0));
        assert_eq!(on_key(&[], None, NavKey::Down, 9), TreeEffect::None);
    }
    fn two_collections() -> Vec<Node> {
        let mut roots = sample();
        roots[0].children.push(Node {
            id: 5,
            name: "Orders".into(),
            kind: NodeKind::Folder,
            scripts_off: false,
            children: vec![],
        });
        roots.push(Node {
            id: 6,
            name: "Payments".into(),
            kind: NodeKind::Collection,
            scripts_off: true,
            children: vec![],
        });
        roots
    }

    /// Rows: 0 Toko API, 1 Auth (closed), 2 Status, 3 Orders (closed), 4 Payments.
    fn rows() -> Vec<FlatRow> {
        flatten(&two_collections(), &HashSet::from([1]), "")
    }

    #[test]
    fn a_request_lands_before_after_or_in_a_folder_at_the_right_level() {
        let rows = rows();
        let at = |over, part| {
            drop_target(&rows, 4, over, part).map(|t| (t.target, t.place, t.parent, t.depth))
        };
        // On a closed folder: the upper and lower quarter are next to it.
        assert_eq!(at(1, 0.1), Some((2, DropPlace::Before, Some(1), 1)));
        assert_eq!(at(1, 0.5), Some((2, DropPlace::Into, Some(2), 2)));
        assert_eq!(at(1, 0.9), Some((2, DropPlace::After, Some(1), 1)));
        // A request cannot stand next to a collection, only in it.
        assert_eq!(at(0, 0.1), Some((1, DropPlace::Into, Some(1), 1)));
        assert_eq!(at(4, 0.9), Some((6, DropPlace::Into, Some(6), 1)));
        // Not on itself.
        assert_eq!(at(2, 0.5), None);
        assert_eq!(drop_target(&rows, 99, 0, 0.5), None);
        assert_eq!(drop_target(&rows, 4, 99, 0.5), None);
    }

    #[test]
    fn a_folder_cannot_go_into_itself_and_an_open_folder_takes_what_is_dropped_below_it() {
        let rows = flatten(&two_collections(), &HashSet::from([1, 2]), "");
        // Rows: 0 Toko API, 1 Auth (open), 2 Login, 3 Status, 4 Orders, 5 Payments.
        assert_eq!(drop_target(&rows, 2, 2, 0.5), None);
        assert_eq!(drop_target(&rows, 2, 1, 0.5), None);
        let below_open = drop_target(&rows, 4, 1, 0.9).map(|t| (t.place, t.depth));
        assert_eq!(below_open, Some((DropPlace::Into, 2)));
        let on_request = drop_target(&rows, 4, 2, 0.6).map(|t| (t.target, t.place, t.depth));
        assert_eq!(on_request, Some((3, DropPlace::After, 2)));
    }

    #[test]
    fn a_collection_only_moves_between_collections() {
        let rows = rows();
        let at = |over, part| {
            drop_target(&rows, 6, over, part).map(|t| (t.row, t.target, t.place, t.depth))
        };
        assert_eq!(at(0, 0.2), Some((0, 1, DropPlace::Before, 0)));
        // Any row inside the other collection means "after it"; the line is
        // drawn below its last row.
        assert_eq!(at(2, 0.2), Some((3, 1, DropPlace::After, 0)));
        assert_eq!(at(4, 0.5), None);
    }

    #[test]
    fn a_drag_moves_the_node_and_resting_on_a_closed_folder_asks_to_open_it() {
        let mut roots = two_collections();
        let rows = rows();
        let mut drag = TreeDrag::default();
        drag.over(&rows, Some(1), 0.5);
        assert_eq!(drag.target(), None, "nothing is dragged yet");
        drag.start(&rows, 2);
        drag.over(&rows, Some(1), 0.5);
        assert_eq!(drag.folder_to_open(&rows), Some(2));
        drag.over(&rows, Some(1), 0.1);
        assert_eq!(drag.folder_to_open(&rows), None);
        // Below the last row counts as the end of the last row.
        drag.over(&rows, None, 0.0);
        assert_eq!(
            drag.target().map(|t| (t.target, t.place)),
            Some((6, DropPlace::Into))
        );
        let (id, target) = drag.finish().unwrap();
        assert!(move_node(&mut roots, id, target.target, target.place));
        assert_eq!(
            roots[1].children.iter().map(|n| n.id).collect::<Vec<_>>(),
            [4]
        );
        assert_eq!(
            roots[0].children.iter().map(|n| n.id).collect::<Vec<_>>(),
            [2, 5]
        );
        assert_eq!(drag.finish(), None);

        // Into its own child, onto itself, or to a node that is not there.
        let before = roots.clone();
        assert!(!move_node(&mut roots, 1, 2, DropPlace::Into));
        assert!(!move_node(&mut roots, 2, 2, DropPlace::Before));
        assert!(!move_node(&mut roots, 2, 77, DropPlace::Before));
        assert_eq!(roots, before);
        assert!(move_node(&mut roots, 5, 2, DropPlace::Before));
        assert_eq!(
            roots[0].children.iter().map(|n| n.id).collect::<Vec<_>>(),
            [5, 2]
        );
    }

    #[test]
    fn move_up_and_down_stop_at_the_ends() {
        let mut roots = two_collections();
        assert!(move_step(&mut roots, 4, true));
        assert_eq!(
            roots[0].children.iter().map(|n| n.id).collect::<Vec<_>>(),
            [4, 2, 5]
        );
        assert!(!move_step(&mut roots, 4, true));
        assert!(move_step(&mut roots, 1, false));
        assert_eq!(roots.iter().map(|n| n.id).collect::<Vec<_>>(), [6, 1]);
        assert!(!move_step(&mut roots, 1, false));
        assert!(!move_step(&mut roots, 42, false));
    }

    #[test]
    fn a_move_that_would_break_the_shape_of_the_tree_changes_nothing() {
        let mut nodes = sample();
        nodes.push(Node {
            id: 9,
            name: "Second".into(),
            kind: NodeKind::Collection,
            scripts_off: false,
            children: vec![],
        });
        let before = nodes.clone();
        let refused = [
            // A request or folder at the top, next to a collection.
            (4, 1, DropPlace::Before),
            (2, 9, DropPlace::After),
            // Something inside a request.
            (4, 3, DropPlace::Into),
            (2, 4, DropPlace::Into),
            // A collection inside anything, or next to something inside.
            (9, 1, DropPlace::Into),
            (9, 2, DropPlace::Into),
            (9, 4, DropPlace::Before),
            // Into itself or its own children, and rows that are not there.
            (2, 2, DropPlace::Into),
            (2, 3, DropPlace::After),
            (1, 3, DropPlace::Before),
            (77, 1, DropPlace::Into),
            (4, 77, DropPlace::Into),
        ];
        for (id, target, place) in refused {
            assert!(
                !move_node(&mut nodes, id, target, place),
                "{id} {place:?} {target}"
            );
            assert_eq!(nodes, before, "{id} {place:?} {target}");
        }
        // What is allowed still works: collections change places, a request
        // goes into another collection, a folder into a folder.
        assert!(move_node(&mut nodes, 9, 1, DropPlace::Before));
        assert!(move_node(&mut nodes, 4, 9, DropPlace::Into));
        assert!(move_node(&mut nodes, 2, 4, DropPlace::Before));
        let top: Vec<NodeId> = nodes.iter().map(|n| n.id).collect();
        assert_eq!(top, [9, 1]);
        let second: Vec<NodeId> = nodes[0].children.iter().map(|n| n.id).collect();
        assert_eq!(second, [2, 4]);
        assert!(nodes[1].children.is_empty());
    }

    /// c1 (r1 (e1, e2), r2)
    fn with_examples() -> Vec<Node> {
        let example = |id| Node {
            id,
            name: format!("e{id}"),
            kind: NodeKind::Example { code: Some(200) },
            scripts_off: false,
            children: Vec::new(),
        };
        let request = |id, children| Node {
            id,
            name: format!("r{id}"),
            kind: NodeKind::Request {
                method: "GET".to_owned(),
            },
            scripts_off: false,
            children,
        };
        vec![Node {
            id: 1,
            name: "c".to_owned(),
            kind: NodeKind::Collection,
            scripts_off: false,
            children: vec![
                request(2, vec![example(3), example(4)]),
                request(5, Vec::new()),
            ],
        }]
    }

    #[test]
    fn a_request_with_examples_opens_and_one_without_does_not() {
        let roots = with_examples();
        let rows = flatten(&roots, &HashSet::from([1]), "");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].expanded, Some(false));
        assert_eq!(rows[2].expanded, None);
        let rows = flatten(&roots, &HashSet::from([1, 2]), "");
        assert_eq!(
            rows.iter().map(|r| r.id).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5]
        );
        assert_eq!(rows[3].depth, 2);
        // An example is found by its name, below its request.
        let rows = flatten(&roots, &HashSet::new(), "e4");
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), [1, 2, 4]);
    }

    #[test]
    fn an_example_stays_with_its_request_and_stands_for_it() {
        let mut roots = with_examples();
        let rows = flatten(&roots, &HashSet::from([1, 2]), "");
        // Not to be dragged.
        assert_eq!(drop_target(&rows, 3, 4, 0.9), None);
        assert!(!move_node(&mut roots, 3, 5, DropPlace::After));
        assert!(!move_node(&mut roots, 3, 1, DropPlace::Into));
        assert!(!move_node(&mut roots, 5, 3, DropPlace::After));
        assert!(!move_node(&mut roots, 5, 2, DropPlace::Into));
        // On an example, or on the lower half of its request: behind the request, with
        // the line below the last example.
        let wanted = Some(DropTarget {
            row: 3,
            target: 2,
            place: DropPlace::After,
            parent: Some(1),
            depth: 1,
        });
        assert_eq!(drop_target(&rows, 5, 2, 0.1), wanted);
        assert_eq!(drop_target(&rows, 5, 1, 0.9), wanted);
        // The request takes its examples along.
        assert!(move_node(&mut roots, 2, 5, DropPlace::After));
        assert_eq!(roots[0].children[1].children.len(), 2);
    }
}
