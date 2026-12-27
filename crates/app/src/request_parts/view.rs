//! How the sections of a request look. Nothing here changes anything.

use iced::widget::{Column as Rows_, Row as Cells, responsive};
use iced::{Length, border, widget::container};

use api_ui_kit::layout::{column, outlined, row};
use api_ui_kit::theme::tokens;
use api_ui_kit::tokens::radius;

use super::*;
use crate::links;
use crate::variable_box::Fields;
use api_ui_kit::widget::markdown::markdown;

/// The row of tabs and the open section. `doc` is the document as it is on the page.
pub fn view<'a>(state: &'a State, doc: &'a Item, fields: &Fields<'a>) -> Element<'a, Msg> {
    let tab = fields.tab;
    let content = match state.section {
        Section::Docs => docs(state, fields, doc),
        Section::Params => params(state, fields),
        Section::Authorization => authorization(state, doc, fields),
        Section::Headers => headers(state, doc, fields),
        Section::Body => body(state, doc, fields),
        Section::Scripts => {
            script_editor::view(&state.scripts, doc, fields.scripts).map(Msg::Script)
        }
        Section::Settings => settings(state, doc, tab),
    };
    column![tabs(state, doc), content].height(Fill).into()
}

fn tabs<'a>(state: &'a State, doc: &Item) -> Element<'a, Msg> {
    let dot = |on: bool| if on { Badge::Dot } else { Badge::None };
    let filled = |part: Rows| !doc.rows(part).is_empty();
    let set = SETTINGS
        .iter()
        .any(|setting| doc.behavior(setting.key).is_some());
    let own = state.tables[at(Rows::Headers)].rows();
    let count = match state.preview.headers.len() {
        0 => own.iter().filter(|row| row.enabled).count(),
        n => n,
    };
    let items = state.sections.iter().map(|section| match section {
        Section::Docs => {
            let has = doc.description().is_some_and(|text| !text.is_empty());
            PillTab::new("Docs").badge(dot(has))
        }
        Section::Params => {
            PillTab::new("Params").badge(dot(filled(Rows::Query) || filled(Rows::Path)))
        }
        Section::Authorization => {
            PillTab::new("Authorization").badge(dot(matches!(doc.auth_kind(), AuthKind::Of(_))))
        }
        Section::Headers => PillTab::new("Headers").badge(match count {
            0 => Badge::None,
            n => Badge::Count(n.to_string()),
        }),
        Section::Body => PillTab::new("Body").badge(dot(has_body(doc))),
        Section::Scripts => PillTab::new("Scripts").badge(dot(script_editor::has_any(doc))),
        Section::Settings => PillTab::new("Settings").badge(dot(set)),
    });
    let active = state
        .sections
        .iter()
        .position(|s| *s == state.section)
        .unwrap_or(0);
    let tabs = pill_tabs(TABS, items.collect(), active, Msg::Section);
    let cookies = link("Cookies").id(COOKIES).on_press(Msg::Cookies);
    boxed(
        row![boxed(tabs).width(Fill), cookies]
            .spacing(8)
            .align_y(Center),
    )
    .padding(Padding::ZERO.left(8).right(12))
    .height(40)
    .width(Fill)
    .align_y(Center)
    .into()
}

/// Content that can be longer than the panel.
fn scrolled<'a>(section: Section, content: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    let content = boxed(content)
        .padding(Padding::new(16.0).top(2).right(20))
        .width(Fill);
    scroll(BODY, content)
        .on_scroll(move |viewport| Msg::Scrolled(section, scroll_offset(viewport)))
        .height(Fill)
        .into()
}

/// An editor over the whole rest of the section.
fn editor<'a>(state: &'a State, fields: &Fields<'a>, slot: Slot) -> Element<'a, Msg> {
    let Some(editor) = state.editors.get(&slot) else {
        return label("").into();
    };
    let content = editor.view().map(move |msg| Msg::Editor(slot, msg));
    let content = fields.dress_editor(editor, content, Msg::Variable);
    boxed(
        // Far enough from the border that the round corners stay free.
        outlined(boxed(content).padding(3).clip(true), radius::CONTROL)
            .width(Fill)
            .height(Fill),
    )
    .padding(Padding::new(16.0).top(2).right(12))
    .width(Fill)
    .height(Fill)
    .into()
}

