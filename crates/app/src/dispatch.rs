//! From a command of the registry to the part that carries it out.
//!
//! The menu, the shortcuts, the palette and buttons all end here, one step after they were
//! asked for (`commands::run_later`). [`App::facts`] tells the registry what is true now;
//! a command whose facts do not hold never arrives.
//!
//! To carry out a new command: add its arm in [`App::run`]. If it needs a new fact, the
//! fact goes into `commands.rs` and is set in [`App::facts`].

use std::time::Instant;

use api_core::settings::{ResponsePosition, SidebarView};
use api_ui_kit::focus::{self, Move};
use api_ui_kit::widget::dropdown;
use api_ui_kit::widget::field::{EditCommand, edit_focused};
use api_ui_kit::widget::text_focus::text_has_focus;
use iced::Task;
use iced::advanced::widget::Id;

use crate::app::{self, App, Message, QuitMsg};
use crate::commands::{self, CommandId, Facts};
use crate::effect::{Effect, Step};
use crate::platform::QuitBy;
use crate::settings::Page;
use crate::{
    environments, page_request, palette, request_parts, sending, shell, sidebar, tabs, words,
};

impl App {
    /// What is true now, for the registry and the menu.
    pub fn facts(&self) -> Facts {
        let mut facts = Facts::NONE;
        // The edit commands are for a text field with the focus. The watcher in the view
        // tells when that changes, so the menu shows them as they are.
        facts.set(Facts::TEXT, self.text_focus);
        let active = self.tabs.active().filter(|_| !self.shell.home);
        facts.set(Facts::TAB, active.is_some());
        facts.set(
            Facts::REQUEST,
            active.is_some() && self.tabs.active_request().is_some(),
        );
        facts.set(
            Facts::SAVABLE,
            active.is_some_and(|tab| self.tabs.can_save(tab)),
        );
        facts.set(Facts::CLOSED_TAB, self.tabs.has_closed());
        let response = active.and_then(|tab| self.sending.response(tab));
        facts.set(
            Facts::SEARCHABLE,
            response.is_some_and(|response| response.has_text()),
        );
        facts.set(
            Facts::RESPONSE,
            response.is_some_and(|response| response.can_be_example()),
        );
        let request = active.and_then(|_| self.tabs.active_request());
        facts.set(
            Facts::EDITOR,
            request.is_some_and(page_request::State::can_beautify),
        );
        let modal = self.modal();
        facts.set(Facts::DIALOG, modal.is_some());
        // Under a dialog nobody would see what came back.
        let deletion = modal.is_none() && self.sidebar.last_deleted().is_some();
        facts.set(Facts::DELETION, deletion);
        facts.set(Facts::DELETED, self.sidebar.in_trash().is_some());
        facts
    }

    /// The name of the item that Undo would bring back.
    pub(crate) fn deleted_name(&self) -> Option<&str> {
        self.sidebar.last_deleted().map(|(_, name)| name)
    }

    /// What the entry Undo of the menu says while it takes back a deletion. `None`: it takes
    /// back text, or nothing, and has its usual title.
    pub fn undo_title(&self, facts: Facts) -> Option<String> {
        if facts.contains(Facts::TEXT) || !facts.contains(Facts::DELETION) {
            return None;
        }
        self.deleted_name().map(words::undo_delete)
    }

    /// The list in the open search box, as it is on the screen.
    pub fn palette_lines(&self) -> Vec<palette::Line> {
        self.palette.lines(self.facts(), self.deleted_name())
    }

