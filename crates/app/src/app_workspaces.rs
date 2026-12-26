//! The change from one workspace to another.
//!
//! 1. Requests that are being sent stop; the user is asked first.
//! 2. Everything that is not stored yet goes to the store. If that fails, nothing changes.
//! 3. The store makes the other workspace the active one and reads it, in one command.
//! 4. [`App::enter`] builds the app anew from that, as at a start, and takes over only what
//!    belongs to the window. So a part that is added later starts empty by itself.
//!
//! Answers that were still on their way belong to the workspace before. Every task therefore
//! carries the number of the stay in which it began, and [`Message::Of`] is dropped when that
//! stay is over, except for what belongs to the window.

use std::sync::Arc;
use std::time::Instant;

use api_store::Startup;
use iced::Task;

use crate::app::{App, Message};
use crate::dialogs::Dialog;
use crate::effect::Effect;
use crate::private::Hidden;
use crate::startup::Boot;
use crate::workspaces::{Going, Msg, Stage};
use crate::{store, toasts, words};

/// How often the store is asked again to write what came in while it wrote.
const MOST_FLUSHES: u8 = 5;

impl Message {
    /// Whether an answer still counts after the change to another workspace.
    fn outlives_workspace(&self) -> bool {
        matches!(
            self,
            Self::Window(_)
                | Self::Quit(_)
                | Self::Theme(_)
                | Self::Shell(_)
                | Self::Settings(_)
                | Self::SettingsRead(_)
                | Self::Banner(_)
                | Self::Browser(_)
                | Self::Checked(_)
                | Self::Workspaces(_)
        )
    }
}

impl App {
    /// Marks everything that comes out of a task with the stay in which it began.
    pub(crate) fn of_now(&self, task: Task<Message>) -> Task<Message> {
        let stay = self.stay;
        task.map(move |message| match message {
            Message::Of(..) => message,
            message => Message::Of(stay, Box::new(message)),
        })
    }

    /// The message inside, unless it belongs to a workspace that was left.
    pub(crate) fn still_counts(&self, message: Message) -> Option<Message> {
        match message {
            Message::Of(stay, message) => {
                (stay == self.stay || message.outlives_workspace()).then_some(*message)
            }
            message => Some(message),
        }
    }

    pub(crate) fn at_workspaces(&mut self, msg: Msg, now: Instant) -> Task<Message> {
        match msg {
            Msg::Open(id) => self.open_workspace(id, now),
            Msg::StopAndOpen(id) => {
                self.go_to_workspace(id, false);
                Task::none()
            }
            Msg::New => {
                self.workspaces.ask_name(None);
                Task::none()
            }
            Msg::Rename => {
                let id = self.store.workspace().to_owned();
                self.workspaces.ask_name(Some(id));
                Task::none()
            }
            Msg::Delete => {
                let id = self.store.workspace().to_owned();
                let size = self.store.handle().workspace_size(&*id);
                store::ask(size, move |answer| {
                    Message::Workspaces(Msg::Sized(id, answer))
                })
            }
            Msg::Sized(id, Ok(size)) => {
                let Some(name) = self.workspaces.name(&id) else {
                    return Task::none();
                };
                let name = Hidden(name.to_owned());
                self.effect(
                    Effect::Dialog(Dialog::DeleteWorkspace { id, name, size }),
                    now,
                )
            }
            Msg::DeleteConfirmed(id) => {
                // Only the one on the screen can be deleted, and it has to be left first.
                let next = self.workspaces.next_to(&id).map(str::to_owned);
                if let Some(next) = next.filter(|_| id == self.store.workspace()) {
                    self.go_to_workspace(next, true);
                }
                Task::none()
            }
            Msg::Deleted(name, Ok(())) => {
                let text = format!("Workspace \"{}\" deleted", words::name(&name));
                self.effect(Effect::Toast(toasts::New::info(text)), now)
            }
            Msg::Name(action) => {
                if let Some(form) = &mut self.workspaces.form {
                    form.typed(&action, now);
                }
                Task::none()
            }
            Msg::Save => {
                let Some(form) = &mut self.workspaces.form else {
                    return Task::none();
                };
                let Some(name) = form.ready().map(str::to_owned) else {
                    return Task::none();
                };
                form.busy = true;
                let store = self.store.handle();
                match &form.id {
                    Some(id) => store::ask(store.rename_workspace(&**id, name), |answer| {
                        Message::Workspaces(Msg::Renamed(answer))
                    }),
                    None => store::ask(store.create_workspace(name), |answer| {
                        Message::Workspaces(Msg::Made(answer))
                    }),
                }
            }
            Msg::Cancel => {
                self.workspaces.form = None;
                Task::none()
            }
            Msg::Made(Ok(id)) => {
                self.workspaces.form = None;
                self.open_workspace(id, now)
            }
            Msg::Renamed(Ok(())) => {
                self.workspaces.form = None;
                Task::none()
            }
            Msg::Made(Err(error)) | Msg::Renamed(Err(error)) => {
                if let Some(form) = &mut self.workspaces.form {
                    form.busy = false;
                }
                self.effect(Effect::Failed(error), now)
            }
            Msg::Flushed(written) => self.left_workspace(written, now),
            Msg::Read(Ok(startup)) => self.enter(*startup.into_inner()),
            Msg::Read(Err(error)) => {
                self.workspaces.going = None;
                self.effect(Effect::Failed(error), now)
            }
            Msg::Listed(Ok(all)) => {
                self.workspaces.set(all.into_inner());
                Task::none()
            }
            Msg::Sized(_, Err(error)) | Msg::Deleted(_, Err(error)) | Msg::Listed(Err(error)) => {
                self.effect(Effect::Failed(error), now)
            }
        }
    }

