//! Random calls into the state models, with arguments no widget sends:
//! offsets behind the end or inside a character, rows and tabs that do not
//! exist, numbers that are not numbers. Nothing may panic, no node of a tree
//! may get lost, and no tab with changes may go without `discard`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashSet;
use std::time::{Duration, Instant};

use api_ui_kit::model::kv::{Cell, Column, KvAction, KvTable};
use api_ui_kit::model::nav::NavKey;
use api_ui_kit::model::shell::{Divider, ResponsePosition, ShellSizes, WORK_MIN};
use api_ui_kit::model::tabs::{CLOSED_MAX, Close, Tab, TabId, Tabs, widths};
use api_ui_kit::model::text::{Action, Field, Motion};
use api_ui_kit::model::tree::{self, DropPlace, Node, NodeKind, TreeDrag};
use api_ui_kit::model::{vars, window};

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }

    /// A number that may be anything, also not a number.
    fn wild(&mut self) -> f32 {
        match self.below(12) {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => f32::NEG_INFINITY,
            3 => 0.0,
            4 => -1.0,
            5 => f32::MAX,
            _ => (self.next() % 4_000_000) as f32 / 1_000.0 - 500.0,
        }
    }
}

const PIECES: [&str; 22] = [
    "a",
    "B",
    " ",
    "{{",
    "}}",
    "{",
    "}",
    ":",
    "/",
    "?",
    "=",
    "&",
    "é",
    "e\u{301}",
    "字",
    "👩‍👩‍👧‍👦",
    "🇮🇩",
    "\u{202e}",
    "\n",
    "\r\n",
    "\u{2028}",
    "\u{0}",
];

fn text(dice: &mut Dice, pieces: usize) -> String {
    (0..dice.below(pieces + 1))
        .map(|_| dice.pick(&PIECES))
        .collect()
}

const MOTIONS: [Motion; 6] = [
    Motion::Left,
    Motion::Right,
    Motion::WordLeft,
    Motion::WordRight,
    Motion::Start,
    Motion::End,
];

fn action(dice: &mut Dice, length: usize) -> Action {
    // Up to a few bytes behind the end, and often inside a character.
    let at = |dice: &mut Dice| dice.below(length + 4);
    match dice.below(15) {
        0 | 1 => Action::Insert(text(dice, 3)),
        2 => Action::Paste(text(dice, 12)),
        3 => Action::Commit(text(dice, 3)),
        4 => Action::Delete(dice.pick(&MOTIONS)),
        5 => Action::Cut,
        6 => {
            let (a, b) = (at(dice), at(dice));
            // Also ranges that run backwards.
            #[allow(clippy::reversed_empty_ranges)]
            Action::Replace(a..b, text(dice, 4))
        }
        7 => Action::Move(dice.pick(&MOTIONS)),
        8 => Action::Select(dice.pick(&MOTIONS)),
        9 => Action::SelectAll,
        10 => Action::Click(at(dice)),
        11 => Action::DragTo(at(dice)),
        12 => Action::SelectWord(at(dice)),
        13 => Action::Undo,
        _ => Action::Redo,
    }
}

fn check_edit(edit: &api_ui_kit::model::text::TextEdit, what: &str) {
    let value = edit.value();
    assert!(edit.cursor() <= value.len(), "{what}");
    assert!(value.is_char_boundary(edit.cursor()), "{what}");
    if let Some(range) = edit.selection() {
        assert!(
            range.start <= range.end && range.end <= value.len(),
            "{what}"
        );
        assert!(
            value.is_char_boundary(range.start) && value.is_char_boundary(range.end),
            "{what}"
        );
        assert_eq!(edit.selected_text(), Some(&value[range]));
    }
}

