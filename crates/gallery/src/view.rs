//! The window of the example.

use api_ui_kit::focus::area;
use api_ui_kit::model::shell::{Divider, RightMode};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::theme::{scroll_direction, scrollbar, tokens};
use api_ui_kit::tokens::{
    metric::{self, GAP},
    radius, size,
};
use api_ui_kit::widget::button::{Badge, icon_button, line, link, plain, primary, split};
use api_ui_kit::widget::dialog::{dialog as dialog_card, form, form_row, modal};
use api_ui_kit::widget::dropdown::dropdown;
use api_ui_kit::widget::field::{Frame, TextField, text_field, var_input};
use api_ui_kit::widget::kv::{cell_id, kv_table};
use api_ui_kit::widget::label::{icon, label};
use api_ui_kit::widget::menu::{MenuItem, action, completions, menu, submenu};
use api_ui_kit::widget::nav::{NavItem, rail as kit_rail, strip as kit_strip};
use api_ui_kit::widget::overflow::{PillTab, breadcrumb, pill_tabs};
use api_ui_kit::widget::owner::owned;
use api_ui_kit::widget::panel::panel;
use api_ui_kit::widget::popover::{Placement, Popup, popover, popup};
use api_ui_kit::widget::pressable::{Look, Pressable, pressable};
use api_ui_kit::widget::slots::{Slot, slots};
use api_ui_kit::widget::splitter::{between_columns, between_rows};
use api_ui_kit::widget::tabs::tab_strip;
use api_ui_kit::widget::tabs::{closed_tabs_menu, open_tabs_menu, tab_menu};
use api_ui_kit::widget::toast::toast_layer;
use api_ui_kit::widget::tree::tree_list;
use api_ui_kit::{font, icon as icons};
use iced::advanced::widget::Id;
use iced::widget::{Space, column, container, mouse_area, row, scrollable, space, text};
use iced::{Center, Color, Element, Fill, Point, Rectangle, Size, Theme, border};

use crate::{ENVIRONMENTS, Gallery, MenuKind, Message, Page, Place, RowCommand, data};

/// Areas in `F6` order.
pub mod areas {
    pub const HEADER: u16 = 0;
    pub const RAIL: u16 = 1;
    pub const SIDEBAR: u16 = 2;
    pub const TABS: u16 = 3;
    pub const REQUEST: u16 = 4;
    pub const RESPONSE: u16 = 5;
    pub const RIGHT: u16 = 6;
    pub const CONSOLE: u16 = 7;
    pub const FOOTER: u16 = 8;
}

pub fn params_owner(tab: TabId) -> u64 {
    tab.0 * 4 + 1
}

pub fn path_owner(tab: TabId) -> u64 {
    tab.0 * 4 + 2
}

pub fn place_id(tab: TabId, place: Place) -> Id {
    match place {
        Place::Url => Id::from(format!("url-{}", tab.0)),
        Place::Cell(cell) => cell_id(params_owner(tab), cell),
    }
}

