//! Example window in the look of candidate C, with sample data.
//!
//! It exists to look at the widgets, to test them together, and to measure
//! them. Nothing here is meant for the real app except as an example.

pub mod catalog;
pub mod data;
mod view;

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::Instant;

use api_ui_kit::focus::{self, Move};
use api_ui_kit::model::kv::{Cell, Column, KvAction, KvTable};
use api_ui_kit::model::shell::{Divider, ShellSizes};
use api_ui_kit::model::tabs::{Close, TabId, Tabs};
use api_ui_kit::model::text::{Action, Field, TextEdit};
use api_ui_kit::model::toast::{ToastId, ToastKind, Toasts};
use api_ui_kit::model::tree::{
    self, DropPlace, FlatRow, Node, NodeId, NodeKind, TreeDrag, TreeEffect,
};
use api_ui_kit::model::vars::{self, Token};
use api_ui_kit::theme;
use api_ui_kit::widget::field::{VarEvent, VarStatus};
use api_ui_kit::widget::rows::{ListState, RowClick, RowDrag};
use api_ui_kit::widget::splitter::SplitEvent;
use api_ui_kit::widget::tabs::{TabCommand, TabEvent};
use api_ui_kit::widget::toast::ToastEvent;
use api_ui_kit::widget::tree::TreeKey;
use iced::advanced::widget::Id;
use iced::keyboard::{Event as KeyEvent, Key, Modifiers, key::Named};
use iced::{Element, Point, Size, Task, Theme};

/// What one request tab holds. Everything that belongs to a tab is in here.
#[derive(Debug)]
pub struct Page {
    pub url: Field,
    pub params: KvTable,
    pub path: KvTable,
    pub section: usize,
}

/// Where a variable can be. Used to place its popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Url,
    Cell(Cell),
}

#[derive(Debug, Clone, PartialEq)]
pub struct VarPopup {
    pub tab: TabId,
    pub place: Place,
    pub token: Token,
    /// Opened with the keyboard, so it stays until it is closed.
    pub pinned: bool,
    /// The mouse is in the popup.
    pub inside: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKind {
    Environment,
    Send,
    Save,
    Method,
    NewItem,
}

#[derive(Debug, Clone)]
pub enum Message {
    Resized(Size),
    Split(Divider, SplitEvent),
    Rail(usize),
    Filter(Action),
    Row(RowClick),
    Tree(api_ui_kit::model::nav::NavKey, usize),
    Expand(NodeId),
    Tab(TabEvent),
    Url(TabId, Action),
    Params(TabId, KvAction),
    PathVars(TabId, KvAction),
    Section(usize),
    Var(TabId, Place, VarEvent),
    VarInside(bool),
    /// The grace period after the mouse left a variable is over.
    VarLeft,
    VarValue(Action),
    CloseVar,
    Complete(TabId, Place, String),
    CloseCompletion,
    Menu(Option<MenuKind>),
    PickEnv(usize),
    Send,
    ToggleSidebar,
    ToggleRight,
    ToggleConsole,
    ToggleTheme,
    OpenDialog,
    CloseDialog,
    Name(Action),
    Focus(Move),
    Focused(Option<Id>),
    /// A row of the tree is dragged.
    Drag(RowDrag),
    TreeKey(TreeKey),
    /// Opens the menu of a row, at the mouse or next to the row.
    RowMenu(NodeId, Option<Point>),
    /// The `+` of a collection or folder: a new request as its last child.
    AddRequest(NodeId),
    RowCommand(NodeId, RowCommand),
    Rename(Action),
    /// Ends renaming: keep the new name or not.
    RenameDone(bool),
    /// The field of the name lost the focus: the name is kept, the focus stays where
    /// it went.
    RenameLeft,
    TabCommand(TabId, TabCommand),
    /// Opens a closed tab again, by its item.
    Reopen(String),
    Toast(ToastEvent),
    /// The dialog is open; this is what had the focus before.
    DialogReady(Option<Id>),
    Nothing,
}

/// Commands of the menu of a row in the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowCommand {
    Rename,
    MoveUp,
    MoveDown,
    /// Into the collection with this ID.
    MoveTo(NodeId),
    Delete,
}

