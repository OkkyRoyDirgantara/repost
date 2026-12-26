//! One page with the states of the single widgets.

use iced::widget::{Space, column, container, row};
use iced::{Element, Fill, Task, Theme};
use ui_kit::model::tabs::{TabId, Tabs};
use ui_kit::model::text::TextEdit;
use ui_kit::testkit::App;
use ui_kit::theme;
use ui_kit::widget::button::{Badge, checkbox, icon_button, link, pill, plain, primary, split};
use ui_kit::widget::field::{VarStatus, text_field, var_input};
use ui_kit::widget::label::{chip, label};
use ui_kit::widget::menu::{MenuItem, action, menu};
use ui_kit::widget::panel::panel;
use ui_kit::widget::popover::{popover, popup};
use ui_kit::widget::tabs::tab_strip;
use ui_kit::icon as icons;

pub struct Components {
    pub dark: bool,
    pub menu_open: bool,
    many: Tabs,
    few: Tabs,
    edits: Vec<(&'static str, TextEdit)>,
}

impl Components {
    pub fn new(dark: bool) -> Self {
        let open = |list: &[(&str, &str, bool)]| {
            let mut tabs = Tabs::default();
            let ids: Vec<TabId> =
                list.iter().map(|(title, method, preview)| tabs.open(title, title, Some(method), *preview)).collect();
            (tabs, ids)
        };
        let (mut few, ids) = open(&[
            ("Unsaved", "GET", false),
            ("Sending", "POST", false),
            ("A very long name that must end with dots", "PATCH", false),
            ("Preview", "DELETE", true),
        ]);
        few.set_dirty(ids[0], true);
        few.set_sending(ids[1], true);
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

        let mut selected = TextEdit::new("https://{{baseUrl}}/orders");
        selected.select(4..16);
        let edits = vec![
            ("found, path", TextEdit::new("{{baseUrl}}/orders/:orderId?x=:no")),
            ("missing, cycle", TextEdit::new("{{nope}}/{{loop}}/{{early}}")),
            ("selected", selected),
            ("line break, direction", TextEdit::new("a\nb\u{2028}c \u{202e}gpj.exe")),
        ];
        Self { dark, menu_open: true, many, few, edits }
    }

    fn resolve(name: &str) -> VarStatus {
        match name {
            "baseUrl" => VarStatus::Found,
            "loop" => VarStatus::Cycle,
            "early" => VarStatus::Unknown,
            _ => VarStatus::Missing,
        }
    }
}

impl App for Components {
    type Message = ();

    fn view(&self) -> Element<'_, ()> {
        let strip = |tabs| {
            tab_strip(tabs, |_| icons::INFO, |_| ()).after(icon_button(icons::PLUS, 16.0, true).on_press(()))
        };
        let buttons = row![
            primary("Primary").id("primary").on_press(()),
            primary("Disabled"),
            plain("Plain").id("plain").on_press(()),
            plain("Disabled"),
            link("Link").id("link").on_press(()),
            icon_button(icons::COPY, 14.0, false).id("icon").on_press(()),
            split("split", "Send", true, (), ()),
            split("split-2", "Save", false, (), ()),
            checkbox("on", true, ()),
            checkbox("off", false, ()),
        ]
        .spacing(14)
        .align_y(iced::Center);
        let pills = row![
            pill("Params", true, Badge::Dot).on_press(()),
            pill("Headers", false, Badge::Count("8".into())).on_press(()),
            pill("Body", false, Badge::None).on_press(()),
        ]
        .spacing(2);
        let methods = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "PROPFIND", "ВЗЯТЬ"];
        let chips = row(methods.iter().map(|m| chip(m, true, false))).spacing(8);
        let full = row(methods.iter().map(|m| chip(m, false, true))).spacing(8);
        let fields = column(self.edits.iter().map(|(name, edit)| {
            row![
                container(label(*name).muted()).width(150),
                var_input(name, edit, Self::resolve).url().id(*name).on_action(|_| ()),
            ]
            .align_y(iced::Center)
            .into()
        }))
        .push(
            row![
                container(label("secret").muted()).width(150),
                text_field("secret", &self.edits[0].1).id("secret").secure(true).on_action(|_| ()),
            ]
            .align_y(iced::Center),
        )
        .spacing(8);
        let entries = vec![
            action("Open", "", ()).checked(true),
            action("Duplicate", "⌘D", ()),
            action("Export…", "", ()),
            MenuItem::Separator,
            action("Delete", "⌫", ()).danger(),
        ];
        let anchor = plain("Menu").id("menu").on_press(());
        let left = panel(column![buttons, pills, chips, full, fields].spacing(18).padding(20));
        let right = panel(
            column![popover(anchor, self.menu_open.then(|| popup(menu(entries, ()), ()))), Space::new().height(Fill)].padding(20),
        );
        column![
            strip(&self.few),
            container(strip(&self.many)).width(760),
            row![left, container(right).width(280)].spacing(8),
        ]
        .spacing(8)
        .padding(12)
        .into()
    }

    fn update(&mut self, (): ()) -> Task<()> {
        Task::none()
    }

    fn theme(&self) -> Theme {
        if self.dark { theme::dark() } else { theme::light() }
    }
}