pub fn window(app: &Gallery) -> Element<'_, Message> {
    let Size { width, height } = app.size;
    let frame = app.sizes.resolve(width, height);
    let rect =
        |x, y, width, height| Some(Rectangle::new(Point::new(x, y), Size::new(width, height)));
    let slot = |at, content| Slot {
        at,
        floating: false,
        content,
    };

    let top = metric::HEADER;
    let rail_x = GAP;
    let side_x = rail_x + metric::RAIL + GAP;
    let work_x = side_x + frame.sidebar.map_or(0.0, |w| w + GAP);
    let strip_x = width - GAP - metric::STRIP;
    let pane_y = top + metric::TAB + GAP;
    let response_y = pane_y + frame.request + GAP;
    let console_y = top + frame.body + GAP;
    let split = |divider| move |event| Message::Split(divider, event);

    let request = app
        .tabs
        .active()
        .and_then(|id| app.pages.get(&id).map(|page| request(app, id, page)));
    let request = request.unwrap_or_else(|| panel(space()).into());
    let right = frame.right.map(|(w, mode)| (strip_x - GAP - w, w, mode));
    let floating = right.is_some_and(|(_, _, mode)| mode == RightMode::Overlay);

    let parts = [
        slot(
            rect(0.0, 0.0, width, metric::HEADER),
            area(areas::HEADER, header(app)).into(),
        ),
        slot(
            rect(rail_x, top, metric::RAIL, frame.body),
            area(areas::RAIL, rail(app)).into(),
        ),
        slot(
            frame.sidebar.and_then(|w| rect(side_x, top, w, frame.body)),
            area(areas::SIDEBAR, sidebar(app)).into(),
        ),
        slot(
            frame
                .sidebar
                .and_then(|w| rect(side_x + w, top, GAP, frame.body)),
            between_columns(split(Divider::Sidebar)).into(),
        ),
        slot(
            rect(work_x, top, frame.work, metric::TAB),
            area(areas::TABS, tab_bar(app)).into(),
        ),
        slot(
            rect(work_x, pane_y, frame.work, frame.request),
            area(areas::REQUEST, request).into(),
        ),
        slot(
            rect(work_x, pane_y + frame.request, frame.work, GAP),
            between_rows(split(Divider::Response)).into(),
        ),
        slot(
            rect(work_x, response_y, frame.work, frame.response),
            area(areas::RESPONSE, response()).into(),
        ),
        Slot {
            at: right.and_then(|(x, w, _)| rect(x, top, w, frame.body)),
            floating,
            content: area(areas::RIGHT, right_panel(floating)).into(),
        },
        Slot {
            at: right.and_then(|(x, _, _)| rect(x - GAP, top, GAP, frame.body)),
            floating,
            content: between_columns(split(Divider::Right)).into(),
        },
        slot(
            rect(strip_x, top, metric::STRIP, frame.body),
            area(areas::RIGHT, strip(app)).into(),
        ),
        slot(
            frame
                .console
                .and_then(|_| rect(0.0, console_y - GAP, width, GAP)),
            between_rows(split(Divider::Console)).into(),
        ),
        slot(
            frame
                .console
                .and_then(|h| rect(GAP, console_y, width - 2.0 * GAP, h)),
            area(
                areas::CONSOLE,
                panel(container(label("Console").font(font::UI_SEMIBOLD)).padding(12)),
            )
            .into(),
        ),
        slot(
            rect(0.0, height - metric::FOOTER, width, metric::FOOTER),
            area(areas::FOOTER, footer(app)).into(),
        ),
    ];
    let window = modal(
        slots(parts),
        app.dialog.then(|| dialog(app)),
        Message::CloseDialog,
    );
    toast_layer(window, &app.toasts, Message::Toast)
}

fn header(app: &Gallery) -> Element<'_, Message> {
    let light = |r, g, b| {
        container(space())
            .width(12)
            .height(12)
            .style(move |_: &Theme| container::Style {
                background: Some(Color::from_rgb8(r, g, b).into()),
                border: border::rounded(6),
                ..container::Style::default()
            })
    };
    let lights: Element<'_, Message> = if app.mock_buttons {
        container(
            row![
                light(0xFF, 0x5F, 0x57),
                light(0xFE, 0xBC, 0x2E),
                light(0x28, 0xC8, 0x40)
            ]
            .spacing(8),
        )
        .padding(iced::Padding::ZERO.top(9).left(0))
        .height(Fill)
        .into()
    } else {
        Space::new().width(52).into()
    };
    let home = pressable(
        row![
            icon(icons::HOUSE, 14.0),
            label("Home").font(font::UI_MEDIUM)
        ]
        .spacing(6)
        .align_y(Center),
    )
    .id("home")
    .height(28)
    .padding([0, 8])
    .on_press(Message::Nothing)
    .look(|t, s| Look {
        background: s.hovered.then_some(t.hover_ground),
        edge: None,
        text: Some(t.text),
    });
    let left = row![
        lights,
        Space::new().width(18),
        icon_button(icons::CHEVRON_LEFT, 16.0, true)
            .id("back")
            .on_press(Message::Nothing),
        icon_button(icons::CHEVRON_RIGHT, 16.0, true)
            .id("forward")
            .on_press(Message::Nothing),
        home,
    ]
    .spacing(5)
    .align_y(Center);
    let search = pressable(
        row![
            icon(icons::SEARCH, 14.0).muted(),
            label("Search").muted().fill(),
            label("⌘K").size(size::TINY).muted()
        ]
        .spacing(8)
        .align_y(Center),
    )
    .id("search")
    .width(420)
    .height(metric::CONTROL)
    .padding([0, 10])
    .on_press(Message::OpenDialog)
    .look(|t, _| Look {
        background: Some(t.panel),
        edge: Some(t.border_control),
        text: Some(t.text),
    });
    let settings = icon_button(icons::SLIDERS_HORIZONTAL, 16.0, true)
        .id("settings")
        .on_press(Message::ToggleTheme);
    row![
        container(left).width(Fill),
        search,
        container(settings).align_right(Fill),
    ]
    .padding([0, 12])
    .height(metric::HEADER)
    .align_y(Center)
    .into()
}