pub struct Gallery {
    pub dark: bool,
    pub drag: TreeDrag,
    pub rename: Option<(NodeId, Field)>,
    pub row_menu: Option<(NodeId, Option<Point>)>,
    pub tab_menu: Option<TabId>,
    pub toasts: Toasts,
    /// The tree before the last delete, for Undo.
    pub deleted: Option<(ToastId, Vec<Node>)>,
    pub size: Size,
    pub sizes: ShellSizes,
    pub rail: usize,
    pub filter: Field,
    pub nodes: Vec<Node>,
    pub expanded: HashSet<NodeId>,
    pub rows: Vec<FlatRow>,
    pub selected: Option<NodeId>,
    pub list: ListState,
    pub tabs: Tabs,
    pub pages: HashMap<TabId, Page>,
    pub menu: Option<MenuKind>,
    pub env: usize,
    pub vars: Vec<Variable>,
    pub popup: Option<VarPopup>,
    /// Autocomplete is closed until the text changes again.
    pub completion_closed: bool,
    pub dialog: bool,
    pub name: Field,
    pub before_dialog: Option<Id>,
    pub mock_buttons: bool,
    /// Milliseconds a variable popup stays after the mouse left. Tests that
    /// play many events set it to 0, so they do not wait for real time.
    pub grace: u64,
}

/// Name and value.
pub type Variable = (String, Field);

pub const ENVIRONMENTS: [&str; 3] = ["Local", "Staging", "Production"];

impl Gallery {
    /// The example of the mockup.
    pub fn mockup() -> Self {
        let mut gallery = Self::with_nodes(data::mockup_tree());
        gallery.expanded = HashSet::from([1, 2, 3, 20, 21]);
        gallery.selected = Some(data::GET_PRODUCT);
        gallery.refresh_rows();
        let open =
            |g: &mut Self, item: &str, title: &str, method: &str, preview: bool, page: Page| {
                let id = g.tabs.open(item, title, Some(method), preview);
                g.pages.insert(id, page);
                id
            };
        let first = open(
            &mut gallery,
            "get",
            "Get product",
            "GET",
            false,
            data::product_page(),
        );
        open(
            &mut gallery,
            "create",
            "Create product",
            "POST",
            false,
            data::empty_page("{{baseUrl}}/products"),
        );
        open(
            &mut gallery,
            "list",
            "List products",
            "GET",
            true,
            data::empty_page("{{baseUrl}}/products?page=1"),
        );
        gallery.tabs.set_dirty(first, true);
        gallery.tabs.activate(first);
        gallery
    }

    pub fn with_nodes(nodes: Vec<Node>) -> Self {
        let mut gallery = Self {
            dark: false,
            drag: TreeDrag::default(),
            rename: None,
            row_menu: None,
            tab_menu: None,
            toasts: Toasts::default(),
            deleted: None,
            size: Size::new(1_440.0, 900.0),
            sizes: ShellSizes::default(),
            rail: 0,
            filter: Field::default(),
            nodes,
            expanded: HashSet::new(),
            rows: vec![],
            selected: None,
            list: ListState::default(),
            tabs: Tabs::default(),
            pages: HashMap::new(),
            menu: None,
            env: 1,
            vars: [
                ("baseUrl", "https://staging.example.com"),
                ("basePath", "/v1"),
                ("token", "abc"),
            ]
            .map(|(name, value)| (name.to_owned(), Field::new(value)))
            .into(),
            popup: None,
            completion_closed: false,
            dialog: false,
            name: Field::new("Staging copy"),
            before_dialog: None,
            mock_buttons: false,
            grace: 250,
        };
        gallery.refresh_rows();
        gallery
    }

    /// Opens a single permanent tab, used by tests and measurements.
    pub fn open(&mut self, item: &str, page: Page) -> TabId {
        let id = self.tabs.open(item, item, Some("GET"), false);
        self.pages.insert(id, page);
        id
    }

    /// Closes the field of the name. `keep` takes what was typed, unless it is empty.
    fn end_rename(&mut self, keep: bool) {
        if let Some((id, field)) = self.rename.take()
            && keep
            && !field.value().trim().is_empty()
        {
            rename_node(&mut self.nodes, id, field.value().trim());
            self.refresh_rows();
        }
    }

    fn refresh_rows(&mut self) {
        self.rows = tree::flatten(&self.nodes, &self.expanded, self.filter.value());
    }

    fn selected_index(&self) -> Option<usize> {
        self.selected
            .and_then(|id| self.rows.iter().position(|r| r.id == id))
    }

    fn select(&mut self, index: usize) {
        if let Some(row) = self.rows.get(index) {
            self.selected = Some(row.id);
            self.list.reveal(index);
        }
    }

