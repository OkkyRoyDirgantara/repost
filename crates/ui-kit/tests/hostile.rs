//! Input that nobody types but an imported file can hold: names with line
//! breaks, with hidden changes of direction, of a megabyte; lists without a
//! height; trees that are a thousand levels deep.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashSet;
use std::time::Instant;

use api_ui_kit::model::tabs::Tabs;
use api_ui_kit::model::tree::{self, FlatRow, Node, NodeKind, TreeDrag};
use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::rows::ListState;
use api_ui_kit::widget::tabs::{TabEvent, tab_strip};
use api_ui_kit::widget::tree::tree_list;
use iced::widget::{column, container};
use iced::{Element, Fill, Task};

/// Shows what the closure builds from the state.
struct Show<S> {
    state: S,
    view: fn(&S) -> Element<'_, ()>,
}

impl<S> App for Show<S> {
    type Message = ();

    fn view(&self) -> Element<'_, ()> {
        (self.view)(&self.state)
    }

    fn update(&mut self, (): ()) -> Task<()> {
        Task::none()
    }
}

fn show<S>(state: S, view: fn(&S) -> Element<'_, ()>, size: (f32, f32)) -> Harness<Show<S>> {
    Harness::new(Show { state, view }, size)
}

fn request(id: u64, name: &str) -> Node {
    Node {
        id,
        name: name.to_owned(),
        kind: NodeKind::Request {
            method: "GET".into(),
        },
        scripts_off: false,
        children: vec![],
    }
}

fn folder(id: u64, name: &str, children: Vec<Node>) -> Node {
    Node {
        id,
        name: name.to_owned(),
        kind: NodeKind::Folder,
        scripts_off: false,
        children,
    }
}

const NASTY: &str = "first\nsecond\r\nthird\u{2028}fourth\u{2029}fifth\tsixth";

#[test]
fn a_name_with_line_breaks_stays_one_line() {
    let mut plain = show((), |()| label("first second third").into(), (400.0, 200.0));
    let one_line = plain.texts()[0].1.height;
    let mut h = show((), |()| label(NASTY).into(), (400.0, 200.0));
    let texts = h.texts();
    assert_eq!(texts.len(), 1);
    assert_eq!(texts[0].1.height, one_line, "{texts:?}");
    // What is shown has no line break left, and no character went missing
    // without a trace.
    let shown = &texts[0].0;
    assert!(!shown.contains(['\n', '\r', '\u{2028}', '\u{2029}', '\t']));
    for word in ["first", "second", "third", "fourth", "fifth", "sixth"] {
        assert!(shown.contains(word), "{shown:?}");
    }
}