fn rail(app: &Gallery) -> Element<'_, Message> {
    let item = |index: usize, icon: char, name: &'static str, tip: &'static str| NavItem {
        icon,
        name,
        tip,
        message: Message::Rail(index),
        mark: false,
    };
    kit_rail(
        "rail",
        [
            item(0, icons::TEXT_ALIGN_START, "Items", "Collections"),
            item(1, icons::LAYERS, "Env", "Environments"),
            item(2, icons::CLOCK, "History", "History"),
        ],
        Some(app.rail),
    )
}

/// The menu of a row: the commands that stand in for dragging, with the
/// collections as a submenu.
fn row_menu(app: &Gallery, id: u64) -> Vec<MenuItem<Message>> {
    let send = |command| Message::RowCommand(id, command);
    let collections = app
        .nodes
        .iter()
        .filter(|n| n.id != id)
        .map(|n| action(n.name.as_str(), "", send(RowCommand::MoveTo(n.id))))
        .collect();
    let is_collection = app.nodes.iter().any(|n| n.id == id);
    let mut items = vec![
        action("Rename", "Enter", send(RowCommand::Rename)),
        MenuItem::Separator,
        action("Move up", "", send(RowCommand::MoveUp)),
        action("Move down", "", send(RowCommand::MoveDown)),
    ];
    if !is_collection {
        items.push(submenu("Move to", collections));
    }
    items.push(MenuItem::Separator);
    items.push(action("Delete", "⌫", send(RowCommand::Delete)).danger());
    items
}

fn sidebar(app: &Gallery) -> Element<'_, Message> {
    let filter = text_field("filter", app.filter.edit())
        .id("filter")
        .icon(icons::FUNNEL)
        .placeholder("Filter")
        .on_action(Message::Filter);
    let new_menu = (app.menu == Some(MenuKind::NewItem)).then(|| {
        let item = |name: &str| action(name, "", Message::Menu(None));
        popup(
            menu(
                vec![
                    item("New request"),
                    item("New collection"),
                    MenuItem::Separator,
                    item("Import…"),
                ],
                Message::Menu(None),
            ),
            Message::Menu(None),
        )
    });
    let bar = row![
        filter,
        popover(
            icon_button(icons::PLUS, 16.0, false)
                .id("new")
                .on_press(Message::Menu(Some(MenuKind::NewItem))),
            new_menu,
        ),
        icon_button(icons::ELLIPSIS, 16.0, false)
            .id("more")
            .on_press(Message::Nothing),
    ]
    .spacing(3)
    .padding(8)
    .align_y(Center);
    let title = row![
        label("Collections")
            .size(size::TINY)
            .font(font::UI_SEMIBOLD)
            .muted()
            .fill(),
        icon_button(icons::PLUS, 14.0, false)
            .id("new-collection")
            .on_press(Message::Nothing),
    ]
    .height(30)
    .padding(iced::Padding::ZERO.left(14).right(8))
    .align_y(Center);
    let mut list = tree_list(&app.list, &app.rows)
        .id("tree")
        .selected(app.selected)
        .on_click(Message::Row)
        .on_nav(Message::Tree)
        .on_key(Message::TreeKey)
        .on_drag(Message::Drag)
        .drag(&app.drag)
        .on_menu(|id| Message::RowMenu(id, None))
        .on_add(Message::AddRequest);
    if let Some((id, field)) = &app.rename {
        list = list
            .rename(
                *id,
                field.edit(),
                Message::Rename,
                Message::RenameDone(true),
                Message::RenameDone(false),
            )
            .on_rename_left(Message::RenameLeft);
    }
    if let Some((id, at)) = app.row_menu {
        let close = Message::Menu(None);
        let mut shown = popup(menu(row_menu(app, id), close.clone()), close);
        if let Some(at) = at {
            shown = shown.at(at);
        }
        list = list.popup(id, shown);
    }
    panel(column![bar, title, list]).into()
}

