//! Flat list of the visible rows of a collection tree.

use std::collections::HashSet;

use super::nav::{NavKey, step};

pub type NodeId = u64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeKind {
    Collection { untrusted: bool },
    Folder,
    Request { method: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: NodeId,
    pub name: String,
    pub kind: NodeKind,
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
        node.name.to_lowercase().contains(filter) || node.children.iter().any(|c| matches(c, filter))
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
            let container = !matches!(node.kind, NodeKind::Request { .. });
            let open = !filter.is_empty() || expanded.contains(&node.id);
            rows.push(FlatRow {
                id: node.id,
                parent,
                depth,
                name: node.name.clone(),
                kind: node.kind.clone(),
                expanded: container.then_some(open),
            });
            if open {
                walk(&node.children, Some(node.id), depth + 1, expanded, filter, rows);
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
        (NavKey::Right, Some(FlatRow { id, expanded: Some(false), .. })) => TreeEffect::Expand(*id),
        (NavKey::Right, Some(FlatRow { id, expanded: Some(true), .. })) => {
            let next = current.map_or(0, |i| i + 1);
            match rows.get(next) {
                Some(child) if child.parent == Some(*id) => TreeEffect::Select(next),
                _ => TreeEffect::None,
            }
        }
        (NavKey::Right, Some(_)) => TreeEffect::None,
        (NavKey::Left, Some(FlatRow { id, expanded: Some(true), .. })) => TreeEffect::Collapse(*id),
        (NavKey::Left, Some(FlatRow { parent, .. })) => parent
            .and_then(|p| rows.iter().position(|r| r.id == p))
            .map_or(TreeEffect::None, TreeEffect::Select),
        _ => match step(current, rows.len(), key, page) {
            Some(next) if Some(next) != current => TreeEffect::Select(next),
            _ => TreeEffect::None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Node> {
        let request = |id, name: &str| Node {
            id,
            name: name.into(),
            kind: NodeKind::Request { method: "GET".into() },
            children: vec![],
        };
        vec![Node {
            id: 1,
            name: "Toko API".into(),
            kind: NodeKind::Collection { untrusted: false },
            children: vec![
                Node { id: 2, name: "Auth".into(), kind: NodeKind::Folder, children: vec![request(3, "Login")] },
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
        assert_eq!(on_key(&rows, Some(1), NavKey::Right, 9), TreeEffect::Expand(2));
        assert_eq!(on_key(&rows, Some(0), NavKey::Right, 9), TreeEffect::Select(1));
        assert_eq!(on_key(&rows, Some(2), NavKey::Left, 9), TreeEffect::Select(0));
        assert_eq!(on_key(&rows, Some(0), NavKey::Left, 9), TreeEffect::Collapse(1));
        assert_eq!(on_key(&rows, Some(2), NavKey::Down, 9), TreeEffect::None);
        assert_eq!(on_key(&rows, None, NavKey::Down, 9), TreeEffect::Select(0));
        assert_eq!(on_key(&[], None, NavKey::Down, 9), TreeEffect::None);
    }
}
