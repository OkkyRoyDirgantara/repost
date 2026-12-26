//! The collection tree of the sidebar (ui-spec section 4): rows with levels,
//! renaming in place, keys, and dragging with a mark for the landing place.

use std::rc::Rc;

use iced::advanced::widget::Id;
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::widget::row;
use iced::{Center, Color, Element, Padding};

use super::button::{icon_button, link};
use super::field::text_field;
use super::label::{chip, icon, label};
use super::popover::Popup;
use super::pressable::pressable;
use super::rows::{
    DropMark, ListState, RowClick, RowDrag, RowStatus, VirtualRows, nav_key, virtual_rows,
};
use super::swatch::{self, swatch};
use super::tooltip::tooltip;
use crate::model::nav::NavKey;
use crate::model::text::{Action, TextEdit};
use crate::model::tree::{FlatRow, NodeId, NodeKind, TreeDrag};
use crate::tokens::{metric, size};
use crate::{font, icon as icons};

/// The ID of the field that stands in place of a name while it is typed. A rename that
/// starts from somewhere else, a button or a menu, moves the focus here, so that no other
/// widget keeps it: the field alone only sets its own focus when it appears.
pub const RENAME: &str = "tree-rename";

/// Keys of the tree that are not arrows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeKey {
    /// `Space`: show the row in the preview tab.
    Preview,
    /// `Enter`: rename the row.
    Rename,
    /// `Delete` or `Backspace`.
    Delete,
    /// `Shift+F10`: open the menu of the row.
    Menu,
}

/// The key of the tree that this key press means.
pub fn tree_key(key: &Key, modifiers: Modifiers) -> Option<TreeKey> {
    let Key::Named(named) = key else { return None };
    match named {
        Named::F10 if modifiers == Modifiers::SHIFT => Some(TreeKey::Menu),
        _ if !modifiers.is_empty() => None,
        Named::Space => Some(TreeKey::Preview),
        Named::Enter => Some(TreeKey::Rename),
        Named::Delete | Named::Backspace => Some(TreeKey::Delete),
        _ => None,
    }
}

struct Rename<'a, Message> {
    node: NodeId,
    edit: &'a TextEdit,
    on_action: Rc<dyn Fn(Action) -> Message + 'a>,
    on_submit: Message,
    on_cancel: Message,
    on_leave: Option<Message>,
}

pub struct TreeList<'a, Message> {
    list: &'a ListState,
    rows: &'a [FlatRow],
    id: Option<Id>,
    selected: Option<NodeId>,
    on_click: Option<Box<dyn Fn(RowClick) -> Message + 'a>>,
    on_nav: Option<Box<dyn Fn(NavKey, usize) -> Message + 'a>>,
    on_key: Option<Box<dyn Fn(TreeKey) -> Message + 'a>>,
    on_drag: Option<Box<dyn Fn(RowDrag) -> Message + 'a>>,
    on_menu: Option<Rc<dyn Fn(NodeId) -> Message + 'a>>,
    on_add: Option<Rc<dyn Fn(NodeId) -> Message + 'a>>,
    on_toggle: Option<Rc<dyn Fn(NodeId) -> Message + 'a>>,
    on_shield: Option<Rc<dyn Fn(NodeId) -> Message + 'a>>,
    on_activate: Option<Rc<dyn Fn(NodeId) -> Message + 'a>>,
    dragged: Option<NodeId>,
    mark: Option<DropMark>,
    rename: Option<Rename<'a, Message>>,
    popup: Option<(NodeId, Popup<'a, Message>)>,
}

/// The rows come from `model::tree::flatten`. Answer `on_nav` with
/// `model::tree::on_key`.
pub fn tree_list<'a, Message>(list: &'a ListState, rows: &'a [FlatRow]) -> TreeList<'a, Message> {
    TreeList {
        list,
        rows,
        id: None,
        selected: None,
        on_click: None,
        on_nav: None,
        on_key: None,
        on_drag: None,
        on_menu: None,
        on_add: None,
        on_toggle: None,
        on_shield: None,
        on_activate: None,
        dragged: None,
        mark: None,
        rename: None,
        popup: None,
    }
}