fn tab_bar(app: &Gallery) -> Element<'_, Message> {
    // The open tabs, then the ones that were closed last.
    let mut listed = open_tabs_menu(&app.tabs, Message::Tab);
    let closed = closed_tabs_menu(&app.tabs, |tab| Message::Reopen(tab.item.clone()));
    if !closed.is_empty() {
        listed.push(MenuItem::Separator);
        listed.extend(closed);
    }
    let all_tabs = dropdown(
        icon_button(icons::CHEVRON_DOWN, 14.0, true).id("all-tabs"),
        listed,
    )
    .menu_width(260.0);
    let mut strip = tab_strip(&app.tabs, |_| icons::INFO, Message::Tab)
        .id("tabs")
        .after(
            row![
                icon_button(icons::PLUS, 16.0, true)
                    .id("new-tab")
                    .on_press(Message::Nothing),
                all_tabs,
            ]
            .spacing(4),
        );
    if let Some(id) = app.tab_menu {
        let items = tab_menu(&app.tabs, id, move |command| {
            Message::TabCommand(id, command)
        });
        strip = strip.popup(
            id,
            popup(menu(items, Message::Menu(None)), Message::Menu(None)),
        );
    }
    let env = pressable(
        row![
            container(space())
                .width(10)
                .height(10)
                .style(|theme: &Theme| container::Style {
                    background: Some(tokens(theme).warning.into()),
                    border: border::rounded(2),
                    ..container::Style::default()
                }),
            label(ENVIRONMENTS[app.env]).font(font::UI_MEDIUM),
            icon(icons::CHEVRON_DOWN, 12.0).muted(),
        ]
        .spacing(7)
        .align_y(Center),
    )
    .id("environment")
    .height(28)
    .padding([0, 8])
    .on_press(Message::Menu(Some(MenuKind::Environment)))
    .look(|t, s| Look {
        background: s.hovered.then_some(t.hover_ground),
        edge: None,
        text: Some(t.text),
    });
    let env_menu = (app.menu == Some(MenuKind::Environment)).then(|| {
        let mut items: Vec<_> = ENVIRONMENTS
            .iter()
            .enumerate()
            .map(|(i, name)| action(*name, "", Message::PickEnv(i)).checked(i == app.env))
            .collect();
        items.push(MenuItem::Separator);
        items.push(action("Manage environments", "", Message::Menu(None)));
        popup(menu(items, Message::Menu(None)), Message::Menu(None)).placement(Placement::BelowEnd)
    });
    row![
        strip,
        popover(env, env_menu),
        icon_button(icons::BRACES, 16.0, true)
            .id("variables")
            .on_press(Message::Nothing),
    ]
    .spacing(4)
    .align_y(Center)
    .padding(iced::Padding::ZERO.right(8))
    .into()
}