    pub fn resolve(&self, name: &str) -> VarStatus {
        if self.vars.iter().any(|(n, _)| n == name) {
            VarStatus::Found
        } else if name == "loop" {
            VarStatus::Cycle
        } else {
            VarStatus::Missing
        }
    }

    pub fn edit(&self, tab: TabId, place: Place) -> Option<&TextEdit> {
        let page = self.pages.get(&tab)?;
        match place {
            Place::Url => Some(page.url.edit()),
            Place::Cell(cell) => page.params.edit(cell),
        }
    }

    /// The field with the unfinished `{{name`, for autocomplete.
    fn completion(&self, tab: TabId, place: Place) -> Option<(Range<usize>, Vec<&Variable>)> {
        if self.completion_closed {
            return None;
        }
        let edit = self.edit(tab, place)?;
        let range = vars::completion(edit.value(), edit.cursor())?;
        let query = edit.value()[range.clone()].to_lowercase();
        let found: Vec<_> = self
            .vars
            .iter()
            .filter(|(n, _)| n.to_lowercase().contains(&query))
            .collect();
        (!found.is_empty()).then_some((range, found))
    }

    fn focus(to: Move) -> Task<Message> {
        focus::go(to).map(Message::Focused)
    }

    /// For tests: moves the focus from outside.
    pub fn focus_to(to: Move) -> Task<Message> {
        Self::focus(to)
    }

    pub fn nodes_changed(&mut self) {
        self.refresh_rows();
    }

    fn open_row(&mut self, click: RowClick) {
        let Some(row) = self.rows.get(click.index).cloned() else {
            return;
        };
        self.selected = Some(row.id);
        if let NodeKind::Request { method } = &row.kind {
            let id = self
                .tabs
                .open(&row.id.to_string(), &row.name, Some(method), !click.double);
            self.pages.retain(|id, _| self.tabs.get(*id).is_some());
            self.pages
                .entry(id)
                .or_insert_with(|| data::empty_page("{{baseUrl}}/items"));
        } else if !click.double {
            self.toggle(row.id);
        }
    }

    fn toggle(&mut self, id: NodeId) {
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
        self.refresh_rows();
    }