#[test]
fn a_name_cannot_hide_a_change_of_direction() {
    // Shown from right to left this reads "invoice-exe.pdf".
    let mut h = show(
        (),
        |()| label("invoice-\u{202e}fdp.exe").into(),
        (400.0, 200.0),
    );
    let shown = h.texts()[0].0.clone();
    assert!(
        !shown.contains(|c| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')),
        "{shown:?}"
    );
    assert!(shown.contains("fdp.exe"), "{shown:?}");
    assert_ne!(
        shown, "invoice-fdp.exe",
        "the hidden character leaves a mark"
    );
}

#[test]
fn rows_and_tabs_with_line_breaks_keep_their_height() {
    let rows = tree::flatten(
        &[request(1, NASTY), request(2, "plain")],
        &HashSet::new(),
        "",
    );
    let mut h = show(
        (ListState::default(), rows),
        |(list, rows)| tree_list(list, rows).into(),
        (300.0, 200.0),
    );
    let texts = h.texts();
    let nasty = texts.iter().find(|(t, _)| t.contains("second")).unwrap().1;
    let plain = texts.iter().find(|(t, _)| t == "plain").unwrap().1;
    assert_eq!(nasty.height, plain.height);
    assert_eq!(plain.y - nasty.y, 30.0, "every row is 30 px high");

    let mut tabs = Tabs::default();
    tabs.open("a", NASTY, Some("GET"), false);
    tabs.open("b", "plain", Some("GET"), false);
    let mut h = show(
        tabs,
        |tabs| tab_strip(tabs, |_| ' ', |_: TabEvent| ()).into(),
        (600.0, 40.0),
    );
    let texts = h.texts();
    let nasty = texts.iter().find(|(t, _)| t.contains("first")).unwrap().1;
    let plain = texts.iter().find(|(t, _)| t == "plain").unwrap().1;
    assert_eq!((nasty.y, nasty.height), (plain.y, plain.height));
}

#[test]
fn a_name_of_a_megabyte_does_not_stop_the_window() {
    let long = "name with words ".repeat(64 * 1024);
    assert!(long.len() >= 1_000_000);
    let rows = tree::flatten(
        &[request(1, &long), request(2, "plain")],
        &HashSet::new(),
        "",
    );
    let mut tabs = Tabs::default();
    tabs.open("a", &long, Some("GET"), false);
    let start = Instant::now();
    let mut h = show(
        (ListState::default(), rows, tabs, long.clone()),
        |(list, rows, tabs, long)| {
            column![
                tab_strip(tabs, |_| ' ', |_: TabEvent| ()),
                container(label(long.as_str())).width(Fill),
                tree_list(list, rows),
            ]
            .into()
        },
        (600.0, 300.0),
    );
    let first = start.elapsed();
    let start = Instant::now();
    for x in 0..20 {
        h.move_to((10.0 + x as f32 * 7.0, 100.0));
    }
    let frame = start.elapsed() / 20;
    // The same window with short names takes about a millisecond.
    assert!(first.as_millis() < 250, "the first frame took {first:?}");
    assert!(frame.as_millis() < 16, "a frame took {frame:?}");
    // The start of the name is still there to read.
    assert!(
        h.texts()
            .iter()
            .any(|(t, _)| t.starts_with("name with words"))
    );
}

#[test]
fn a_drop_mark_in_a_list_without_height_does_not_crash() {
    let nodes = vec![
        folder(1, "Folder", vec![request(2, "a"), request(3, "b")]),
        request(4, "c"),
    ];
    let rows: Vec<FlatRow> = tree::flatten(&nodes, &HashSet::from([1]), "");
    for (over, part) in [(0, 0.1), (1, 0.1), (1, 0.9), (2, 0.9), (0, 0.5)] {
        let mut drag = TreeDrag::default();
        drag.start(&rows, 3);
        drag.over(&rows, Some(over), part);
        assert!(drag.target().is_some(), "{over} {part}");
        for height in [0.0, 0.5, 1.0, 1.9, 2.0, 3.0, 30.0] {
            let mut h = show(
                (ListState::default(), rows.clone(), drag.clone(), height),
                |(list, rows, drag, height)| {
                    container(tree_list(list, rows).drag(drag))
                        .height(*height)
                        .into()
                },
                (300.0, 100.0),
            );
            h.pixels(1.0);
        }
    }
}

#[test]
fn a_tree_of_a_thousand_levels_is_listed() {
    let mut node = request(100_000, "leaf");
    for id in (0..1_000).rev() {
        node = folder(id, "folder", vec![node]);
    }
    let expanded: HashSet<u64> = (0..1_000).collect();
    let rows = tree::flatten(std::slice::from_ref(&node), &expanded, "");
    assert_eq!(rows.len(), 1_001);
    assert_eq!(rows[1_000].depth, 1_000);
    assert_eq!(tree::flatten(&[node], &HashSet::new(), "LEAF").len(), 1_001);
    // The deepest rows are drawn without a negative width anywhere.
    let list = ListState::default();
    list.reveal(1_000);
    let mut h = show(
        (list, rows),
        |(list, rows)| tree_list(list, rows).into(),
        (264.0, 300.0),
    );
    h.pixels(1.0);
}