/// Popup with the value and the scope of a variable.
fn variable_popup<'a>(app: &'a Gallery) -> Option<Popup<'a, Message>> {
    let state = app.popup.as_ref()?;
    let name = app.popup_name()?;
    let found = app.vars.iter().find(|(n, _)| *n == name);
    let head = |text: String| label(text).font(font::CODE).size(size::SMALL);
    let content: Element<'a, Message> = match found {
        Some((name, value)) => column![
            head(name.clone()).fill(),
            text_field(("variable", name), value.edit())
                .id("variable-value")
                .font(font::CODE, size::SMALL)
                .on_action(Message::VarValue)
                .on_submit(Message::CloseVar),
            label("Environment: Staging")
                .size(size::TINY)
                .muted()
                .fill(),
        ]
        .spacing(8)
        .into(),
        None => column![
            head(name).color(|t| t.danger).fill(),
            label("Not found").muted().fill(),
            plain("Create in Staging")
                .id("create-variable")
                .on_press(Message::Nothing),
        ]
        .spacing(8)
        .into(),
    };
    let content = mouse_area(container(content).width(300).padding(12))
        .on_enter(Message::VarInside(true))
        .on_exit(Message::VarInside(false));
    let popup = popup(content, Message::CloseVar);
    Some(if state.pinned { popup } else { popup.passive() })
}

/// Adds the popup of a variable or the suggestions to a field.
fn with_popup<'a>(
    app: &'a Gallery,
    tab: TabId,
    place: Place,
) -> Option<(std::ops::Range<usize>, Popup<'a, Message>)> {
    if let Some(state) = app
        .popup
        .as_ref()
        .filter(|p| p.tab == tab && p.place == place)
    {
        return Some((state.token.range.clone(), variable_popup(app)?));
    }
    let (range, found) = app.completion(tab, place)?;
    let items = found
        .into_iter()
        .map(|(name, value)| {
            action(
                name.as_str(),
                value.value(),
                Message::Complete(tab, place, name.clone()),
            )
        })
        .collect();
    Some((
        range,
        popup(completions(items), Message::CloseCompletion)
            .passive()
            .shrinks(),
    ))
}

