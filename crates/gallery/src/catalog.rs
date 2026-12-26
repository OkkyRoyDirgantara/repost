//! Every widget of the kit in every state, one page per group. The pages are
//! rendered in both themes and compared with saved pictures, so a change in
//! the look of any widget shows up as a failed test.

use std::collections::HashSet;
use std::time::Instant;

use api_ui_kit::focus::{Move, go, move_for_key};
use api_ui_kit::model::tabs::{TabId, Tabs};
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::model::toast::{ToastKind, Toasts};
use api_ui_kit::model::tree::{self, FlatRow, Node, NodeId, TreeDrag, TreeEffect};
use api_ui_kit::testkit::App;
use api_ui_kit::theme::{self, floating, tokens};
use api_ui_kit::tokens::{MethodKind, Tokens, size};
use api_ui_kit::widget::banner::{BannerKind, banner};
use api_ui_kit::widget::button::{
    Badge, checkbox_labeled, danger, ghost, icon_button, link, plain, primary, radio_group,
    secondary, segmented, split, toggle,
};
use api_ui_kit::widget::dialog::{dialog, form, form_heading, form_row, form_row_with_help, modal};
use api_ui_kit::widget::dropdown::{dropdown, dropdown_button, select};
use api_ui_kit::widget::empty::{card, empty_note, empty_state};
use api_ui_kit::widget::field::{VarStatus, search_field, text_field, var_input};
use api_ui_kit::widget::label::{chip, icon, label, tab_chip};
use api_ui_kit::widget::menu::{MenuItem, action, heading, menu, search_results, submenu};
use api_ui_kit::widget::nav::{NavItem, rail, section_button, strip};
use api_ui_kit::widget::overflow::{PillTab, breadcrumb, pill_tabs};
use api_ui_kit::widget::panel::panel;
use api_ui_kit::widget::popover::{popover, popup};
use api_ui_kit::widget::pressable::{Pressable, Status};
use api_ui_kit::widget::progress::progress_line;
use api_ui_kit::widget::rows::{ListState, RowClick, RowDrag};
use api_ui_kit::widget::tabs::{TabEvent, tab_strip};
use api_ui_kit::widget::toast::{ToastEvent, toast_layer};
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::widget::tree::{TreeKey, tree_list};
use api_ui_kit::{font, icon as icons};
use iced::advanced::widget::Id;
use iced::widget::{column, container, row, space, text};
use iced::{Center, Color, Element, Fill, Task, Theme};

use crate::data;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Buttons,
    Fields,
    Overlays,
    Feedback,
    Navigation,
    Tokens,
}

