//! Widgets that iced 0.14 does not have.

pub mod banner;
pub mod beside;
pub mod button;
pub mod dialog;
pub mod dropdown;
pub mod empty;
pub mod field;
pub mod kv;
pub mod label;
pub mod later;
pub mod markdown;
pub mod menu;
pub mod nav;
pub mod overflow;
pub mod owner;
pub mod panel;
pub mod popover;
pub mod pressable;
pub mod progress;
pub mod rows;
pub mod slots;
pub mod splitter;
pub mod swatch;
pub mod tabs;
pub mod text_focus;
pub mod toast;
pub mod tooltip;
pub mod tree;

use std::collections::HashMap;

use iced::advanced::widget::Tree;

/// Puts the widget trees of rows into a new order. iced matches trees by
/// position, so without this a deleted row would hand its state to the next.
/// `create` makes the trees of a new row; every row has the same number.
fn reuse_rows(
    trees: &mut Vec<Tree>,
    old: &mut Vec<u64>,
    new: Vec<u64>,
    mut create: impl FnMut(usize) -> Vec<Tree>,
) {
    if *old == new {
        return;
    }
    let width = trees.len().checked_div(old.len()).unwrap_or(1);
    let mut rest = std::mem::take(trees).into_iter();
    let mut known: HashMap<u64, Vec<Tree>> = old
        .iter()
        .map(|key| (*key, rest.by_ref().take(width).collect()))
        .collect();
    for (at, key) in new.iter().enumerate() {
        trees.extend(known.remove(key).unwrap_or_else(|| create(at)));
    }
    *old = new;
}