fn request<'a>(app: &'a Gallery, tab: TabId, page: &'a Page) -> Element<'a, Message> {
    let title = app.tabs.get(tab).map_or("", |t| t.title.as_str());
    let method = app
        .tabs
        .get(tab)
        .and_then(|t| t.method.as_deref())
        .unwrap_or("GET");
    let head = row![
        breadcrumb("crumb", &["Toko API", "Products", title], |_| {
            Message::Nothing
        }),
        split(
            "save",
            "Save",
            false,
            Message::OpenDialog,
            Message::Menu(Some(MenuKind::Save))
        ),
    ]
    .spacing(8)
    .height(44)
    .padding(iced::Padding::ZERO.left(12).right(12))
    .align_y(Center);

    let kind = api_ui_kit::tokens::MethodKind::of(method);
    let method_button = pressable(
        row![
            label(method).font(font::UI_SEMIBOLD),
            icon(icons::CHEVRON_DOWN, 12.0).muted()
        ]
        .spacing(10)
        .align_y(Center),
    )
    .id("method")
    .height(Fill)
    .padding(iced::Padding::ZERO.left(12).right(10))
    .radius(border::left(radius::CONTROL - 1.0))
    .on_press(Message::Menu(Some(MenuKind::Method)))
    .look(move |t, s| Look {
        background: s.hovered.then_some(t.surface),
        edge: None,
        text: Some(t.chip(kind).text),
    });
    let mut url: TextField<'a, Message> =
        var_input((tab, "url"), page.url.edit(), |name| app.resolve(name))
            .url()
            .id(place_id(tab, Place::Url))
            .font(font::CODE, size::BODY)
            .frame(Frame::Inset(border::right(radius::CONTROL - 1.0)))
            .height(metric::URL - 2.0)
            .padding([0, 12])
            .placeholder("Enter a URL or paste a cURL command")
            .on_action(move |action| Message::Url(tab, action))
            .on_submit(Message::Send)
            .on_var(move |event| Message::Var(tab, Place::Url, event));
    if let Some((range, popup)) = with_popup(app, tab, Place::Url) {
        url = url.popup(range, popup);
    }
    let box_ = container(row![method_button, line(true), url])
        .height(metric::URL)
        .padding(1)
        .style(|theme: &Theme| {
            let t = tokens(theme);
            container::Style {
                background: Some(t.panel.into()),
                border: border::rounded(radius::CONTROL)
                    .width(1)
                    .color(t.border_control),
                ..container::Style::default()
            }
        });
    let send_menu = (app.menu == Some(MenuKind::Send)).then(|| {
        popup(
            menu(
                vec![
                    action("Send and Download", "", Message::Send),
                    action("Send after delay…", "", Message::Menu(None)),
                ],
                Message::Menu(None),
            ),
            Message::Menu(None),
        )
        .placement(Placement::BelowEnd)
    });
    let send = popover(
        split(
            "send",
            "Send",
            true,
            Message::Send,
            Message::Menu(Some(MenuKind::Send)),
        ),
        send_menu,
    );
    let bar = row![box_, send]
        .spacing(8)
        .padding(iced::Padding::ZERO.left(16).right(12).bottom(8));

    let sections = [
        "Docs",
        "Params",
        "Authorization",
        "Headers",
        "Body",
        "Scripts",
        "Settings",
    ];
    let pills = pill_tabs(
        "section",
        sections
            .iter()
            .enumerate()
            .map(|(i, name)| {
                PillTab::new(name).badge(match i {
                    1 | 5 => Badge::Dot,
                    3 => Badge::Count("8".into()),
                    _ => Badge::None,
                })
            })
            .collect(),
        page.section,
        Message::Section,
    );
    let pills = row![
        pills,
        link("Cookies").id("cookies").on_press(Message::Nothing),
    ]
    .height(40)
    .padding(iced::Padding::ZERO.left(10).right(8))
    .align_y(Center);

    let section = |name: &'static str| {
        row![label(name).font(font::UI_SEMIBOLD).fill()]
            .height(28)
            .align_y(Center)
    };
    let mut params = kv_table(
        params_owner(tab),
        &page.params,
        |name: &str| app.resolve(name),
        move |a| Message::Params(tab, a),
    )
    .on_var(move |cell, event| Message::Var(tab, Place::Cell(cell), event));
    let cells = page.params.rows().iter().flat_map(|row| {
        api_ui_kit::model::kv::Column::ALL.map(|column| api_ui_kit::model::kv::Cell {
            row: row.id,
            column,
        })
    });
    // Only the open popup or the cell that was edited last can need one.
    let wanted = app.popup.as_ref().filter(|p| p.tab == tab).map(|p| p.place);
    for cell in cells.filter(|c| wanted.is_none_or(|w| w == Place::Cell(*c))) {
        if let Some((range, popup)) = with_popup(app, tab, Place::Cell(cell)) {
            params = params.popup(cell, range, popup);
            break;
        }
    }
    let mut content = column![
        section("Query Params")
            .push(link("Bulk Edit").id("bulk").on_press(Message::Nothing))
            .push(
                icon_button(icons::COLUMNS_3, 14.0, false)
                    .id("columns")
                    .on_press(Message::Nothing)
            ),
        params,
    ]
    .spacing(6)
    .padding(iced::Padding::new(12.0).top(4).left(16).bottom(16));
    if !page.path.rows().is_empty() {
        content = content.push(section("Path Variables")).push(kv_table(
            path_owner(tab),
            &page.path,
            |name: &str| app.resolve(name),
            move |a| Message::PathVars(tab, a),
        ));
    }
    let content = scrollable(content)
        .id(Id::from(format!("params-{}", tab.0)))
        .direction(scroll_direction())
        .style(scrollbar)
        .height(Fill);
    // iced would otherwise hand the scroll position, an open menu and the
    // focus of this tab to the next one that is shown at the same place.
    let page = column![head, bar, pills, content].height(Fill);
    panel(owned(tab.0, page)).into()
}