    fn after_table(
        &mut self,
        tab: TabId,
        table: u64,
        effect: api_ui_kit::model::kv::Effect,
    ) -> Task<Message> {
        if effect.changed {
            self.tabs.set_dirty(tab, true);
            self.completion_closed = false;
        }
        match effect.focus {
            Some(cell) => Self::focus(Move::To(api_ui_kit::widget::kv::cell_id(table, cell))),
            None => Task::none(),
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let now = Instant::now();
        match message {
            Message::Resized(size) => self.size = size,
            Message::Split(divider, event) => {
                let Size { width, height } = self.size;
                match event {
                    SplitEvent::Start => self.sizes.start(divider, width, height),
                    SplitEvent::Drag(by) => self.sizes.drag(by, width, height),
                    SplitEvent::End => self.sizes.end(),
                    SplitEvent::Reset => self.sizes.reset(divider),
                }
            }
            Message::Rail(index) => self.rail = index,
            Message::Filter(action) => {
                if self.filter.perform(&action, now) {
                    self.refresh_rows();
                }
            }
            Message::Row(click) if click.secondary => {
                if let Some(row) = self.rows.get(click.index) {
                    self.selected = Some(row.id);
                    self.row_menu = Some((row.id, Some(click.position)));
                }
            }
            Message::Row(click) => self.open_row(click),
            Message::Tree(key, page) => {
                match tree::on_key(&self.rows, self.selected_index(), key, page) {
                    TreeEffect::Select(index) => self.select(index),
                    TreeEffect::Expand(id) | TreeEffect::Collapse(id) => self.toggle(id),
                    TreeEffect::None => {}
                }
            }
            Message::Expand(id) => self.toggle(id),
            Message::Tab(event) => {
                self.popup = None;
                match event {
                    TabEvent::Activate(id) | TabEvent::Step(id) => self.tabs.activate(id),
                    TabEvent::Keep(id) => self.tabs.keep(id),
                    TabEvent::Close(id) => match self.tabs.close(id) {
                        Close::Closed(tab) => {
                            self.pages.remove(&tab.id);
                        }
                        Close::Ask(_) => return self.update(Message::OpenDialog),
                        Close::Unknown => {}
                    },
                    TabEvent::Menu(id) => self.tab_menu = Some(id),
                    TabEvent::Move(id, to) => {
                        self.tabs.move_to(id, to);
                    }
                }
            }
            Message::Url(tab, action) => {
                if let Some(page) = self.pages.get_mut(&tab)
                    && page.url.perform(&action, now)
                {
                    self.tabs.set_dirty(tab, true);
                    self.completion_closed = false;
                }
            }
            Message::Params(tab, action) => {
                if let Some(page) = self.pages.get_mut(&tab) {
                    let effect = page.params.perform(action, now);
                    return self.after_table(tab, view::params_owner(tab), effect);
                }
            }
            Message::PathVars(tab, action) => {
                if let Some(page) = self.pages.get_mut(&tab) {
                    let effect = page.path.perform(action, now);
                    return self.after_table(tab, view::path_owner(tab), effect);
                }
            }
            Message::Section(index) => {
                if let Some(page) = self.tabs.active().and_then(|id| self.pages.get_mut(&id)) {
                    page.section = index;
                }
            }
            Message::Var(tab, place, VarEvent::Hover(Some(token))) => {
                self.popup = Some(VarPopup {
                    tab,
                    place,
                    token,
                    pinned: false,
                    inside: false,
                });
            }
            Message::Var(_, _, VarEvent::Hover(None)) => {
                // The way from the variable to its popup crosses a small gap.
                return Task::perform(wait(self.grace), |()| Message::VarLeft);
            }
            Message::Var(tab, place, VarEvent::Open(token)) => {
                self.popup = Some(VarPopup {
                    tab,
                    place,
                    token,
                    pinned: true,
                    inside: false,
                });
                return Self::focus(Move::First);
            }
            Message::VarInside(inside) => {
                if let Some(popup) = &mut self.popup {
                    popup.inside = inside;
                }
                if !inside {
                    return Task::perform(wait(self.grace), |()| Message::VarLeft);
                }
            }
            Message::VarLeft => {
                self.popup.take_if(|p| !p.inside && !p.pinned);
            }
            Message::VarValue(action) => {
                if let Some(name) = self.popup_name()
                    && let Some((_, value)) = self.vars.iter_mut().find(|(n, _)| *n == name)
                {
                    value.perform(&action, now);
                }
            }
            Message::CloseVar => {
                if let Some(popup) = self.popup.take()
                    && popup.pinned
                {
                    return Self::focus(Move::To(view::place_id(popup.tab, popup.place)));
                }
            }
            Message::Complete(tab, place, name) => {
                let Some(edit) = self.edit(tab, place) else {
                    return Task::none();
                };
                let Some(range) = vars::completion(edit.value(), edit.cursor()) else {
                    return Task::none();
                };
                let action = Action::Replace(range, format!("{name}}}}}"));
                self.completion_closed = true;
                let message = match place {
                    Place::Url => Message::Url(tab, action),
                    Place::Cell(cell) => Message::Params(tab, KvAction::Edit(cell, action)),
                };
                let task = self.update(message);
                self.completion_closed = true;
                return task;
            }
            Message::CloseCompletion => self.completion_closed = true,
            Message::Menu(menu) => {
                self.menu = menu;
                self.row_menu = None;
                self.tab_menu = None;
            }
            Message::PickEnv(index) => {
                self.env = index;
                self.menu = None;
            }
            Message::Send => {
                self.menu = None;
                if let Some(id) = self.tabs.active() {
                    self.tabs.set_sending(id, true);
                }
            }
            Message::ToggleSidebar => self.sizes.sidebar_open = !self.sizes.sidebar_open,
            Message::ToggleRight => self.sizes.right_open = !self.sizes.right_open,
            Message::ToggleConsole => self.sizes.console_open = !self.sizes.console_open,
            Message::ToggleTheme => self.dark = !self.dark,
            Message::OpenDialog => {
                self.menu = None;
                self.dialog = true;
                return focus::go(Move::First).map(Message::DialogReady);
            }
            Message::DialogReady(before) => self.before_dialog = before,
            Message::CloseDialog => {
                self.dialog = false;
                if let Some(id) = self.before_dialog.take() {
                    return Self::focus(Move::To(id));
                }
            }
            Message::Name(action) => {
                self.name.perform(&action, now);
            }
            Message::Focus(to) => return Self::focus(to),
            Message::Drag(event) => match event {
                RowDrag::Start(index) => self.drag.start(&self.rows, index),
                RowDrag::Over { row, part } => self.drag.over(&self.rows, row, part),
                RowDrag::Hold(_) => {
                    if let Some(folder) = self.drag.folder_to_open(&self.rows) {
                        self.expanded.insert(folder);
                        self.refresh_rows();
                    }
                }
                RowDrag::Drop => {
                    if let Some((id, target)) = self.drag.finish()
                        && tree::move_node(&mut self.nodes, id, target.target, target.place)
                    {
                        if target.place == DropPlace::Into {
                            self.expanded.insert(target.target);
                        }
                        self.selected = Some(id);
                        self.refresh_rows();
                    }
                }
                RowDrag::Out => self.drag.out(),
                RowDrag::Cancel => self.drag.cancel(),
            },
            Message::TreeKey(key) => {
                let Some(id) = self.selected else {
                    return Task::none();
                };
                match key {
                    TreeKey::Rename => {
                        return self.update(Message::RowCommand(id, RowCommand::Rename));
                    }
                    TreeKey::Delete => {
                        return self.update(Message::RowCommand(id, RowCommand::Delete));
                    }
                    TreeKey::Menu => self.row_menu = Some((id, None)),
                    TreeKey::Preview => {
                        if let Some(index) = self.selected_index() {
                            self.open_row(RowClick {
                                index,
                                double: false,
                                secondary: false,
                                modifiers: Modifiers::empty(),
                                position: Point::ORIGIN,
                            });
                        }
                    }
                }
            }
            Message::RowMenu(id, at) => {
                self.selected = Some(id);
                self.row_menu = Some((id, at));
            }
            Message::AddRequest(parent) => {
                let id = 1 + max_id(&self.nodes);
                if add_child(&mut self.nodes, parent, id) {
                    self.expanded.insert(parent);
                    self.selected = Some(id);
                    self.refresh_rows();
                    if let Some(index) = self.selected_index() {
                        self.list.reveal(index);
                    }
                }
            }
            Message::RowCommand(id, command) => {
                self.row_menu = None;
                match command {
                    RowCommand::Rename => {
                        let name = self
                            .rows
                            .iter()
                            .find(|r| r.id == id)
                            .map(|r| r.name.clone());
                        let mut field = Field::new(name.unwrap_or_default());
                        field.perform(&Action::SelectAll, now);
                        self.rename = Some((id, field));
                    }
                    RowCommand::MoveUp | RowCommand::MoveDown => {
                        tree::move_step(&mut self.nodes, id, command == RowCommand::MoveUp);
                        self.refresh_rows();
                    }
                    RowCommand::MoveTo(collection) => {
                        if tree::move_node(&mut self.nodes, id, collection, DropPlace::Into) {
                            self.expanded.insert(collection);
                            self.refresh_rows();
                        }
                    }
                    RowCommand::Delete => {
                        let before = self.nodes.clone();
                        let name = self
                            .rows
                            .iter()
                            .find(|r| r.id == id)
                            .map(|r| r.name.clone());
                        if remove_node(&mut self.nodes, id) {
                            let text = format!("Deleted \"{}\"", name.unwrap_or_default());
                            let toast = self.toasts.push_with_action(ToastKind::Info, text, "Undo");
                            self.deleted = Some((toast, before));
                            self.selected = None;
                            self.refresh_rows();
                        }
                    }
                }
            }
            Message::Rename(action) => {
                if let Some((_, field)) = &mut self.rename {
                    field.perform(&action, now);
                }
            }
            Message::RenameDone(keep) => {
                self.end_rename(keep);
                return Self::focus(Move::To("tree".into()));
            }
            Message::RenameLeft => self.end_rename(true),
            Message::TabCommand(id, command) => {
                self.tab_menu = None;
                let at = self.tabs.index_of(id).unwrap_or(0);
                match command {
                    TabCommand::Close => return self.update(Message::Tab(TabEvent::Close(id))),
                    // Tabs with changes stay open: each one needs the
                    // question before it may go.
                    TabCommand::CloseOthers | TabCommand::CloseAll => {
                        let mut ids = self.tabs.others(id);
                        if command == TabCommand::CloseAll {
                            ids.push(id);
                        }
                        let (_, ask) = self.tabs.close_clean(&ids);
                        self.pages.retain(|id, _| self.tabs.get(*id).is_some());
                        if let Some(first) = ask.first() {
                            self.tabs.activate(*first);
                            return self.update(Message::OpenDialog);
                        }
                    }
                    TabCommand::MoveLeft => {
                        self.tabs.move_to(id, at.saturating_sub(1));
                    }
                    TabCommand::MoveRight => {
                        self.tabs.move_to(id, at + 1);
                    }
                    TabCommand::Duplicate | TabCommand::RevealInSidebar => {}
                }
                self.pages.retain(|id, _| self.tabs.get(*id).is_some());
            }
            Message::Reopen(item) => {
                let closed = self.tabs.recently_closed().find(|t| t.item == item);
                if let Some(tab) = closed.cloned() {
                    let id = self
                        .tabs
                        .open(&tab.item, &tab.title, tab.method.as_deref(), false);
                    self.pages
                        .entry(id)
                        .or_insert_with(|| data::empty_page("{{baseUrl}}/items"));
                }
            }
            Message::Toast(event) => {
                let (ToastEvent::Action(id) | ToastEvent::Dismiss(id) | ToastEvent::Expired(id)) =
                    event;
                self.toasts.dismiss(id);
                if let Some((toast, before)) = self.deleted.take_if(|(toast, _)| *toast == id)
                    && matches!(event, ToastEvent::Action(_))
                {
                    let _ = toast;
                    self.nodes = before;
                    self.refresh_rows();
                }
            }
            Message::Focused(_) | Message::Nothing => {}
        }
        Task::none()
    }

    pub fn popup_name(&self) -> Option<String> {
        let popup = self.popup.as_ref()?;
        self.edit(popup.tab, popup.place)?
            .value()
            .get(popup.token.name.clone())
            .map(Into::into)
    }

    pub fn theme(&self) -> Theme {
        if self.dark {
            theme::dark()
        } else {
            theme::light()
        }
    }

    /// Keys that no widget used.
    pub fn unused_key(event: &KeyEvent) -> Option<Message> {
        if let Some(to) = focus::move_for_key(event) {
            return Some(Message::Focus(to));
        }
        let KeyEvent::KeyPressed {
            key,
            physical_key,
            modifiers,
            ..
        } = event
        else {
            return None;
        };
        match (key, key.to_latin(*physical_key)) {
            (_, Some('b')) if *modifiers == Modifiers::COMMAND => Some(Message::ToggleSidebar),
            (Key::Named(Named::Enter), _) if *modifiers == Modifiers::COMMAND => {
                Some(Message::Send)
            }
            _ => None,
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        view::window(self)
    }

    /// First cell of the parameters of a tab.
    pub fn cell(&self, tab: TabId, row: usize, column: Column) -> Option<Cell> {
        self.pages
            .get(&tab)?
            .params
            .rows()
            .get(row)
            .map(|r| Cell { row: r.id, column })
    }
}

/// A timer without a runtime. Good enough for this example.
async fn wait(milliseconds: u64) {
    if milliseconds == 0 {
        return;
    }
    let (done, waiting) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(milliseconds));
        let _ = done.send(());
    });
    let _ = waiting.await;
}