fn title<'a>(text: &'a str) -> Element<'a, Msg> {
    label(text).font(font::UI_SEMIBOLD).into()
}

/// The line above a table: its name, what is special, and the way to its text form.
fn table_head<'a>(
    state: &State,
    name: &'a str,
    part: Rows,
    more: Option<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    let open = state.bulk.as_ref().is_some_and(|bulk| bulk.part == part);
    let (text, to) = if open {
        ("Key-Value Edit", None)
    } else {
        ("Bulk Edit", Some(part))
    };
    row![title(name)]
        .push(more)
        .push(spring())
        .push(link(text).id(BULK).on_press(Msg::Bulk(to)))
        .spacing(12)
        .height(34)
        .align_y(Center)
        .into()
}

fn table<'a>(state: &'a State, fields: &Fields<'a>, part: Rows) -> Element<'a, Msg> {
    let table = &state.tables[at(part)].view;
    let owner = owner(fields.tab, part);
    let view = kv_table(owner, table, fields.judge(), move |action| {
        Msg::Table(part, Hidden(action))
    });
    let view = fields.dress_table(view, owner, table, |_| false, Msg::Variable);
    let view: Element<'a, Msg> = if part == Rows::FormData {
        view.files(kind_of_row, files_of_row).into()
    } else {
        view.into()
    };
    outlined_table(view)
}

fn outlined_table<'a>(content: Element<'a, Msg>) -> Element<'a, Msg> {
    container(content).width(Fill).into()
}

/// The choice at the end of a key: a text or files.
fn kind_of_row<'a>(row: &'a api_ui_kit::model::kv::Row) -> Element<'a, Msg> {
    let id = row.id;
    let is_file = row.files.is_some();
    let set = |files| Msg::Table(Rows::FormData, Hidden(KvAction::SetFiles(id, files)));
    let button = pressable(
        row![
            label(if is_file { "File" } else { "Text" })
                .size(size::SMALL)
                .muted(),
            icon(icons::CHEVRON_DOWN, 10.0).muted()
        ]
        .spacing(3)
        .align_y(Center),
    )
    .id(Id::from(format!("page-kind-{id}")))
    .height(22)
    .padding([0, 6]);
    let items = vec![
        action("Text", "", set(None)).checked(!is_file),
        action("File", "", set(Some(row.files.clone().unwrap_or_default()))).checked(is_file),
    ];
    boxed(dropdown(button, items).menu_width(120.0))
        .padding(Padding::ZERO.right(4))
        .into()
}

fn files_of_row<'a>(row: &'a api_ui_kit::model::kv::Row, files: &'a [String]) -> Element<'a, Msg> {
    let to = FileFor::Row(row.id);
    let choose = |text| link(text).on_press(Msg::ChooseFile(to));
    let content: Element<'a, Msg> = if files.is_empty() {
        choose("Choose file").into()
    } else {
        let names: Vec<&str> = files.iter().map(|path| file_name(path)).collect();
        let name = boxed(label(names.join(", ")).font(font::CODE))
            .width(Fill)
            .clip(true);
        let clear = icon_button(icons::X, 12.0, false).on_press(Msg::NoFile(to));
        row![
            tooltip(name, files.join("\n")),
            choose("Change"),
            tooltip(clear, "Remove file")
        ]
        .spacing(6)
        .align_y(Center)
        .into()
    };
    boxed(content)
        .padding([0, 6])
        .height(metric::TABLE_ROW - 1.0)
        .width(Fill)
        .align_y(Center)
        .into()
}

fn file_name(path: &str) -> &str {
    path.rsplit(std::path::is_separator)
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
}