impl<'a, Message: Clone + 'a> TreeList<'a, Message> {
    pub fn id(mut self, id: impl Into<Id>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn selected(mut self, node: Option<NodeId>) -> Self {
        self.selected = node;
        self
    }

    /// One click, double click or right click on a row.
    pub fn on_click(mut self, f: impl Fn(RowClick) -> Message + 'a) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }

    /// Arrow keys and paging. Makes the tree one `Tab` stop.
    pub fn on_nav(mut self, f: impl Fn(NavKey, usize) -> Message + 'a) -> Self {
        self.on_nav = Some(Box::new(f));
        self
    }

    /// `Space`, `Enter`, `Delete` and `Shift+F10` on the selected row.
    pub fn on_key(mut self, f: impl Fn(TreeKey) -> Message + 'a) -> Self {
        self.on_key = Some(Box::new(f));
        self
    }

    /// The `…` button that a row shows under the mouse.
    pub fn on_menu(mut self, f: impl Fn(NodeId) -> Message + 'a) -> Self {
        self.on_menu = Some(Rc::new(f));
        self
    }

    /// The `+` button that a collection or folder shows under the mouse, to
    /// add a request to it (ui-spec section 4). The keyboard reaches the
    /// same command through the menu of the row.
    pub fn on_add(mut self, f: impl Fn(NodeId) -> Message + 'a) -> Self {
        self.on_add = Some(Rc::new(f));
        self
    }

    /// The arrow of a request that has examples. A click on the row itself opens the
    /// request and leaves its examples as they are.
    pub fn on_toggle(mut self, f: impl Fn(NodeId) -> Message + 'a) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }

    /// The shield of a row whose scripts do not run. For the mouse: the menu of the row offers
    /// the same to the keyboard.
    pub fn on_shield(mut self, f: impl Fn(NodeId) -> Message + 'a) -> Self {
        self.on_shield = Some(Rc::new(f));
        self
    }

    /// The button "Set active" that an environment shows under the mouse, unless it is the
    /// active one. The keyboard reaches the same command through the menu of the row.
    pub fn on_activate(mut self, f: impl Fn(NodeId) -> Message + 'a) -> Self {
        self.on_activate = Some(Rc::new(f));
        self
    }

    /// Lets rows be dragged. Feed the events to a `TreeDrag` and pass it to
    /// [`Self::drag`]. On `RowDrag::Hold` expand `TreeDrag::folder_to_open`.
    pub fn on_drag(mut self, f: impl Fn(RowDrag) -> Message + 'a) -> Self {
        self.on_drag = Some(Box::new(f));
        self
    }

    /// Shows the running drag: the dragged row turns pale and the landing
    /// place gets its mark.
    pub fn drag(mut self, drag: &TreeDrag) -> Self {
        self.dragged = drag.dragged();
        self.mark = drag.target().map(|target| DropMark {
            row: target.row,
            place: target.place,
            depth: target.depth,
        });
        self
    }

    /// Shows a text field in place of the name of `node`. `Enter` sends
    /// `on_submit`, `Escape` sends `on_cancel`. The field takes the focus
    /// when it appears; give it back to the tree afterwards.
    pub fn rename(
        mut self,
        node: NodeId,
        edit: &'a TextEdit,
        on_action: impl Fn(Action) -> Message + 'a,
        on_submit: Message,
        on_cancel: Message,
    ) -> Self {
        self.rename = Some(Rename {
            node,
            edit,
            on_action: Rc::new(on_action),
            on_submit,
            on_cancel,
            on_leave: None,
        });
        self
    }

    /// The field of the rename lost the focus without `Enter` or `Escape`: the user
    /// went on to something else. Call it after [`Self::rename`].
    pub fn on_rename_left(mut self, message: Message) -> Self {
        if let Some(rename) = &mut self.rename {
            rename.on_leave = Some(message);
        }
        self
    }

    /// The menu of a row. It opens next to the row, or at the mouse with
    /// `Popup::at`.
    pub fn popup(mut self, node: NodeId, popup: Popup<'a, Message>) -> Self {
        self.popup = Some((node, popup));
        self
    }

    pub fn into_rows(self) -> VirtualRows<'a, Message> {
        let Self {
            list,
            rows,
            id,
            selected,
            on_click,
            on_nav,
            on_key,
            on_drag,
            on_menu,
            on_add,
            on_toggle,
            on_shield,
            on_activate,
            dragged,
            mark,
            rename,
            popup,
        } = self;
        let index_of = |node: NodeId| rows.iter().position(|r| r.id == node);
        // While a name is edited, every key and the mouse belong to the field.
        let renaming = rename.is_some();
        let renamed = rename.as_ref().and_then(|rename| index_of(rename.node));
        let mut view = virtual_rows(
            list,
            rows.len(),
            metric::SIDEBAR_ROW,
            move |index| rows[index].id,
            move |index, status| {
                let item = &rows[index];
                // While a row is dragged, the mouse is on its way to a place, not to a button.
                let status = RowStatus {
                    hovered: status.hovered && dragged.is_none(),
                    ..status
                };
                let buttons = Buttons {
                    menu: on_menu.as_ref(),
                    add: on_add.as_ref(),
                    toggle: on_toggle.as_ref(),
                    shield: on_shield.as_ref(),
                    activate: on_activate.as_ref(),
                };
                let rename = rename.as_ref().filter(|r| r.node == item.id);
                tree_row(item, status, dragged == Some(item.id), rename, buttons)
            },
        )
        .selected(selected.and_then(index_of))
        .keep(renamed)
        .drop_mark(mark);
        if let Some(id) = id {
            view = view.id(id);
        }
        if let Some(f) = on_click {
            view = view.on_click(f);
        }
        if let Some(f) = on_nav.filter(|_| !renaming) {
            view = view.on_nav(f);
        }
        if let Some(f) = on_key.filter(|_| !renaming) {
            view = view.on_key(move |key, modifiers| {
                // Arrows stay with `on_nav`.
                nav_key(key, modifiers)
                    .is_none()
                    .then(|| tree_key(key, modifiers))
                    .flatten()
                    .map(&f)
            });
        }
        if let Some(f) = on_drag.filter(|_| !renaming) {
            view = view.on_drag(f);
        }
        if let Some((node, popup)) = popup
            && let Some(index) = index_of(node)
        {
            view = view.popup(index, popup);
        }
        view
    }
}

impl<'a, Message: Clone + 'a> From<TreeList<'a, Message>> for Element<'a, Message> {
    fn from(tree: TreeList<'a, Message>) -> Self {
        tree.into_rows().into()
    }
}

type OnRow<'r, 'a, Message> = Option<&'r Rc<dyn Fn(NodeId) -> Message + 'a>>;

/// What the buttons of a row send.
struct Buttons<'r, 'a, Message> {
    menu: OnRow<'r, 'a, Message>,
    add: OnRow<'r, 'a, Message>,
    toggle: OnRow<'r, 'a, Message>,
    shield: OnRow<'r, 'a, Message>,
    activate: OnRow<'r, 'a, Message>,
}

/// One row: 16 px per level, an arrow for what can be opened, the method chip
/// of a request, the name, the status code of an example.
fn tree_row<'a, Message: Clone + 'a>(
    item: &'a FlatRow,
    status: RowStatus,
    pale: bool,
    rename: Option<&Rename<'a, Message>>,
    buttons: Buttons<'_, 'a, Message>,
) -> Element<'a, Message> {
    let under_mouse = status.hovered && rename.is_none();
    let indent = 8.0 + metric::INDENT * f32::from(item.depth);
    let arrow = || {
        let open = item.expanded == Some(true);
        icon(
            if open {
                icons::CHEVRON_DOWN
            } else {
                icons::CHEVRON_RIGHT
            },
            12.0,
        )
        .muted()
    };
    let is_collection = item.kind == NodeKind::Collection;
    let name: Element<'a, Message> = match rename {
        Some(rename) => {
            let on_action = rename.on_action.clone();
            let on_cancel = rename.on_cancel.clone();
            let mut field = text_field(("rename", item.id), rename.edit)
                .id(RENAME)
                .autofocus()
                .height(24.0)
                .padding([0, 6])
                .on_action(move |action| on_action(action))
                .on_submit(rename.on_submit.clone())
                .on_key(move |key, _| {
                    (*key == Key::Named(Named::Escape)).then(|| on_cancel.clone())
                });
            if let Some(on_leave) = &rename.on_leave {
                field = field.on_blur(on_leave.clone());
            }
            field.into()
        }
        None => {
            let name = label(item.name.as_str()).fill();
            let name = if is_collection {
                name.font(font::UI_SEMIBOLD)
            } else if status.selected {
                name.font(font::UI_MEDIUM)
            } else {
                name
            };
            if pale {
                name.muted().into()
            } else {
                name.into()
            }
        }
    };
    let content = match &item.kind {
        NodeKind::Collection => row![arrow(), name],
        NodeKind::Folder => row![arrow(), icon(icons::FOLDER, 14.0).muted(), name],
        NodeKind::Request { method } => {
            let arrow = item.expanded.map(|_| {
                pressable(arrow())
                    .height(metric::SIDEBAR_ROW)
                    .mouse_only()
                    .on_press_maybe(buttons.toggle.map(|f| f(item.id)))
            });
            row![]
                .push(arrow)
                .push(chip(method, true, status.selected))
                .push(name)
        }
        NodeKind::Example { code } => row![icon(icons::FILE_TEXT, 14.0).muted(), name]
            .push(code.map(|code| label(code.to_string()).size(size::TINY).muted())),
        NodeKind::Environment { color, active } => {
            let color = color.map(|[r, g, b]| Color::from_rgb8(r, g, b));
            let mark = active.then(|| {
                row![
                    icon(icons::CHECK, 12.0).muted(),
                    label("Active").size(size::SMALL).muted()
                ]
                .spacing(4)
                .align_y(Center)
            });
            let choose = buttons.activate.filter(|_| under_mouse && !active);
            let choose = choose.map(|f| link("Set active").mouse_only().on_press(f(item.id)));
            row![swatch(color, swatch::SMALL), name]
                .push(mark)
                .push(choose)
        }
    };
    let add = buttons
        .add
        .filter(|_| under_mouse && item.kind.is_container())
        .map(|f| {
            icon_button(icons::PLUS, 14.0, false)
                .mouse_only()
                .on_press(f(item.id))
        });
    let menu = buttons.menu.filter(|_| under_mouse).map(|f| {
        icon_button(icons::ELLIPSIS, 14.0, false)
            .mouse_only()
            .on_press(f(item.id))
    });
    let shield = (item.scripts_off && rename.is_none()).then(|| {
        let sign = icon(icons::SHIELD_ALERT, 14.0).color(|t| t.warning);
        let button = pressable(sign)
            .height(metric::SIDEBAR_ROW)
            .mouse_only()
            .on_press_maybe(buttons.shield.map(|f| f(item.id)));
        tooltip(button, "Scripts are off")
    });
    content
        .push(add)
        .push(menu)
        // At the end, so that it stays under the mouse when the buttons appear.
        .push(shield)
        .spacing(6)
        .padding(Padding::ZERO.left(indent).right(8))
        .height(metric::SIDEBAR_ROW)
        .align_y(Center)
        .into()
}