    /// Carries out a command, if it may run now.
    pub(crate) fn run(&mut self, id: CommandId, now: Instant) -> Task<Message> {
        // The focus may have moved since the last message, for example back from the
        // palette into the field below it: ask now.
        let mut facts = self.facts();
        facts.set(Facts::TEXT, text_has_focus());
        if !commands::command(id).is_enabled(facts) {
            return Task::none();
        }
        // The field runs the command when it is drawn next, and iced draws only after a
        // message: the task has to send one.
        let edit = |command| edit_focused(command).map(|_| Message::Checked(Ok(())));
        // An editor and the text of a response are not fields: their own state is asked.
        let shown = self.tabs.active().filter(|_| !self.shell.home);
        let command = match id {
            CommandId::Undo if facts.contains(Facts::TEXT) => Some(EditCommand::Undo),
            CommandId::Redo => Some(EditCommand::Redo),
            CommandId::Cut => Some(EditCommand::Cut),
            CommandId::Copy => Some(EditCommand::Copy),
            CommandId::Paste => Some(EditCommand::Paste),
            CommandId::SelectAll => Some(EditCommand::SelectAll),
            _ => None,
        };
        if let Some(command) = command {
            if let Some(step) = self.trust.perform(command) {
                return self.apply(step, Message::Trust);
            }
            if let Some(step) = self.code.perform(command) {
                return self.apply(step, Message::Code);
            }
        }
        if let (Some(_), Some(command)) = (shown, command)
            && let Some(step) = self.tabs.perform(command)
        {
            return self.apply(step, |(tab, msg)| Message::Tab(tab, msg));
        }
        if let (Some(tab), Some(command)) = (shown, command)
            && let Some(step) = self.sending.perform(tab, command)
        {
            return self.apply(step, Message::Sending);
        }
        match id {
            // These are for the field with the focus, which may be in a menu.
            CommandId::Undo if facts.contains(Facts::TEXT) => return edit(EditCommand::Undo),
            CommandId::Redo => return edit(EditCommand::Redo),
            CommandId::Cut => return edit(EditCommand::Cut),
            CommandId::Copy => return edit(EditCommand::Copy),
            CommandId::Paste => return edit(EditCommand::Paste),
            CommandId::SelectAll => return edit(EditCommand::SelectAll),
            _ => {}
        }
        // A menu that stayed open would keep the keyboard. With the menu gone and the focus
        // back, the command starts as if there had been none.
        if let Some(back) = self.close_menus() {
            let back = back.map_or_else(Task::none, |id| focus::go(Move::To(id)).discard());
            return back.chain(Task::done(Message::Run(id)));
        }
        dropdown::close_all().chain(self.start(id, now))
    }