/// A table that is open as text, or `None` while no table of `parts` is.
fn bulk_view<'a>(
    state: &'a State,
    fields: &Fields<'a>,
    parts: &[Rows],
    name: &'a str,
) -> Option<Element<'a, Msg>> {
    let bulk = state
        .bulk
        .as_ref()
        .filter(|bulk| parts.contains(&bulk.part))?;
    let head =
        boxed(table_head(state, name, bulk.part, None)).padding(Padding::ZERO.left(16).right(20));
    let files = state.tables[at(bulk.part)].rows();
    let files = files.iter().filter(|row| row.files.is_some()).count();
    let mut content = column![head];
    if files > 0 {
        let text = match files {
            1 => "1 row with files is not shown here. It stays as it is.".to_owned(),
            n => format!("{n} rows with files are not shown here. They stay as they are."),
        };
        content = content.push(
            boxed(label(text).size(size::SMALL).muted()).padding(Padding::ZERO.left(16).bottom(6)),
        );
    }
    Some(
        content
            .push(editor(state, fields, Slot::Bulk))
            .height(Fill)
            .into(),
    )
}

fn docs<'a>(state: &'a State, fields: &Fields<'a>, doc: &Item) -> Element<'a, Msg> {
    let is_read = state.docs.is_some();
    let hint = if is_read {
        ""
    } else {
        "Describe this request. The text is Markdown."
    };
    let has_text = doc
        .description()
        .is_some_and(|text| !text.trim().is_empty());
    let other = (is_read || has_text).then(|| {
        link(if is_read { "Edit" } else { "Preview" })
            .id(EDIT_DOCS)
            .on_press(Msg::EditDocs(is_read))
    });
    let head = row![label(hint).size(size::SMALL).muted().fill()]
        .push(other)
        .height(24)
        .align_y(Center);
    let content = match &state.docs {
        Some(text) => {
            let t = if state.dark { &DARK } else { &LIGHT };
            let text = markdown(text, t, links::is_web, |url| Msg::Web(Hidden(url)));
            scrolled(Section::Docs, boxed(text).max_width(720))
        }
        None => editor(state, fields, Slot::Docs),
    };
    column![
        boxed(head).padding(Padding::ZERO.left(16).right(20).bottom(6)),
        content
    ]
    .height(Fill)
    .into()
}

fn params<'a>(state: &'a State, fields: &Fields<'a>) -> Element<'a, Msg> {
    if let Some(bulk) = bulk_view(state, fields, &[Rows::Query], "Query Params") {
        return bulk;
    }
    let mut content = column![
        table_head(state, "Query Params", Rows::Query, None),
        table(state, fields, Rows::Query)
    ];
    if !state.tables[at(Rows::Path)].view.rows().is_empty() {
        content = content
            .push(boxed(title("Path Variables")).height(40).align_y(Center))
            .push(table(state, fields, Rows::Path));
    }
    scrolled(Section::Params, content)
}

// ---- headers ----

/// The headers that come by themselves, those that are left out included.
fn automatic<'a>(state: &'a State, doc: &'a Item) -> Vec<(String, &'a str, HeaderSource, bool)> {
    let headers = state.preview.headers.iter();
    let mut list: Vec<_> = headers
        .filter(|header| header.source != HeaderSource::User)
        .map(|header| {
            (
                header.name.clone(),
                header.value.as_str(),
                header.source,
                true,
            )
        })
        .collect();
    let off = doc.behavior(OFF).and_then(Value::as_object);
    for (name, on) in off.into_iter().flat_map(Object::iter) {
        let name = name.to_string_lossy();
        let listed = list
            .iter()
            .any(|(other, ..)| other.eq_ignore_ascii_case(&name));
        if on.as_bool() == Some(true) && !listed {
            list.push((usual_case(&name), "", HeaderSource::Automatic, false));
        }
    }
    list
}

/// `user-agent` as `User-Agent`: the document keeps such names in small letters.
fn usual_case(name: &str) -> String {
    let mut starts = true;
    name.chars()
        .map(|c| {
            let shown = if starts { c.to_ascii_uppercase() } else { c };
            starts = c == '-';
            shown
        })
        .collect()
}