    pub(crate) fn list_workspaces(&self) -> Task<Message> {
        store::ask(self.store.handle().workspaces(), |answer| {
            Message::Workspaces(Msg::Listed(answer.map(Hidden)))
        })
    }

    fn open_workspace(&mut self, id: String, now: Instant) -> Task<Message> {
        if id == self.store.workspace() || self.workspaces.going.is_some() {
            return Task::none();
        }
        if !self.sending.is_busy() {
            self.go_to_workspace(id, false);
            return Task::none();
        }
        // One that was made just now is not in the list yet.
        let name = self.workspaces.name(&id);
        let name = name.map(|name| Hidden(name.to_owned()));
        self.effect(Effect::Dialog(Dialog::SwitchWorkspace { id, name }), now)
    }

    fn go_to_workspace(&mut self, id: String, deletes: bool) {
        if self.workspaces.going.is_some() {
            return;
        }
        self.sending.cancel_all();
        self.workspaces.going = Some(Going {
            to: id,
            stage: Stage::Stopping,
            flushes: 0,
            deletes,
        });
    }

    /// Runs after every message: goes on once the last request has ended.
    pub(crate) fn go_on_to_workspace(&mut self) -> Task<Message> {
        match &mut self.workspaces.going {
            Some(going) if going.stage == Stage::Stopping && !self.sending.is_busy() => {
                going.stage = Stage::Flushing;
            }
            _ => return Task::none(),
        }
        let step = self.sidebar.finish_typing(&self.store);
        let typed = self.apply(step, Message::Sidebar);
        let typed = Task::batch([typed, self.finish_environment_name()]);
        let layout = self.shell.save(self.store.handle()).map(Message::Shell);
        Task::batch([typed, layout, self.flush_for_workspace()])
    }

    fn flush_for_workspace(&mut self) -> Task<Message> {
        let variables = self.flush_variables();
        let flushed = store::ask(self.store.flush(), |answer| {
            Message::Workspaces(Msg::Flushed(answer.is_ok()))
        });
        Task::batch([variables, flushed])
    }

    /// The store has answered to "write everything".
    fn left_workspace(&mut self, written: bool, now: Instant) -> Task<Message> {
        let more =
            self.store.needs_flush() || self.tabs.is_handing_over() || self.variables.has_waiting();
        let Some(going) = &mut self.workspaces.going else {
            return Task::none();
        };
        if written && more && going.flushes < MOST_FLUSHES {
            going.flushes += 1;
            return self.flush_for_workspace();
        }
        if !written || self.tabs.has_unsent() || self.variables.has_waiting() {
            self.workspaces.going = None;
            let text = "Changes can't be saved right now, so this workspace stays open";
            return self.effect(Effect::Toast(toasts::New::danger(text)), now);
        }
        going.stage = Stage::Reading;
        let read = self.store.handle().open_workspace(&*going.to);
        store::ask(read, |answer| {
            Message::Workspaces(Msg::Read(answer.map(|startup| Hidden(Box::new(startup)))))
        })
    }

    /// The other workspace takes over the window.
    fn enter(&mut self, startup: Startup) -> Task<Message> {
        // Send was pressed while the store was reading.
        if self.sending.is_busy()
            && let Some(going) = &mut self.workspaces.going
        {
            self.sending.cancel_all();
            going.stage = Stage::Stopping;
            return Task::none();
        }
        let Some(going) = self.workspaces.going.take() else {
            return Task::none();
        };
        let left = self.store.workspace().to_owned();
        let left_name = self.workspaces.name(&left).unwrap_or_default().to_owned();
        // Typed since the last flush: the store keeps it for the tab, whichever is shown.
        let typed = self.flush_variables();
        let typed = self.of_now(typed);

        let boot = Boot {
            startup: Arc::new(startup),
            first_tab: self.tabs.strip().next_number(),
            ..self.boot().clone()
        };
        let before = std::mem::replace(self, Self::new(boot));
        self.take_window_of(before);
        let session = self.start_session();
        // As at a start. A test has no window and does without the certificates of the system.
        let warm = match self.has_window() {
            true => self.sending.warm_up().map(Message::Sending),
            false => Task::none(),
        };
        let gone = match going.deletes {
            true => {
                let deleted = self.store.handle().delete_workspace(left);
                store::ask(deleted, move |answer| {
                    Message::Workspaces(Msg::Deleted(Hidden(left_name), answer))
                })
            }
            false => Task::none(),
        };
        Task::batch([typed, session, warm, gone])
    }
}