impl Page {
    pub const ALL: [Self; 6] = [
        Self::Buttons,
        Self::Fields,
        Self::Overlays,
        Self::Feedback,
        Self::Navigation,
        Self::Tokens,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Buttons => "buttons",
            Self::Fields => "fields",
            Self::Overlays => "overlays",
            Self::Feedback => "feedback",
            Self::Navigation => "navigation",
            Self::Tokens => "tokens",
        }
    }

    /// Size of the picture of the page.
    pub fn size(self) -> (f32, f32) {
        match self {
            Self::Buttons => (1_080.0, 760.0),
            Self::Fields => (1_080.0, 640.0),
            Self::Overlays => (1_080.0, 640.0),
            Self::Feedback => (1_080.0, 900.0),
            Self::Navigation => (1_080.0, 700.0),
            Self::Tokens => (1_080.0, 760.0),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Nothing,
    Check(usize),
    Radio(usize),
    Toggle,
    Segment(usize),
    Select(usize),
    Pill(usize),
    Crumb(usize),
    /// An entry of a menu was chosen.
    Chose(&'static str),
    Field(usize, Action),
    Search(Action),
    PushToast,
    Toast(ToastEvent),
    Dialog(bool),
    /// The dialog is open; this is what had the focus before.
    DialogReady(Option<Id>),
    Focus(Move),
    Tab(TabEvent),
    Row(RowClick),
    Nav(api_ui_kit::model::nav::NavKey, usize),
    Key(TreeKey),
    Drag(RowDrag),
    Rename(Action),
    RenameDone(bool),
    MenuOpen(bool),
}

pub struct Catalog {
    pub page: Page,
    pub dark: bool,
    /// Width of the narrow samples of pills and breadcrumb.
    pub narrow: f32,
    pub checks: [bool; 2],
    pub radio: usize,
    pub toggled: bool,
    pub segment: usize,
    pub select: usize,
    pub pill: usize,
    /// What was chosen in menus, breadcrumbs and buttons, newest last.
    pub log: Vec<String>,
    pub fields: Vec<Field>,
    pub search: Field,
    pub toasts: Toasts,
    pub dialog: bool,
    pub before_dialog: Option<Id>,
    pub menu_open: bool,
    pub few: Tabs,
    pub many: Tabs,
    pub nodes: Vec<Node>,
    pub expanded: HashSet<NodeId>,
    pub rows: Vec<FlatRow>,
    pub selected: Option<NodeId>,
    pub list: ListState,
    pub drag: TreeDrag,
    pub rename: Option<(NodeId, Field)>,
}

pub const SECTIONS: [&str; 7] = [
    "Params",
    "Authorization",
    "Headers",
    "Body",
    "Scripts",
    "Settings",
    "Cookies",
];
pub const FORMATS: [&str; 5] = ["JSON", "XML", "HTML", "JavaScript", "Text"];

impl Catalog {
    pub fn new(page: Page, dark: bool) -> Self {
        let open = |list: &[(&str, &str, bool)]| {
            let mut tabs = Tabs::default();
            let ids: Vec<TabId> = list
                .iter()
                .map(|(title, method, preview)| tabs.open(title, title, Some(method), *preview))
                .collect();
            (tabs, ids)
        };
        let (mut few, ids) = open(&[
            ("Unsaved", "GET", false),
            ("Sending", "POST", false),
            ("A very long name that must end with dots", "PATCH", false),
            ("Preview", "DELETE", true),
            ("Conflict", "PUT", false),
        ]);
        few.set_dirty(ids[0], true);
        few.set_sending(ids[1], true);
        few.set_dirty(ids[4], true);
        few.set_conflict(ids[4], true);
        few.activate(ids[2]);
        let (mut many, ids) = open(&[
            ("Request number one", "GET", false),
            ("Request number two", "POST", false),
            ("Request number three", "PUT", false),
            ("Request number four", "PATCH", false),
            ("Request number five", "HEAD", false),
            ("Request number six", "OPTIONS", false),
            ("Request number seven", "PROPFIND", false),
        ]);
        many.set_dirty(ids[2], true);
        many.activate(ids[6]);

        let long = format!("eyJhbGciOiJIUzI1NiJ9.{}", "QUJD".repeat(5_000));
        let fields = [
            "",
            "Toko API",
            "{{baseUrl}}/orders/:orderId?x={{nope}}&y={{loop}}",
            "sk_live_51H8",
            "a\nb\u{2028}c \u{202e}gpj.exe",
            long.as_str(),
        ]
        .map(Field::new)
        .into();

        let nodes = data::mockup_tree();
        let expanded = HashSet::from([1, 3]);
        let rows = tree::flatten(&nodes, &expanded, "");
        let mut toasts = Toasts::default();
        if page == Page::Feedback {
            toasts.push(ToastKind::Success, "Collection imported");
            toasts.push_with_action(ToastKind::Info, "Deleted \"Login\"", "Undo");
            toasts.push(ToastKind::Danger, "Could not save. The disk is full.");
        }
        let mut catalog = Self {
            page,
            dark,
            narrow: 300.0,
            checks: [true, false],
            radio: 1,
            toggled: true,
            segment: 0,
            select: 0,
            pill: 0,
            log: Vec::new(),
            fields,
            search: Field::new("prod"),
            toasts,
            dialog: false,
            before_dialog: None,
            menu_open: false,
            few,
            many,
            nodes,
            expanded,
            rows,
            selected: Some(data::GET_PRODUCT),
            list: ListState::default(),
            drag: TreeDrag::default(),
            rename: None,
        };
        if page == Page::Navigation {
            // A drag that is under way: "Get product" over the folder "Auth".
            let from = catalog.rows.iter().position(|r| r.id == data::GET_PRODUCT);
            let over = catalog.rows.iter().position(|r| r.name == "Auth");
            if let (Some(from), Some(over)) = (from, over) {
                catalog.drag.start(&catalog.rows, from);
                catalog.drag.over(&catalog.rows, Some(over), 0.5);
            }
        }
        catalog
    }

    fn refresh(&mut self) {
        self.rows = tree::flatten(&self.nodes, &self.expanded, "");
    }

    fn selected_index(&self) -> Option<usize> {
        self.selected
            .and_then(|id| self.rows.iter().position(|r| r.id == id))
    }

    fn toggle_node(&mut self, id: NodeId) {
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
        self.refresh();
    }

    fn resolve(name: &str) -> VarStatus {
        match name {
            "baseUrl" => VarStatus::Found,
            "loop" => VarStatus::Cycle,
            _ => VarStatus::Missing,
        }
    }
}

fn rename_node(nodes: &mut [Node], id: NodeId, name: &str) {
    for node in nodes {
        if node.id == id {
            node.name = name.to_owned();
        }
        rename_node(&mut node.children, id, name);
    }
}

impl App for Catalog {
    type Message = Msg;

    fn update(&mut self, message: Msg) -> Task<Msg> {
        let now = Instant::now();
        match message {
            Msg::Nothing => {}
            Msg::Check(index) => self.checks[index] = !self.checks[index],
            Msg::Radio(index) => self.radio = index,
            Msg::Toggle => self.toggled = !self.toggled,
            Msg::Segment(index) => self.segment = index,
            Msg::Select(index) => self.select = index,
            Msg::Pill(index) => self.pill = index,
            Msg::Crumb(index) => self.log.push(format!("crumb {index}")),
            Msg::Chose(name) => {
                self.menu_open = false;
                self.log.push(name.to_owned());
            }
            Msg::Field(index, action) => {
                self.fields[index].perform(&action, now);
            }
            Msg::Search(action) => {
                self.search.perform(&action, now);
            }
            Msg::PushToast => {
                self.toasts
                    .push_with_action(ToastKind::Info, "Deleted \"Login\"", "Undo");
            }
            Msg::Toast(event) => {
                let (ToastEvent::Action(id) | ToastEvent::Dismiss(id) | ToastEvent::Expired(id)) =
                    event;
                self.toasts.dismiss(id);
                self.log.push(
                    match event {
                        ToastEvent::Action(_) => "toast action",
                        ToastEvent::Dismiss(_) => "toast dismissed",
                        ToastEvent::Expired(_) => "toast expired",
                    }
                    .to_owned(),
                );
            }
            Msg::Dialog(true) => {
                self.dialog = true;
                // The focus goes into the dialog; remember where it was.
                return go(Move::First).map(Msg::DialogReady);
            }
            Msg::DialogReady(before) => self.before_dialog = before,
            Msg::Dialog(false) => {
                self.dialog = false;
                if let Some(id) = self.before_dialog.take() {
                    return go(Move::To(id)).map(|_| Msg::Nothing);
                }
            }
            Msg::Focus(to) => return go(to).map(|_| Msg::Nothing),
            Msg::MenuOpen(open) => self.menu_open = open,
            Msg::Tab(event) => match event {
                TabEvent::Activate(id) | TabEvent::Step(id) => self.many.activate(id),
                TabEvent::Keep(id) => self.many.keep(id),
                TabEvent::Close(id) => {
                    self.many.discard(id);
                }
                TabEvent::Menu(_) => {}
                TabEvent::Move(id, to) => {
                    self.many.move_to(id, to);
                }
            },
            Msg::Row(click) => {
                if let Some(row) = self.rows.get(click.index) {
                    let id = row.id;
                    let folder = row.expanded.is_some();
                    self.selected = Some(id);
                    if folder && !click.double && !click.secondary {
                        self.toggle_node(id);
                    }
                }
            }
            Msg::Nav(key, page) => match tree::on_key(&self.rows, self.selected_index(), key, page)
            {
                TreeEffect::Select(index) => {
                    self.selected = self.rows.get(index).map(|r| r.id);
                    self.list.reveal(index);
                }
                TreeEffect::Expand(id) | TreeEffect::Collapse(id) => self.toggle_node(id),
                TreeEffect::None => {}
            },
            Msg::Key(key) => {
                let Some(id) = self.selected else {
                    return Task::none();
                };
                match key {
                    TreeKey::Rename => {
                        let name = self
                            .rows
                            .iter()
                            .find(|r| r.id == id)
                            .map(|r| r.name.clone());
                        let mut field = Field::new(name.unwrap_or_default());
                        field.perform(&Action::SelectAll, now);
                        self.rename = Some((id, field));
                    }
                    other => self.log.push(format!("{other:?} {id}")),
                }
            }
            Msg::Drag(event) => match event {
                RowDrag::Start(index) => self.drag.start(&self.rows, index),
                RowDrag::Over { row, part } => self.drag.over(&self.rows, row, part),
                RowDrag::Hold(_) => {
                    if let Some(folder) = self.drag.folder_to_open(&self.rows) {
                        self.expanded.insert(folder);
                        self.refresh();
                    }
                }
                RowDrag::Drop => {
                    if let Some((id, target)) = self.drag.finish()
                        && tree::move_node(&mut self.nodes, id, target.target, target.place)
                    {
                        self.refresh();
                    }
                }
                RowDrag::Out => self.drag.out(),
                RowDrag::Cancel => self.drag.cancel(),
            },
            Msg::Rename(action) => {
                if let Some((_, field)) = &mut self.rename {
                    field.perform(&action, now);
                }
            }
            Msg::RenameDone(keep) => {
                if let Some((id, field)) = self.rename.take()
                    && keep
                {
                    rename_node(&mut self.nodes, id, field.value());
                    self.refresh();
                }
                return go(Move::To("tree".into())).map(|_| Msg::Nothing);
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Msg> {
        let page: Element<'_, Msg> = match self.page {
            Page::Buttons => self.buttons(),
            Page::Fields => self.fields(),
            Page::Overlays => self.overlays(),
            Page::Feedback => self.feedback(),
            Page::Navigation => self.navigation(),
            Page::Tokens => self.tokens(),
        };
        let page = container(page).padding(16).width(Fill).height(Fill);
        let page = modal(
            page,
            self.dialog.then(|| self.dialog_card("dialog")),
            Msg::Dialog(false),
        );
        toast_layer(page, &self.toasts, Msg::Toast)
    }

    fn unused_key(&self, event: &iced::keyboard::Event) -> Option<Msg> {
        move_for_key(event).map(Msg::Focus)
    }

    fn theme(&self) -> Theme {
        if self.dark {
            theme::dark()
        } else {
            theme::light()
        }
    }
}

/// A titled group on a panel.
fn group<'a>(title: &'a str, content: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    panel(
        column![
            label(title)
                .size(size::TINY)
                .font(font::UI_SEMIBOLD)
                .muted(),
            content.into()
        ]
        .spacing(10)
        .padding(14),
    )
    .fit()
    .into()
}

fn note<'a>(content: &'a str) -> Element<'a, Msg> {
    container(label(content).size(size::SMALL).muted())
        .width(140)
        .into()
}

const REST: Status = Status {
    hovered: false,
    pressed: false,
    focused: false,
    disabled: false,
};

/// The five states of a button next to each other.
fn states<'a>(name: &'a str, make: impl Fn() -> Pressable<'a, Msg>) -> Element<'a, Msg> {
    let shown = [
        REST,
        Status {
            hovered: true,
            ..REST
        },
        Status {
            hovered: true,
            pressed: true,
            ..REST
        },
        Status {
            focused: true,
            ..REST
        },
    ];
    let mut line = row![note(name)].spacing(14).align_y(Center);
    for status in shown {
        line = line.push(container(make().on_press(Msg::Nothing).preview(status)).width(150));
    }
    // Disabled is real: a button without a message.
    line.push(make()).into()
}

impl Catalog {
    fn buttons(&self) -> Element<'_, Msg> {
        let head = row![
            note(""),
            row(
                ["Rest", "Hover", "Pressed", "Focus", "Disabled"].map(|name| {
                    container(label(name).size(size::SMALL).muted())
                        .width(150)
                        .into()
                })
            )
            .spacing(14)
        ]
        .spacing(14);
        let kinds = column![
            head,
            states("Primary", || primary("Send")),
            states("Secondary", || secondary("Cancel")),
            states("Ghost", || ghost("Bulk edit")),
            states("Danger", || danger("Delete")),
            states("Link", || link("New collection")),
            states("Icon 28 px", || icon_button(icons::COPY, 14.0, false)),
            states("Pill", || api_ui_kit::widget::button::pill(
                "Headers",
                false,
                Badge::Count("8".into())
            )),
            states("Dropdown", || dropdown_button("JSON").width(120)),
        ]
        .spacing(12);

        let choices = row![
            column![
                checkbox_labeled(
                    "check-0",
                    self.checks[0],
                    "Follow redirects",
                    Some(Msg::Check(0))
                ),
                checkbox_labeled("check-1", self.checks[1], "Verify SSL", Some(Msg::Check(1))),
                checkbox_labeled("check-off", true, "Disabled, on", None::<Msg>),
                checkbox_labeled("check-off-2", false, "Disabled, off", None::<Msg>),
            ]
            .spacing(6)
            .padding(4),
            radio_group(
                "theme",
                &["System", "Light", "Dark"],
                Some(self.radio),
                Msg::Radio
            ),
            column![
                row![
                    toggle("toggle", self.toggled, Some(Msg::Toggle)),
                    label("Save responses")
                ]
                .spacing(8)
                .align_y(Center),
                row![
                    toggle("toggle-off", false, None::<Msg>),
                    label("Disabled").muted()
                ]
                .spacing(8)
                .align_y(Center),
            ]
            .spacing(10)
            .padding(4),
            column![
                segmented(
                    "view",
                    &["Pretty", "Raw", "Preview"],
                    self.segment,
                    Msg::Segment
                ),
                container(select("format", &FORMATS, Some(self.select), Msg::Select)).width(160),
            ]
            .spacing(10),
            column![
                split("split", "Send", true, Msg::Nothing, Msg::Nothing),
                split("split-2", "Save", false, Msg::Nothing, Msg::Nothing),
            ]
            .spacing(10),
        ]
        .spacing(28);
        column![group("BUTTONS", kinds), group("CHOICES", choices)]
            .spacing(12)
            .into()
    }

    fn fields(&self) -> Element<'_, Msg> {
        let field = |index: usize| {
            text_field(("field", index), self.fields[index].edit())
                .id(format!("field-{index}"))
                .on_action(move |action| Msg::Field(index, action))
        };
        let variables = var_input(("field", 2usize), self.fields[2].edit(), Self::resolve)
            .url()
            .id("field-2")
            .font(font::CODE, size::BODY)
            .on_action(|action| Msg::Field(2, action));
        let search = search_field("search", self.search.edit(), Msg::Search).id("search");
        let rows = form([
            form_row("Empty", field(0).placeholder("Enter a name")),
            form_row("Filled", field(1)),
            form_row_with_help(
                "Variables",
                variables,
                "Found, path variable, missing, and one that refers to itself.",
            ),
            form_row("Secret", field(3).secure(true)),
            form_row("Read from parent", field(1).muted(true)),
            form_row_with_help(
                "Line breaks",
                field(4),
                "Line breaks and characters that reverse the text are shown as marks.",
            ),
            form_row_with_help(
                "Long value",
                field(5),
                "Above 16 KB only the start is drawn. Editing still works at both ends.",
            ),
            form_heading("Search"),
            form_row("Search field", search),
        ]);
        group("FIELDS IN A FORM", container(rows).max_width(720))
    }

    pub fn sample_menu() -> Vec<MenuItem<Msg>> {
        vec![
            action("Rename", "Enter", Msg::Chose("Rename")),
            action("Duplicate", "⌘D", Msg::Chose("Duplicate")),
            action("Download", "", Msg::Chose("Download")).disabled(true),
            MenuItem::Separator,
            action("Wrap lines", "", Msg::Chose("Wrap lines")).checked(true),
            submenu(
                "Move to",
                vec![
                    action("Toko API", "", Msg::Chose("Toko API")),
                    action("Payment Gateway", "", Msg::Chose("Payment Gateway")),
                    submenu("More", vec![action("Archive", "", Msg::Chose("Archive"))]),
                ],
            ),
            MenuItem::Separator,
            action("Delete", "⌫", Msg::Chose("Delete")).danger(),
        ]
    }

    /// The list below a search field: a heading, a tree with icons, and names and hints that
    /// are longer than the list is wide.
    fn sample_results() -> Vec<MenuItem<Msg>> {
        let entry = |name: &'static str, hint: &'static str| action(name, hint, Msg::Nothing);
        vec![
            heading("Places"),
            entry("Shop", "").icon(icons::BOX),
            entry("Returns", "")
                .icon(icons::FOLDER)
                .level(1)
                .checked(true),
            entry("Returns of the last quarter", "")
                .icon(icons::FOLDER)
                .level(2),
            MenuItem::Separator,
            heading("Recently closed"),
            entry("Download the yearly summary", "OPTIONS · Shop / Returns"),
        ]
    }

    /// The dialog of the page. `id` is the start of the IDs of its controls:
    /// the page shows the card a second time as a still picture.
    fn dialog_card(&self, id: &'static str) -> Element<'_, Msg> {
        let name = text_field(id, self.fields[1].edit())
            .id(format!("{id}-name"))
            .on_action(|action| Msg::Field(1, action));
        dialog("Save request", Msg::Dialog(false))
            .body(form([
                form_row("Name", name),
                form_row(
                    "Save to",
                    select(
                        format!("{id}-save-to"),
                        &["Toko API", "Payment Gateway"],
                        Some(0),
                        |_| Msg::Nothing,
                    ),
                ),
                form_row(
                    "Options",
                    checkbox_labeled(
                        format!("{id}-check"),
                        true,
                        "Keep the tab open",
                        Some(Msg::Nothing),
                    ),
                ),
            ]))
            .note(label("Saved on this computer").size(size::SMALL).muted())
            .button(
                plain("Cancel")
                    .id(format!("{id}-cancel"))
                    .on_press(Msg::Dialog(false)),
            )
            .button(
                primary("Save")
                    .id(format!("{id}-ok"))
                    .on_press(Msg::Dialog(false)),
            )
            .into()
    }

    fn overlays(&self) -> Element<'_, Msg> {
        let opened = self.menu_open.then(|| {
            popup(
                menu(Self::sample_menu(), Msg::MenuOpen(false)),
                Msg::MenuOpen(false),
            )
        });
        let buttons = row![
            popover(
                plain("Open menu")
                    .id("menu-button")
                    .on_press(Msg::MenuOpen(true)),
                opened
            ),
            dropdown(
                dropdown_button("Tools").id("tools").width(110),
                Self::sample_menu()
            ),
            container(select("format", &FORMATS, Some(self.select), Msg::Select)).width(140),
            tooltip(
                icon_button(icons::SLIDERS_HORIZONTAL, 16.0, false)
                    .id("settings")
                    .on_press(Msg::Nothing),
                "Settings"
            )
            .shortcut("⌘,"),
            plain("Open dialog")
                .id("open-dialog")
                .on_press(Msg::Dialog(true)),
            plain("Show toast")
                .id("push-toast")
                .on_press(Msg::PushToast),
        ]
        .spacing(12)
        .align_y(Center);
        let card = container(self.dialog_card("card"))
            .padding(20)
            .style(|theme: &Theme| container::Style {
                border: iced::border::rounded(12).width(1).color(tokens(theme).line),
                ..floating(theme)
            });
        column![
            group("OPENERS", buttons),
            row![
                group(
                    "MENU",
                    row![
                        container(menu(Self::sample_menu(), Msg::Nothing))
                            .padding(1)
                            .style(floating),
                        container(search_results(Self::sample_results()).width(240.0))
                            .padding(1)
                            .style(floating),
                    ]
                    .spacing(20)
                ),
                group("DIALOG WITH A FORM", card),
            ]
            .spacing(12)
        ]
        .spacing(12)
        .into()
    }

    fn feedback(&self) -> Element<'_, Msg> {
        let banners = column![
            banner(BannerKind::Warning, "Scripts are not run in this version")
                .action(plain("Review scripts").on_press(Msg::Nothing)),
            banner(BannerKind::Danger, "Changes can't be saved right now")
                .detail("The disk is full. Free some space, then try again.")
                .action(plain("Retry").on_press(Msg::Nothing)),
            banner(
                BannerKind::Info,
                "Proxy: the settings of the system are used"
            )
            .on_dismiss(Msg::Nothing),
            banner(BannerKind::Danger, "Secrets are locked")
                .detail("The keychain did not answer.")
                .action(plain("Retry").on_press(Msg::Nothing))
                .app_level(),
        ]
        .spacing(8);
        let progress = column![
            row![note("Unknown length"), progress_line().reduced_motion(true)].align_y(Center),
            row![note("40 percent"), progress_line().value(0.4)].align_y(Center),
        ]
        .spacing(12);
        let cards = [
            card(icons::PLUS, "New request", "Type a URL and press Send."),
            card(
                icons::UPLOAD,
                "Import",
                "Open a Postman collection, or paste a cURL command.",
            ),
            card(
                icons::FOLDER,
                "New collection",
                "Group requests that share auth and variables.",
            ),
        ]
        .map(|card| card.on_press(Msg::Nothing).into());
        let empty = empty_state(
            "Send your first request",
            "Everything stays on this computer. You don't need an account.",
            cards,
        );
        let side = empty_note(
            "No collections yet",
            [
                link("New collection").on_press(Msg::Nothing).into(),
                link("Import").on_press(Msg::Nothing).into(),
            ],
        );
        column![
            group("BANNERS", banners),
            group("PROGRESS", progress),
            row![
                container(group("EMPTY WORK AREA", container(empty).height(250))).width(Fill),
                container(group("EMPTY LIST", side)).width(260),
            ]
            .spacing(12),
        ]
        .spacing(12)
        .into()
    }

    fn pills(&self, id: &'static str) -> Element<'_, Msg> {
        let tabs = SECTIONS
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let tab = PillTab::new(name).badge(match index {
                    0 | 4 => Badge::Dot,
                    2 => Badge::Count("8".into()),
                    _ => Badge::None,
                });
                if *name == "Cookies" {
                    tab.hide_first()
                } else {
                    tab
                }
            })
            .collect();
        pill_tabs(id, tabs, self.pill, Msg::Pill)
    }

    fn navigation(&self) -> Element<'_, Msg> {
        let strips = column![
            tab_strip(&self.few, |_| icons::INFO, |_| Msg::Nothing)
                .reduced_motion(true)
                .after(icon_button(icons::PLUS, 16.0, true).on_press(Msg::Nothing)),
            tab_strip(&self.many, |_| icons::INFO, Msg::Tab)
                .id("many")
                .after(icon_button(icons::PLUS, 16.0, true).on_press(Msg::Nothing)),
        ]
        .spacing(8);
        let crumbs = [
            "Toko API",
            "Products",
            "Variants",
            "Stock",
            "Get stock of a variant",
        ];
        let rows = column![
            row![note("Pills"), self.pills("wide")].align_y(Center),
            row![
                note("Pills, narrow"),
                container(self.pills("narrow")).width(self.narrow)
            ]
            .align_y(Center),
            row![note("Breadcrumb"), breadcrumb("crumb", &crumbs, Msg::Crumb)].align_y(Center),
            row![
                note("Breadcrumb, narrow"),
                container(breadcrumb("short", &crumbs, Msg::Crumb)).width(self.narrow)
            ]
            .align_y(Center),
        ]
        .spacing(10);
        let item = |icon: char, name: &'static str, tip: &'static str| NavItem {
            icon,
            name,
            tip,
            message: Msg::Nothing,
            mark: false,
        };
        let side = row![
            rail(
                "rail",
                [
                    item(icons::TEXT_ALIGN_START, "Items", "Collections"),
                    item(icons::LAYERS, "Env", "Environments"),
                    item(icons::CLOCK, "History", "History"),
                ],
                Some(0),
            ),
            container(self.tree()).width(280).height(330),
            container(strip(
                "strip",
                [
                    item(icons::CODE, "", "Code"),
                    item(icons::BRACES, "", "Variables"),
                    item(icons::INFO, "", "Info"),
                ],
                Some(2),
            ))
            .width(40),
            container(panel(
                container(column![
                    section_button("Themes", true).on_press(Msg::Nothing),
                    section_button("Shortcuts", false).on_press(Msg::Nothing),
                ])
                .padding(8)
            ))
            .width(164)
            .height(80),
        ]
        .spacing(8);
        column![
            container(strips).padding([0, 4]),
            group("PILLS AND BREADCRUMB", rows),
            row![
                label("Rail, tree with a drag under way, strip, list of sections")
                    .size(size::SMALL)
                    .muted()
            ]
            .padding([0, 4]),
            side,
        ]
        .spacing(12)
        .into()
    }

    fn tree(&self) -> Element<'_, Msg> {
        let mut list = tree_list(&self.list, &self.rows)
            .id("tree")
            .selected(self.selected)
            .on_click(Msg::Row)
            .on_nav(Msg::Nav)
            .on_key(Msg::Key)
            .on_drag(Msg::Drag)
            .drag(&self.drag)
            .on_menu(|_| Msg::Nothing);
        if let Some((id, field)) = &self.rename {
            list = list.rename(
                *id,
                field.edit(),
                Msg::Rename,
                Msg::RenameDone(true),
                Msg::RenameDone(false),
            );
        }
        panel(container(list).padding([6, 0])).into()
    }

    fn tokens(&self) -> Element<'_, Msg> {
        type Pick = fn(&Tokens) -> Color;
        let colors: [(&str, Pick); 20] = [
            ("ground", |t| t.ground),
            ("panel", |t| t.panel),
            ("surface", |t| t.surface),
            ("selection", |t| t.selection),
            ("hover-ground", |t| t.hover_ground),
            ("line", |t| t.line),
            ("border-control", |t| t.border_control),
            ("text", |t| t.text),
            ("text-muted", |t| t.text_muted),
            ("primary", |t| t.primary),
            ("on-primary", |t| t.on_primary),
            ("link", |t| t.link),
            ("link-soft", |t| t.link_soft),
            ("success", |t| t.success),
            ("success-soft", |t| t.success_soft),
            ("warning", |t| t.warning),
            ("warning-soft", |t| t.warning_soft),
            ("danger", |t| t.danger),
            ("danger-soft", |t| t.danger_soft),
            ("keyword", |t| t.keyword),
        ];
        let swatch = |(name, pick): (&'static str, Pick)| -> Element<'_, Msg> {
            let square = container(space())
                .width(28)
                .height(28)
                .style(move |theme: &Theme| {
                    let t = tokens(theme);
                    container::Style {
                        background: Some(pick(t).into()),
                        border: iced::border::rounded(6).width(1).color(t.border_control),
                        ..container::Style::default()
                    }
                });
            container(
                row![square, label(name).size(size::SMALL)]
                    .spacing(8)
                    .align_y(Center),
            )
            .width(160)
            .into()
        };
        let swatches = column(
            colors
                .chunks(6)
                .map(|line| row(line.iter().copied().map(swatch)).spacing(8).into()),
        )
        .spacing(8);
        let methods = [
            "GET",
            "POST",
            "PUT",
            "PATCH",
            "DELETE",
            "HEAD",
            "OPTIONS",
            "PROPFIND",
            "ВЗЯТЬ",
        ];
        let chips = column![
            row(methods.iter().map(|m| chip(m, true, false))).spacing(8),
            row(methods.iter().map(|m| chip(m, false, false))).spacing(8),
            row(methods.iter().map(|m| tab_chip(m, false))).spacing(8),
            row(MethodKind::ALL
                .map(|kind| label(format!("{kind:?}")).size(size::SMALL).muted().into()))
            .spacing(14),
        ]
        .spacing(8);
        let sample = |name: &'static str, font: iced::Font, px: f32| -> Element<'_, Msg> {
            row![
                note(name),
                text("Get product 200 OK 0123456789").font(font).size(px)
            ]
            .align_y(Center)
            .into()
        };
        let types = column![
            sample("Title 16", font::UI_SEMIBOLD, size::TITLE),
            sample("Body 13", font::UI, size::BODY),
            sample("Medium 13", font::UI_MEDIUM, size::BODY),
            sample("Small 12", font::UI, size::SMALL),
            sample("Tiny 11", font::UI_SEMIBOLD, size::TINY),
            sample("Code 12", font::CODE, size::SMALL),
            sample("Italic 13", font::UI_ITALIC, size::BODY),
        ]
        .spacing(6);
        let all = column(icons::ALL.chunks(26).map(|line| {
            row(line.iter().map(|(_, code)| icon(*code, 16.0).into()))
                .spacing(14)
                .into()
        }))
        .spacing(12);
        column![
            group("COLOURS", swatches),
            row![group("METHOD CHIPS", chips), group("TYPE", types)].spacing(12),
            group("ICONS", all),
        ]
        .spacing(12)
        .into()
    }
}