fn headers<'a>(state: &'a State, doc: &'a Item, fields: &Fields<'a>) -> Element<'a, Msg> {
    if let Some(bulk) = bulk_view(state, fields, &[Rows::Headers], "Headers") {
        return bulk;
    }
    let list = automatic(state, doc);
    let text = match (state.show_auto, list.len()) {
        (true, _) => "Hide auto-generated headers".to_owned(),
        (false, n) => format!("{n} hidden"),
    };
    let eye = if state.show_auto {
        icons::EYE_OFF
    } else {
        icons::EYE
    };
    let toggle = pressable(
        row![
            icon(eye, 13.0).muted(),
            label(text).size(size::SMALL).muted()
        ]
        .spacing(6)
        .align_y(Center),
    )
    .id(AUTO_HEADERS)
    .height(24)
    .padding([0, 8])
    .on_press(Msg::HideAuto(state.show_auto));
    let mut content = column![table_head(
        state,
        "Headers",
        Rows::Headers,
        state.is_sent().then(|| toggle.into())
    )];
    if state.show_auto {
        content = content.push(auto_table(list, state.preview.problem.as_deref()));
    }
    scrolled(
        Section::Headers,
        content.push(table(state, fields, Rows::Headers)),
    )
}

fn auto_table<'a>(
    list: Vec<(String, &'a str, HeaderSource, bool)>,
    problem: Option<&'a str>,
) -> Element<'a, Msg> {
    let mut rows = Rows_::new();
    if let Some(problem) = problem {
        rows = rows.push(boxed(label(problem).size(size::SMALL).muted()).padding([8, 12]));
    }
    for (name, value, source, on) in list {
        // A header of a login or of the cookie jar goes away where it comes from.
        let locked = source == HeaderSource::Auth || name.eq_ignore_ascii_case("cookie");
        let check: Element<'a, Msg> = if locked {
            icon(icons::LOCK, 12.0).muted().into()
        } else {
            let message = Msg::AutoHeader(Hidden(name.clone()), !on);
            checkbox(
                Id::from(format!("page-auto-{}", name.to_lowercase())),
                on,
                message,
            )
        };
        let from: Element<'a, Msg> = match source {
            HeaderSource::Auth => link("From Authorization").on_press(Msg::Section(2)).into(),
            _ if name.eq_ignore_ascii_case("cookie") => label("From the cookie jar")
                .size(size::SMALL)
                .muted()
                .into(),
            _ if !on => label("Left out").size(size::SMALL).muted().into(),
            _ => label("Automatic").size(size::SMALL).muted().into(),
        };
        let cell = |content: Element<'a, Msg>, part: u16| {
            boxed(content)
                .padding([0, 11])
                .clip(true)
                .width(Length::FillPortion(part))
        };
        rows = rows.push(
            row![
                boxed(check).center_x(40),
                cell(label(name).font(font::CODE).muted().into(), 26),
                cell(label(value).font(font::CODE).muted().into(), 30),
                cell(from, 40)
            ]
            .height(metric::TABLE_ROW - 4.0)
            .align_y(Center),
        );
    }
    let filled = container(rows).width(Fill).style(|theme| container::Style {
        background: Some(tokens(theme).surface.into()),
        border: border::rounded(radius::CONTROL),
        ..container::Style::default()
    });
    boxed(filled).padding(Padding::ZERO.bottom(8)).into()
}

fn authorization<'a>(state: &'a State, doc: &'a Item, fields: &Fields<'a>) -> Element<'a, Msg> {
    let around = auth_form::Around {
        of: auth_form::Of::Request,
        inherited: state.preview.auth.as_ref(),
        closed: Some(&state.preview.closed),
        fields,
    };
    let form = auth_form::view(&state.auth, doc, &around).map(Msg::Auth);
    scrolled(
        Section::Authorization,
        boxed(form).padding(Padding::ZERO.top(8)),
    )
}

// ---- body ----

/// All kinds of a body next to each other are this wide.
const MODES_WIDTH: f32 = 600.0;
/// The list has room for "x-www-form-urlencoded".
const MODE_WIDTH: f32 = 204.0;