fn breaks(value: &str) -> usize {
    value
        .chars()
        .filter(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        .count()
}

#[test]
fn text_fields_take_any_action() {
    let start = Instant::now();
    for seed in 1..400 {
        let mut dice = Dice(seed);
        let mut field = Field::new(text(&mut dice, 8));
        for step in 0..300 {
            let action = action(&mut dice, field.value().len());
            // Time moves, so undo steps are joined and split.
            let now = start + Duration::from_millis(step * dice.below(700) as u64);
            let before = field.value().to_owned();
            let changed = field.perform(&action, now);
            let what = format!("seed {seed}, step {step}, {action:?}");
            check_edit(field.edit(), &what);
            if !changed {
                assert_eq!(field.value(), before, "{what}: changed without saying so");
            }
            // What is typed, pasted or comes from an input method is one
            // line. Only a value from a file can bring a line break.
            if matches!(
                action,
                Action::Insert(_) | Action::Paste(_) | Action::Commit(_)
            ) {
                assert!(breaks(field.value()) <= breaks(&before), "{what}");
            }
            // The tokens of whatever is in the field are in bounds.
            let value = field.value();
            let mut end = 0;
            for token in vars::scan(value, dice.below(2) == 0) {
                assert!(token.range.start >= end && token.range.end <= value.len());
                assert!(token.name.start >= token.range.start && token.name.end <= token.range.end);
                assert!(value.get(token.range.clone()).is_some(), "{what}");
                assert!(value.get(token.name.clone()).is_some(), "{what}");
                end = token.range.end;
            }
            for cursor in [0, value.len() / 2, value.len(), value.len() + 3] {
                if let Some(range) = vars::completion(value, cursor) {
                    assert!(value.get(range).is_some(), "{what}");
                }
            }
        }
    }
}

#[test]
fn undo_brings_back_every_earlier_value_in_order() {
    let start = Instant::now();
    for seed in 1..200 {
        let mut dice = Dice(seed * 7);
        let mut field = Field::new("start");
        let mut values = vec![field.value().to_owned()];
        for step in 0..40u64 {
            // More than a second apart, so every edit is a step of its own.
            let now = start + Duration::from_secs(step * 2);
            let action = match dice.below(4) {
                0 => Action::Paste(text(&mut dice, 5)),
                1 => Action::Insert(dice.pick(&["x", "字", "🇮🇩"]).to_owned()),
                2 => Action::Delete(dice.pick(&MOTIONS)),
                _ => Action::Move(dice.pick(&MOTIONS)),
            };
            if field.perform(&action, now)
                && values.last().map(String::as_str) != Some(field.value())
            {
                values.push(field.value().to_owned());
            }
        }
        let now = start + Duration::from_secs(1_000);
        for wanted in values.iter().rev().skip(1) {
            assert!(field.perform(&Action::Undo, now), "seed {seed}");
            assert_eq!(field.value(), wanted, "seed {seed}");
        }
        assert!(
            !field.perform(&Action::Undo, now),
            "nothing is left to undo"
        );
        for wanted in values.iter().skip(1) {
            assert!(field.perform(&Action::Redo, now));
            assert_eq!(field.value(), wanted, "seed {seed}");
        }
    }
}

#[test]
fn tables_take_any_action_and_keep_one_blank_row_at_the_end() {
    let start = Instant::now();
    for seed in 1..300 {
        let mut dice = Dice(seed * 13);
        let mut table = KvTable::new((0..dice.below(5)).map(|i| {
            (
                i % 2 == 0,
                format!("key{i}"),
                "value".to_owned(),
                String::new(),
            )
        }));
        for step in 0..200u64 {
            let ids: Vec<u64> = table.rows().iter().map(|r| r.id).collect();
            // Mostly a real row, sometimes one that is gone or never was.
            let row = if dice.below(6) == 0 {
                dice.next() % 50
            } else {
                dice.pick(&ids)
            };
            let cell = Cell {
                row,
                column: dice.pick(&Column::ALL),
            };
            let length = table.edit(cell).map_or(0, |e| e.value().len());
            let action = match dice.below(8) {
                0..=3 => KvAction::Edit(cell, action(&mut dice, length)),
                4 => KvAction::Toggle(row),
                5 => KvAction::Delete {
                    row,
                    from: (dice.below(2) == 0).then_some(cell),
                },
                6 => KvAction::NextRow(cell),
                _ => KvAction::MoveRow {
                    from: cell,
                    up: dice.below(2) == 0,
                },
            };
            let what = format!("seed {seed}, step {step}, {action:?}");
            let content = |table: &KvTable| -> Vec<(u64, bool, [String; 3])> {
                table
                    .rows()
                    .iter()
                    .map(|r| {
                        let cells = Column::ALL.map(|c| r.edit(c).value().to_owned());
                        (r.id, r.enabled, cells)
                    })
                    .collect()
            };
            let before = content(&table);
            let effect = table.perform(action, start + Duration::from_millis(step * 400));
            // The owner saves the draft when it hears of a change. A change
            // it does not hear of is lost when the process is killed.
            if !effect.changed {
                assert_eq!(content(&table), before, "{what}: changed without saying so");
            }
            let rows = table.rows();
            assert!(rows.last().is_some_and(|r| r.is_blank()), "{what}");
            let unique: HashSet<u64> = rows.iter().map(|r| r.id).collect();
            assert_eq!(unique.len(), rows.len(), "{what}: two rows share an ID");
            if let Some(focus) = effect.focus {
                assert!(
                    table.edit(focus).is_some(),
                    "{what}: focus on a row that is gone"
                );
            }
            for row in rows {
                for column in Column::ALL {
                    check_edit(row.edit(column), &what);
                }
            }
        }
    }
}

fn ids(nodes: &[Node], into: &mut Vec<u64>) {
    for node in nodes {
        into.push(node.id);
        ids(&node.children, into);
    }
}

fn random_tree(dice: &mut Dice) -> Vec<Node> {
    let mut next = 0;
    let level = |dice: &mut Dice, depth: usize, next: &mut u64| -> Vec<Node> {
        fn build(dice: &mut Dice, depth: usize, next: &mut u64) -> Vec<Node> {
            (0..dice.below(5))
                .map(|_| {
                    *next += 1;
                    let id = *next;
                    let folder = depth < 4 && dice.below(2) == 0;
                    Node {
                        id,
                        name: format!("n{id}"),
                        kind: if folder {
                            NodeKind::Folder
                        } else {
                            NodeKind::Request {
                                method: "GET".into(),
                            }
                        },
                        scripts_off: false,
                        children: if folder {
                            build(dice, depth + 1, next)
                        } else {
                            vec![]
                        },
                    }
                })
                .collect()
        }
        build(dice, depth, next)
    };
    (0..1 + dice.below(3))
        .map(|_| {
            next += 1;
            let id = next;
            Node {
                id,
                name: format!("c{id}"),
                kind: NodeKind::Collection,
                scripts_off: dice.below(2) == 0,
                children: level(dice, 1, &mut next),
            }
        })
        .collect()
}

#[test]
fn moving_rows_never_loses_or_doubles_a_node() {
    for seed in 1..400 {
        let mut dice = Dice(seed * 31);
        let mut nodes = random_tree(&mut dice);
        let mut all = Vec::new();
        ids(&nodes, &mut all);
        all.sort_unstable();
        let mut expanded: HashSet<u64> =
            all.iter().copied().filter(|_| dice.below(3) > 0).collect();
        let mut drag = TreeDrag::default();
        // The drop mark was made for the tree as it is now.
        let mut fresh = false;
        for step in 0..200 {
            let rows = tree::flatten(&nodes, &expanded, "");
            let any = |dice: &mut Dice| {
                if dice.below(8) == 0 {
                    dice.next() % 500
                } else {
                    dice.pick(&all)
                }
            };
            let place = dice.pick(&[DropPlace::Before, DropPlace::After, DropPlace::Into]);
            let what = format!("seed {seed}, step {step}");
            match dice.below(9) {
                0 | 1 => {
                    // A move that no drop mark offered: into itself, into
                    // its own child, onto a row that is not there.
                    let (id, target) = (any(&mut dice), any(&mut dice));
                    let before = nodes.clone();
                    if !tree::move_node(&mut nodes, id, target, place) {
                        assert_eq!(nodes, before, "{what}: a refused move changed the tree");
                    }
                    fresh = false;
                }
                2 => {
                    let id = any(&mut dice);
                    let before = nodes.clone();
                    let moved = tree::move_step(&mut nodes, id, dice.below(2) == 0);
                    assert_eq!(
                        moved,
                        nodes != before,
                        "{what}: the answer of a step is wrong"
                    );
                    fresh = false;
                }
                3 => drag.start(&rows, dice.below(rows.len() + 3)),
                4 => {
                    let over = (dice.below(5) > 0).then(|| dice.below(rows.len() + 3));
                    let part = dice.wild();
                    drag.over(&rows, over, part);
                    fresh = true;
                    if let Some(folder) = drag.folder_to_open(&rows) {
                        expanded.insert(folder);
                    }
                }
                5 => {
                    if let Some((id, target)) = drag.finish() {
                        // What the mark offered is possible, unless the tree
                        // changed under the drag: then nothing happens.
                        let moved = tree::move_node(&mut nodes, id, target.target, target.place);
                        assert!(moved || !fresh, "{what}: the offered drop was refused");
                    }
                    fresh = false;
                }
                6 => drag.out(),
                7 => drag.cancel(),
                _ => {
                    let dragged = any(&mut dice);
                    let (over, part) = (dice.below(rows.len() + 3), dice.wild());
                    let _ = tree::drop_target(&rows, dragged, over, part);
                    let key = dice.pick(&[
                        NavKey::Up,
                        NavKey::Down,
                        NavKey::Left,
                        NavKey::Right,
                        NavKey::Home,
                        NavKey::End,
                        NavKey::PageUp,
                        NavKey::PageDown,
                    ]);
                    let current = (dice.below(4) > 0).then(|| dice.below(rows.len() + 3));
                    let _ = tree::on_key(&rows, current, key, dice.below(40));
                }
            }
            let mut now = Vec::new();
            ids(&nodes, &mut now);
            now.sort_unstable();
            assert_eq!(now, all, "{what}: the set of nodes changed");
            // Collections stay at the top and nothing else gets there.
            assert!(
                nodes.iter().all(|n| matches!(n.kind, NodeKind::Collection)),
                "{what}: something that is no collection is at the top"
            );
            fn no_collection_inside(nodes: &[Node]) -> bool {
                nodes.iter().all(|n| {
                    !matches!(n.kind, NodeKind::Collection) && no_collection_inside(&n.children)
                })
            }
            assert!(
                nodes.iter().all(|n| no_collection_inside(&n.children)),
                "{what}: a collection is inside another one"
            );
            fn requests_are_leaves(nodes: &[Node]) -> bool {
                nodes.iter().all(|n| {
                    (!matches!(n.kind, NodeKind::Request { .. }) || n.children.is_empty())
                        && requests_are_leaves(&n.children)
                })
            }
            assert!(
                requests_are_leaves(&nodes),
                "{what}: a request has children"
            );
        }
    }
}

#[test]
fn tabs_with_changes_only_go_by_discard() {
    for seed in 1..400 {
        let mut dice = Dice(seed * 17);
        let mut tabs = Tabs::default();
        let mut known: Vec<TabId> = Vec::new();
        // Tabs that must still be there: they have changes or are sending.
        let mut guarded: HashSet<TabId> = HashSet::new();
        for step in 0..300 {
            let any = |dice: &mut Dice, known: &[TabId]| {
                if known.is_empty() || dice.below(8) == 0 {
                    TabId(dice.next() % 400)
                } else {
                    dice.pick(known)
                }
            };
            let id = any(&mut dice, &known);
            let what = format!("seed {seed}, step {step}");
            match dice.below(12) {
                0..=2 => {
                    let item = format!("item {}", dice.below(12));
                    let opened = tabs.open(&item, &item, Some("GET"), dice.below(3) > 0);
                    known.push(opened);
                    assert_eq!(tabs.active(), Some(opened), "{what}");
                }
                3 => {
                    let dirty = dice.below(3) > 0;
                    tabs.set_dirty(id, dirty);
                    if tabs.get(id).is_some() {
                        if dirty {
                            guarded.insert(id);
                        } else {
                            guarded.remove(&id);
                        }
                    }
                }
                4 => match tabs.close(id) {
                    Close::Closed(tab) => {
                        assert!(!tab.dirty, "{what}: closed with changes");
                        assert!(!guarded.contains(&tab.id), "{what}");
                    }
                    Close::Ask(asked) => assert!(tabs.get(asked).is_some_and(|t| t.dirty)),
                    Close::Unknown => assert!(tabs.get(id).is_none()),
                },
                5 => {
                    if dice.below(4) == 0 {
                        tabs.discard(id);
                        guarded.remove(&id);
                    }
                }
                6 => {
                    let others = tabs.others(id);
                    let (closed, ask) = tabs.close_clean(&others);
                    assert!(closed.iter().all(|t| !t.dirty), "{what}");
                    assert!(ask.iter().all(|a| tabs.get(*a).is_some_and(|t| t.dirty)));
                }
                7 => {
                    tabs.move_to(id, dice.below(30));
                }
                8 => tabs.activate(id),
                9 => tabs.keep(id),
                10 => tabs.retitle(id, &text(&mut dice, 4), None),
                _ => {
                    if let Some(next) = tabs.neighbour(dice.below(2) == 0) {
                        tabs.activate(next);
                    }
                }
            }
            for tab in &guarded {
                assert!(
                    tabs.get(*tab).is_some(),
                    "{what}: {tab:?} with changes is gone"
                );
            }
            let list = tabs.list();
            let unique: HashSet<TabId> = list.iter().map(|t| t.id).collect();
            assert_eq!(unique.len(), list.len(), "{what}");
            let items: HashSet<&str> = list.iter().map(|t| t.item.as_str()).collect();
            assert_eq!(items.len(), list.len(), "{what}: one item in two tabs");
            assert!(list.iter().filter(|t| t.preview).count() <= 1, "{what}");
            assert!(list.iter().all(|t| !(t.preview && t.dirty)), "{what}");
            match tabs.active() {
                Some(active) => assert!(tabs.get(active).is_some(), "{what}"),
                None => assert!(list.is_empty(), "{what}: tabs but none is active"),
            }
            // The closed ones: a short list, each item once, none that is
            // open, and no changes that could be taken for saved ones.
            let closed: Vec<&Tab> = tabs.recently_closed().collect();
            assert!(closed.len() <= CLOSED_MAX, "{what}");
            let gone: HashSet<&str> = closed.iter().map(|t| t.item.as_str()).collect();
            assert_eq!(gone.len(), closed.len(), "{what}: an item is listed twice");
            assert!(
                gone.is_disjoint(&items),
                "{what}: an open tab is listed as closed"
            );
            assert!(closed.iter().all(|t| !t.dirty && !t.sending), "{what}");
            known.retain(|k| tabs.get(*k).is_some());
        }
    }
}

#[test]
fn sizes_and_windows_take_numbers_that_are_not_numbers() {
    let mut dice = Dice(99);
    for _ in 0..20_000 {
        let count = dice.below(3_000);
        let (offset, viewport, row) = (dice.wild(), dice.wild(), dice.wild());
        let range = window::visible(offset, viewport, row, count);
        assert!(range.start <= range.end && range.end <= count, "{range:?}");
        let _ = window::max_offset(viewport, row, count);
        let _ = window::reveal(offset, viewport, row, count, dice.below(count + 3));
        let (content, track) = (dice.wild(), dice.wild());
        if let Some((top, length)) = window::thumb(offset, viewport, content, track) {
            // A thumb is never drawn before the start of its track.
            assert!(top.is_nan() || top >= 0.0, "{top}");
            assert!(length.is_nan() || length >= 0.0, "{length}");
        }
        let _ = window::offset_of_thumb(offset, viewport, content, track);

        let natural: Vec<f32> = (0..dice.below(40)).map(|_| dice.wild()).collect();
        assert_eq!(
            widths(&natural, dice.wild(), dice.wild()).len(),
            natural.len()
        );
    }
    // Whatever was dragged, a window of the smallest size still has its
    // work area.
    for seed in 1..300 {
        let mut dice = Dice(seed * 3);
        let mut sizes = ShellSizes::default();
        sizes.right_open = dice.below(2) == 0;
        sizes.console_open = dice.below(2) == 0;
        sizes.position = dice.pick(&[ResponsePosition::Bottom, ResponsePosition::Right]);
        for _ in 0..60 {
            let (width, height) = (
                960.0 + dice.below(1_500) as f32,
                600.0 + dice.below(900) as f32,
            );
            match dice.below(6) {
                0 => sizes.start(
                    dice.pick(&[
                        Divider::Sidebar,
                        Divider::Right,
                        Divider::Response,
                        Divider::Console,
                    ]),
                    width,
                    height,
                ),
                1 | 2 => sizes.drag(dice.wild(), width, height),
                3 => sizes.end(),
                4 => sizes.reset(dice.pick(&[Divider::Sidebar, Divider::Console])),
                _ => sizes.sidebar_open = !sizes.sidebar_open,
            }
            for (width, height) in [(960.0, 600.0), (width, height)] {
                let frame = sizes.resolve(width, height);
                let all = [frame.work, frame.body, frame.request, frame.response];
                assert!(
                    all.iter().all(|v| v.is_finite() && *v >= 0.0),
                    "{sizes:?} {frame:?}"
                );
                if sizes.dragging().is_none() {
                    assert!(frame.work >= WORK_MIN, "{sizes:?} in {width}: {frame:?}");
                }
            }
        }
    }
}