fn response<'a>() -> Element<'a, Message> {
    let count = |n: &str| Badge::Count(n.into());
    let status = container(label("200 OK").size(size::SMALL).font(font::UI_SEMIBOLD))
        .padding([3, 8])
        .style(|theme: &Theme| {
            let t = tokens(theme);
            container::Style {
                background: Some(t.success_soft.into()),
                text_color: Some(t.success),
                border: border::rounded(radius::CONTROL),
                ..container::Style::default()
            }
        });
    let tabs = pill_tabs(
        "response",
        vec![
            PillTab::new("Body"),
            PillTab::new("Cookies").badge(count("1")),
            PillTab::new("Headers").badge(count("9")),
            PillTab::new("Test Results").badge(count("3/3")),
        ],
        0,
        |_| Message::Nothing,
    );
    let bar = row![
        tabs,
        status,
        label("143 ms").size(size::SMALL),
        label("1.1 KB").size(size::SMALL),
        icon_button(icons::GLOBE, 14.0, false)
            .id("network")
            .on_press(Message::Nothing),
        link("Save as example")
            .id("save-example")
            .on_press(Message::Nothing),
        icon_button(icons::ELLIPSIS, 16.0, false)
            .id("response-more")
            .on_press(Message::Nothing),
    ]
    .spacing(10)
    .height(40)
    .padding(iced::Padding::ZERO.left(10).right(12))
    .align_y(Center);
    let small = |name: &'static str, active: bool| -> Pressable<'a, Message> {
        pressable(label(name).size(size::SMALL).font(if active {
            font::UI_MEDIUM
        } else {
            font::UI
        }))
        .height(24)
        .padding([0, 8])
        .on_press(Message::Nothing)
        .look(move |t, s| Look {
            background: if active {
                Some(t.surface)
            } else {
                s.hovered.then_some(t.surface)
            },
            edge: None,
            text: Some(if active { t.text } else { t.text_muted }),
        })
    };
    // The format is a menu in the application; here it only looks like one.
    let json = pressable(
        row![
            label("JSON").size(size::SMALL).font(font::UI_MEDIUM),
            icon(icons::CHEVRON_DOWN, 11.0).muted()
        ]
        .spacing(6)
        .align_y(Center),
    )
    .id("format")
    .height(24)
    .padding([0, 8])
    .on_press(Message::Nothing)
    .look(|t, _| Look {
        background: Some(t.surface),
        edge: None,
        text: Some(t.text),
    });
    let format = row![
        json,
        small("Preview", false).id("preview"),
        small("Visualize", false).id("visualize"),
        Space::new().width(Fill),
        icon_button(icons::TEXT_WRAP, 14.0, false)
            .id("wrap")
            .on_press(Message::Nothing),
        icon_button(icons::FUNNEL, 14.0, false)
            .id("response-filter")
            .on_press(Message::Nothing),
        icon_button(icons::SEARCH, 14.0, false)
            .id("response-search")
            .on_press(Message::Nothing),
        icon_button(icons::COPY, 14.0, false)
            .id("copy")
            .on_press(Message::Nothing),
    ]
    .spacing(4)
    .height(32)
    .padding(iced::Padding::ZERO.left(12).right(10))
    .align_y(Center);
    let code = column(data::RESPONSE.lines().enumerate().map(|(i, content)| {
        let number = text(format!("{}", i + 1))
            .font(font::CODE)
            .size(size::SMALL)
            .width(30)
            .align_x(iced::Right)
            .style(|theme: &Theme| text::Style {
                color: Some(tokens(theme).text_muted),
            });
        row![number, code_line(content)]
            .spacing(14)
            .height(size::CODE_LINE)
            .align_y(Center)
            .into()
    }));
    let code = scrollable(
        container(code)
            .width(Fill)
            .padding(iced::Padding::ZERO.top(6).bottom(12)),
    )
    .direction(scroll_direction())
    .style(scrollbar)
    .height(Fill);
    panel(column![bar, format, code]).into()
}