/// The kinds of a body: side by side, or as one list where they have no room.
fn body_modes<'a>(mode: BodyMode, is_wide: bool) -> Element<'a, Msg> {
    let selected = BodyMode::ALL.iter().position(|other| *other == mode);
    if !is_wide {
        let names = BodyMode::ALL.map(mode_name);
        let choose = |index: usize| Msg::BodyMode(BodyMode::ALL[index]);
        let list = select(MODE, &names, selected, choose);
        return boxed(boxed(list).width(MODE_WIDTH))
            .center_y(Fill)
            .padding(Padding::ZERO.left(4))
            .into();
    }
    let choices = BodyMode::ALL.iter().enumerate().map(|(index, other)| {
        radio(
            Id::from(format!("page-mode-{index}")),
            *other == mode,
            mode_name(*other),
            Some(Msg::BodyMode(*other)),
        )
    });
    let choices = Cells::from_iter(choices).spacing(16).padding(4);
    let choices = api_ui_kit::focus::group(choices).selected(selected);
    boxed(choices).center_y(Fill).into()
}

fn body<'a>(state: &'a State, doc: &'a Item, fields: &Fields<'a>) -> Element<'a, Msg> {
    let mode = doc.body_mode();
    let choices = responsive(move |room| body_modes(mode, room.width >= MODES_WIDTH)).height(36);
    let mut head = row![choices]
        .spacing(12)
        .height(36)
        .padding(Padding::ZERO.left(12).right(20))
        .align_y(Center);
    if mode == BodyMode::Raw {
        let names = LANGUAGES.map(|(_, name, _)| name);
        head = head.push(
            boxed(select(
                LANGUAGE,
                &names,
                Some(language_index(doc)),
                Msg::Language,
            ))
            .width(120),
        );
    }
    let raw = LANGUAGES[language_index(doc)].0;
    let beautify = || link("Beautify").id(BEAUTIFY).on_press(Msg::Beautify);
    if mode == BodyMode::Raw && has_format(raw) {
        head = head.push(beautify());
    }
    let mut content = column![head].height(Fill);
    let strip = |banner: Element<'a, Msg>| {
        boxed(banner).padding(Padding::ZERO.left(16).right(12).bottom(8))
    };
    if state.body_is_left(doc) {
        let send = plain("Send body anyway").on_press(Msg::SendBody);
        let note = banner(BannerKind::Warning, "This method sends no body").action(send);
        content = content.push(strip(note.into()));
    }
    if let Some(problem) = &state.problem {
        let note = banner(BannerKind::Danger, "The text can't be formatted").detail(problem);
        content = content.push(strip(note.into()));
    }
    let part = match mode {
        BodyMode::None => {
            let note = label("This request has no body").muted();
            return content.push(boxed(note).center(Fill)).into();
        }
        BodyMode::Raw => return content.push(editor(state, fields, Slot::Raw)).into(),
        BodyMode::GraphQl => {
            let half = |name: &'a str, slot| {
                let name = label(name)
                    .size(size::SMALL)
                    .font(font::UI_SEMIBOLD)
                    .muted();
                let format = (slot == Slot::Variables).then(beautify);
                column![
                    row![name, spring()]
                        .push(format)
                        .height(28)
                        .align_y(Center)
                        .padding(Padding::ZERO.left(16).right(12)),
                    editor(state, fields, slot)
                ]
                .width(Length::FillPortion(1))
            };
            let halves = row![
                half("Query", Slot::Query),
                half("Variables", Slot::Variables)
            ];
            return content.push(halves.height(Fill)).into();
        }
        BodyMode::Binary => return content.push(binary(doc)).into(),
        BodyMode::FormData => Rows::FormData,
        BodyMode::UrlEncoded => Rows::UrlEncoded,
    };
    if let Some(bulk) = bulk_view(state, fields, &[part], mode_name(mode)) {
        return content.push(bulk).into();
    }
    content
        .push(scrolled(
            Section::Body,
            column![
                table_head(state, mode_name(mode), part, None),
                table(state, fields, part)
            ],
        ))
        .into()
}