    /// Carries out a command that is for the window and not for a text field.
    pub(crate) fn start(&mut self, id: CommandId, now: Instant) -> Task<Message> {
        match id {
            CommandId::Settings => {
                let read = self.settings.show(&self.prefs, &self.store);
                read.map(Message::Settings)
            }
            CommandId::About => {
                let read = self.settings.show(&self.prefs, &self.store);
                self.settings.page = Page::About;
                read.map(Message::Settings)
            }
            CommandId::Quit => Task::done(Message::Quit(QuitMsg::Asked(QuitBy::Command))),
            CommandId::NewTab => {
                self.shell.home = false;
                let step = tabs::update(&mut self.tabs, tabs::Msg::New, &mut self.store, now);
                self.apply(step, Message::Tabs)
            }
            CommandId::NewCollection => {
                let view = SidebarView::Items;
                if !self.shell.sizes.sidebar_open || self.shell.sidebar_view != view {
                    self.shell.show_sidebar(view, now);
                }
                let step = sidebar::update(
                    &mut self.sidebar,
                    sidebar::Msg::NewCollection,
                    &self.store,
                    now,
                );
                self.apply(step, Message::Sidebar)
            }
            CommandId::NewEnvironment => {
                let msg = environments::Msg::New;
                self.effect(Effect::Environments(msg), now)
            }
            CommandId::Globals => self.open_globals(now),
            CommandId::SaveAsExample => match self.shown_tab() {
                Some(tab) => self.save_example(tab),
                None => Task::none(),
            },
            CommandId::RestoreLastDeleted => self.restore_last_deleted(now),
            CommandId::ShowEnvironments => {
                self.shell.open_sidebar(SidebarView::Environments, now);
                let saved = self.shell.save(self.store.handle()).map(Message::Shell);
                let focus = focus::go(Move::To(self.environments.first_focus())).discard();
                Task::batch([saved, focus])
            }
            CommandId::Save => {
                let step = self.tabs.save_active(&self.store);
                self.apply(step, Message::Tabs)
            }
            CommandId::SaveAs => {
                let step = self.tabs.save_as_active(&self.store);
                self.apply(step, Message::Tabs)
            }
            CommandId::SearchTabs => {
                let step = self.tabs.open_list(&self.store);
                self.apply(step, Message::Tabs)
            }
            CommandId::ReopenTab => {
                self.shell.home = false;
                let step = self.tabs.reopen_last(&mut self.store);
                self.apply(step, Message::Tabs)
            }
            CommandId::CloseTab => {
                let step = self.tabs.close_active(&mut self.store);
                self.apply(step, Message::Tabs)
            }
            CommandId::NextTab | CommandId::PreviousTab => {
                let forward = id == CommandId::NextTab;
                let step = self.tabs.step_to(forward, &mut self.store);
                self.apply(step, Message::Tabs)
            }
            // In a text field Undo is for the text, whatever was deleted, see `run`.
            CommandId::Undo => {
                let Some((item, _)) = self.sidebar.last_deleted() else {
                    return Task::none();
                };
                let restore = sidebar::Msg::Restore(item.clone());
                let step = sidebar::update(&mut self.sidebar, restore, &self.store, now);
                self.apply(step, Message::Sidebar)
            }
            CommandId::Search | CommandId::Palette => {
                let commands_only = id == CommandId::Palette;
                let step = self
                    .palette
                    .show(&self.store, commands_only, text_has_focus());
                self.apply(step, Message::Palette)
            }
            CommandId::Send => match self.tabs.active() {
                Some(tab) => self.apply(Step::effect(Effect::Send(tab)), Message::Tabs),
                None => Task::none(),
            },
            CommandId::Find => {
                let tab = self.tabs.active();
                let found = tab.and_then(|tab| Some((tab, self.sending.response_mut(tab)?)));
                match found {
                    Some((tab, response)) => response
                        .open_find()
                        .map(move |msg| Message::Sending(sending::Msg::Response(tab, msg))),
                    None => Task::none(),
                }
            }
            CommandId::Beautify => match self.tabs.active() {
                Some(tab) => {
                    let msg = app::to_parts(request_parts::Msg::Beautify);
                    Task::done(Message::Tab(tab, msg))
                }
                None => Task::none(),
            },
            CommandId::ResponseBottom | CommandId::ResponseRight => {
                let position = match id {
                    CommandId::ResponseBottom => ResponsePosition::Bottom,
                    _ => ResponsePosition::Right,
                };
                self.apply(
                    Step::effect(Effect::ResponsePosition(position)),
                    Message::Tabs,
                )
            }
            CommandId::FocusUrl => focus::go(Move::To(Id::from(page_request::URL))).discard(),
            CommandId::ToggleSidebar | CommandId::ToggleRight | CommandId::ToggleConsole => {
                let toggle = match id {
                    CommandId::ToggleSidebar => shell::Msg::ToggleSidebar,
                    CommandId::ToggleConsole => shell::Msg::ToggleConsole,
                    _ => shell::Msg::ToggleRight,
                };
                let step = shell::update(&mut self.shell, toggle, self.store.handle(), now);
                self.apply(step, Message::Shell)
            }
            CommandId::ShowItems => {
                // Never closes: the command opens the sidebar if needed and goes to its list.
                self.shell.open_sidebar(SidebarView::Items, now);
                let saved = self.shell.save(self.store.handle()).map(Message::Shell);
                let focus = focus::go(Move::To(self.sidebar.first_focus())).discard();
                Task::batch([saved, focus])
            }
            CommandId::ShowHistory => {
                self.shell.open_sidebar(SidebarView::History, now);
                let saved = self.shell.save(self.store.handle()).map(Message::Shell);
                let focus = match self.history.ask_focus() {
                    Some(id) => focus::go(Move::To(id)).discard(),
                    None => Task::none(),
                };
                Task::batch([saved, focus])
            }
            CommandId::Cookies => self.open_cookies(),
            CommandId::Export => self.open_export(None),
            CommandId::Import => {
                self.import.show();
                Task::none()
            }
            CommandId::NextArea => focus::go(Move::NextArea).discard(),
            CommandId::PreviousArea => focus::go(Move::PreviousArea).discard(),
            other => later(other),
        }
    }
}

/// Commands that nothing carries out yet. The registry does not offer a command of a later
/// milestone, so none arrives here before its part is built.
fn later(_: CommandId) -> Task<Message> {
    Task::none()
}