impl api_ui_kit::testkit::App for Gallery {
    type Message = Message;

    fn view(&self) -> Element<'_, Message> {
        self.view()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        self.update(message)
    }

    fn unused_key(&self, event: &KeyEvent) -> Option<Message> {
        Self::unused_key(event)
    }

    fn theme(&self) -> Theme {
        self.theme()
    }
}

pub use view::{areas as view_areas, params_owner, path_owner, place_id};

/// Where pictures are written: the `out` folder of this crate, whatever the
/// current folder is.
pub fn out(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("out")
        .join(name)
}

fn remove_node(nodes: &mut Vec<Node>, id: NodeId) -> bool {
    if let Some(at) = nodes.iter().position(|n| n.id == id) {
        nodes.remove(at);
        return true;
    }
    nodes.iter_mut().any(|n| remove_node(&mut n.children, id))
}

fn max_id(nodes: &[Node]) -> NodeId {
    nodes
        .iter()
        .map(|n| n.id.max(max_id(&n.children)))
        .max()
        .unwrap_or(0)
}

/// Adds a request as the last child of a collection or folder.
fn add_child(nodes: &mut [Node], parent: NodeId, id: NodeId) -> bool {
    for node in nodes {
        if node.id == parent {
            if matches!(node.kind, NodeKind::Request { .. }) {
                return false;
            }
            node.children.push(Node {
                id,
                name: "New request".to_owned(),
                kind: NodeKind::Request {
                    method: "GET".to_owned(),
                },
                scripts_off: false,
                children: vec![],
            });
            return true;
        }
        if add_child(&mut node.children, parent, id) {
            return true;
        }
    }
    false
}

fn rename_node(nodes: &mut [Node], id: NodeId, name: &str) {
    for node in nodes {
        if node.id == id {
            node.name = name.to_owned();
        }
        rename_node(&mut node.children, id, name);
    }
}