fn binary(doc: &Item) -> Element<'_, Msg> {
    let choose = |text| {
        plain(text)
            .id(CHOOSE_FILE)
            .on_press(Msg::ChooseFile(FileFor::Body))
    };
    let content: Element<'_, Msg> = match doc.body_file() {
        None => row![choose("Choose file"), label("No file chosen").muted()]
            .spacing(12)
            .align_y(Center)
            .into(),
        Some(path) => {
            let clear = icon_button(icons::X, 13.0, false).on_press(Msg::NoFile(FileFor::Body));
            row![
                choose("Change"),
                icon(icons::FILE, 14.0).muted(),
                tooltip(label(file_name(&path).to_owned()).font(font::CODE), path),
                tooltip(clear, "Remove file")
            ]
            .spacing(10)
            .align_y(Center)
            .into()
        }
    };
    boxed(content).padding([8, 16]).into()
}

// ---- settings ----

/// Less room than this puts where a setting comes from below its name: beside it, the name
/// would be cut off.
const SETTINGS_WIDTH: f32 = 640.0;

fn settings<'a>(state: &'a State, doc: &'a Item, tab: TabId) -> Element<'a, Msg> {
    responsive(move |room| setting_rows(state, doc, tab, room.width >= SETTINGS_WIDTH)).into()
}

fn setting_rows<'a>(
    state: &'a State,
    doc: &'a Item,
    tab: TabId,
    is_wide: bool,
) -> Element<'a, Msg> {
    let mut rows = column![];
    for (index, setting) in SETTINGS.iter().enumerate() {
        if index > 0 {
            rows = rows.push(line(false));
        }
        let (value, source) = state.effective(doc, setting);
        let id = Id::from(setting.key);
        let key = setting.key;
        let control: Element<'a, Msg> = match &setting.kind {
            SettingKind::Flag { inverted, .. } => {
                let on = (value.as_bool() == Some(true)) != *inverted;
                let to = Value::Bool(on == *inverted);
                api_ui_kit::widget::button::toggle(id, on, Some(Msg::Setting(key, Hidden(to))))
            }
            SettingKind::Version => {
                const VALUES: [&str; 3] = ["auto", "http1", "http2"];
                let now = VALUES.iter().position(|v| value.as_str() == Some(v));
                let names = ["Auto", "HTTP/1.1", "HTTP/2"];
                let choice = select(id, &names, now, |index| {
                    Msg::Setting(key, Hidden(Value::string(VALUES[index])))
                });
                boxed(choice).width(130).into()
            }
            SettingKind::Count => text_field((tab.0, key), state.redirects.edit())
                .id(id)
                .width(90)
                .on_action(|action| Msg::Redirects(Hidden(action)))
                .into(),
        };
        let shown = match (&setting.kind, &source) {
            // The field is empty while another place decides: the value stands here.
            (SettingKind::Count, Source::App | Source::Parent(_)) => {
                format!("{} · ", plain_text(Some(&value)))
            }
            _ => String::new(),
        };
        let from: Element<'a, Msg> = match source {
            Source::Request => row![
                label("Set in this request").size(size::SMALL),
                link("Reset").on_press(Msg::Reset(key))
            ]
            .spacing(8)
            .align_y(Center)
            .into(),
            Source::Parent(parent) => label(format!("{shown}From {parent}"))
                .size(size::SMALL)
                .muted()
                .into(),
            Source::Default => label("Default").size(size::SMALL).muted().into(),
            Source::App => label(format!("{shown}From app settings"))
                .size(size::SMALL)
                .muted()
                .into(),
        };
        let mut names = column![label(setting.name).font(font::UI_MEDIUM)].spacing(3);
        if !setting.detail.is_empty() {
            names = names.push(label(setting.detail).size(size::SMALL).muted());
        }
        let cells = if is_wide {
            row![boxed(names).width(Fill).clip(true), boxed(from).width(190)]
        } else {
            row![boxed(names.push(from)).width(Fill).clip(true)]
        };
        rows = rows.push(
            cells
                .push(boxed(control).width(140))
                .spacing(16)
                .padding([10, 0])
                .align_y(Center),
        );
    }
    scrolled(Section::Settings, rows)
}