fn code_line<'a>(content: &'a str) -> Element<'a, Message> {
    let pieces = data::color_line(content);
    row(pieces.into_iter().map(|(piece, code)| {
        text(piece)
            .font(font::CODE)
            .size(size::SMALL)
            .wrapping(text::Wrapping::None)
            .style(move |theme: &Theme| {
                let t = tokens(theme);
                let color = match code {
                    data::Code::Plain => t.text,
                    data::Code::Key => t.link,
                    data::Code::Text => t.success,
                    data::Code::Number => t.warning,
                };
                text::Style { color: Some(color) }
            })
            .into()
    }))
    .into()
}

fn right_panel<'a>(floating: bool) -> Element<'a, Message> {
    let content = column![
        row![
            label("Code").font(font::UI_SEMIBOLD).fill(),
            icon_button(icons::X, 14.0, false)
                .id("close-right")
                .on_press(Message::ToggleRight),
        ]
        .align_y(Center),
        label("curl --request GET")
            .font(font::CODE)
            .size(size::SMALL)
            .fill(),
    ]
    .spacing(8)
    .padding(12);
    panel(content).floating(floating).into()
}

fn strip(app: &Gallery) -> Element<'_, Message> {
    let item = |icon: char, tip: &'static str| NavItem {
        icon,
        name: "",
        tip,
        message: Message::ToggleRight,
        mark: false,
    };
    kit_strip(
        "strip",
        [
            item(icons::CODE, "Code"),
            item(icons::BRACES, "Variables"),
            item(icons::INFO, "Info"),
        ],
        app.sizes.right_open.then_some(0),
    )
}

fn footer(app: &Gallery) -> Element<'_, Message> {
    let item =
        |id: &'static str, content: Element<'static, Message>, active: bool, message: Message| {
            pressable(content)
                .id(id)
                .height(metric::FOOTER_BUTTON)
                .padding([0, 5])
                .radius(radius::CHIP)
                .on_press(message)
                .look(move |t, s| Look {
                    background: if active {
                        Some(t.panel)
                    } else {
                        s.hovered.then_some(t.hover_ground)
                    },
                    edge: None,
                    text: Some(if active { t.text } else { t.text_muted }),
                })
        };
    let console = row![icon(icons::TERMINAL, 13.0), label("Console")]
        .spacing(6)
        .align_y(Center);
    let tools = row![label("Tools"), icon(icons::CHEVRON_DOWN, 12.0)]
        .spacing(5)
        .align_y(Center);
    row![
        item(
            "console",
            console.into(),
            app.sizes.console_open,
            Message::ToggleConsole
        ),
        Space::new().width(Fill),
        item("globals", label("Globals").into(), false, Message::Nothing),
        item("tools", tools.into(), false, Message::Nothing),
        item(
            "toggle-sidebar",
            icon(icons::PANEL_LEFT, 14.0).into(),
            app.sizes.sidebar_open,
            Message::ToggleSidebar
        ),
        item(
            "toggle-console",
            icon(icons::PANEL_BOTTOM, 14.0).into(),
            app.sizes.console_open,
            Message::ToggleConsole
        ),
        item(
            "toggle-right",
            icon(icons::PANEL_RIGHT, 14.0).into(),
            app.sizes.right_open,
            Message::ToggleRight
        ),
    ]
    .spacing(6)
    .height(metric::FOOTER)
    .padding([0, 12])
    .align_y(Center)
    .into()
}

fn dialog(app: &Gallery) -> Element<'_, Message> {
    let name = text_field("dialog-name", app.name.edit())
        .id("dialog-name")
        .on_action(Message::Name)
        .on_submit(Message::CloseDialog);
    dialog_card("Duplicate environment", Message::CloseDialog)
        .body(form([form_row("Name", name)]))
        .button(
            plain("Cancel")
                .id("dialog-cancel")
                .on_press(Message::CloseDialog),
        )
        .button(
            primary("Duplicate")
                .id("dialog-ok")
                .on_press(Message::CloseDialog),
        )
        .width(380.0)
        .into()
}
