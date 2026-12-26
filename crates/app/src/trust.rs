//! The dialog "Review scripts": what the scripts of an imported collection or folder do, before
//! the user lets them run (architecture section 7.4, ui-spec section 9).
//!
//! It is always about the topmost collection or folder on the path that is not trusted, because
//! that is what keeps the scripts off. The store finds it and lists every script in it.

use std::path::PathBuf;
use std::time::Instant;

use api_core::error::AppError;
use api_editor::text::{Body, BodyFormat, Source, ViewOptions};
use api_editor::viewer::{Viewer, ViewerEvent, ViewerMessage};
use api_store::{ItemId, ScriptList, ScriptWhen, StoredScript};
use api_ui_kit::focus::Move;
use api_ui_kit::font;
use api_ui_kit::layout::{Element, Fill, boxed, column, outlined, row};
use api_ui_kit::model::nav::{NavKey, step};
use api_ui_kit::tokens::{radius, size};
use api_ui_kit::widget::button::{primary, secondary};
use api_ui_kit::widget::dialog::{aside, dialog};
use api_ui_kit::widget::field::EditCommand;
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::rows::{ListState, RowClick, RowStatus, virtual_rows};
use iced::advanced::widget::Id;
use iced::{Task, Theme};

use crate::effect::{Effect, Step};
use crate::import_read::count;
use crate::private::Hidden;
use crate::store::{self, Bridge};
use crate::toasts::New;
use crate::words;

pub const LIST: &str = "trust-list";
pub const TRUST: &str = "trust-confirm";
/// "Keep scripts off", or "Done" while they are on.
pub const KEEP: &str = "trust-keep";
/// "Turn scripts off", while they are on.
pub const TURN_OFF: &str = "trust-turn-off";

const WIDTH: f32 = 760.0;
const HEIGHT: f32 = 340.0;
const LIST_WIDTH: f32 = 250.0;
const ROW: f32 = 46.0;

enum Stage {
    Reading,
    Failed(String),
    Ready(ScriptList),
}

pub struct State {
    pub open: bool,
    item: Option<ItemId>,
    stage: Stage,
    list: ListState,
    selected: usize,
    viewer: Option<Viewer>,
    /// The answer is on its way to the store.
    busy: bool,
    /// An answer with an older number is not wanted.
    run: u64,
    views: PathBuf,
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// Show the scripts that decide about this item.
    Open(ItemId),
    Read(u64, Result<Hidden<ScriptList>, AppError>),
    Click(RowClick),
    Nav(NavKey, usize),
    Viewer(Hidden<ViewerMessage>),
    Trust,
    /// Turns the scripts of a collection off, with its name. Also from its menu.
    TurnOff(String, Hidden<String>),
    /// What came of it: on or off, and for which name.
    Done(bool, Hidden<String>, Result<(), AppError>),
    Close,
}

impl State {
    /// `views` is the folder for texts that are too large for the memory.
    pub fn new(views: PathBuf) -> Self {
        Self {
            open: false,
            item: None,
            stage: Stage::Reading,
            list: ListState::default(),
            selected: 0,
            viewer: None,
            busy: false,
            run: 0,
            views,
        }
    }

    /// The safe answer has the keyboard first.
    pub fn first_focus(&self) -> Move {
        Move::To(Id::from(KEEP))
    }

    fn close(&mut self) {
        let views = std::mem::take(&mut self.views);
        *self = Self {
            run: self.run + 1,
            ..Self::new(views)
        };
    }

    fn scripts(&self) -> &[StoredScript] {
        match &self.stage {
            Stage::Ready(list) => &list.scripts,
            _ => &[],
        }
    }

    /// The places of the scripts and what each of them is, for a test.
    pub fn lines(&self) -> Vec<(String, &'static str)> {
        let lines = self.scripts().iter();
        lines
            .map(|script| (script.path.join(" / "), when_text(script.when)))
            .collect()
    }

    fn show(&mut self, index: usize) -> Task<Msg> {
        let Some(text) = self
            .scripts()
            .get(index)
            .map(|script| script.text.as_str().to_owned())
        else {
            self.viewer = None;
            return Task::none();
        };
        self.selected = index;
        self.list.reveal(index);
        let source = Source::from_vec(text.into_bytes());
        let mut body = Body::new(source, Some("text/plain; charset=utf-8"));
        body.format = BodyFormat::JavaScript;
        let (mut viewer, task) = Viewer::new(body, ViewOptions::new(self.views.clone()));
        viewer.set_wrap(true);
        self.viewer = Some(viewer);
        task.map(|msg| Msg::Viewer(Hidden(msg)))
    }

    /// A command of the Edit menu, if the text of a script has the keyboard.
    pub fn perform(&mut self, command: EditCommand) -> Option<Step<Msg>> {
        let viewer = self.viewer.as_mut().filter(|_| self.open)?;
        if !viewer.is_focused() {
            return None;
        }
        Some(viewer_step(viewer.perform(command)))
    }
}

fn when_text(when: ScriptWhen) -> &'static str {
    match when {
        ScriptWhen::PreRequest => "Pre-request",
        ScriptWhen::PostResponse => "Post-response",
    }
}

fn viewer_step((task, event): (Task<ViewerMessage>, ViewerEvent)) -> Step<Msg> {
    let step = Step::task(task.map(|msg| Msg::Viewer(Hidden(msg))));
    match event {
        ViewerEvent::Nothing => step,
        ViewerEvent::CopyTooLarge(_) => step.with(Effect::Toast(New::danger(
            "This is too much for the clipboard",
        ))),
    }
}

pub fn update(state: &mut State, msg: Msg, store: &Bridge, _now: Instant) -> Step<Msg> {
    match msg {
        Msg::Open(item) => {
            state.close();
            state.open = true;
            state.item = Some(item.clone());
            let run = state.run;
            let read = store::ask(store.handle().scripts_of(item), move |answer| {
                Msg::Read(run, answer.map(Hidden))
            });
            Step::task(read).with(Effect::Focus(state.first_focus()))
        }
        Msg::Read(run, answer) => {
            if run != state.run || !state.open {
                return Step::none();
            }
            match answer {
                Ok(list) => {
                    state.stage = Stage::Ready(list.into_inner());
                    // The script of the item that the user asked about is shown first.
                    let asked = state.item.as_ref();
                    let first = state
                        .scripts()
                        .iter()
                        .position(|script| Some(&script.item) == asked);
                    Step::task(state.show(first.unwrap_or(0)))
                }
                Err(error) => {
                    state.stage = Stage::Failed(error.message);
                    Step::none()
                }
            }
        }
        Msg::Click(click) => Step::task(state.show(click.index)),
        Msg::Nav(key, page) => match step(Some(state.selected), state.scripts().len(), key, page) {
            Some(next) if next != state.selected => Step::task(state.show(next)),
            _ => Step::none(),
        },
        Msg::Viewer(msg) => match &mut state.viewer {
            Some(viewer) => viewer_step(viewer.update(msg.into_inner())),
            None => Step::none(),
        },
        Msg::Trust => {
            let Stage::Ready(list) = &state.stage else {
                return Step::none();
            };
            if state.busy || list.trusted {
                return Step::none();
            }
            let name = Hidden(list.root_name.clone());
            let trusted = store.handle().trust_scripts(list.root.clone());
            state.busy = true;
            Step::task(store::ask(trusted, move |answer| {
                Msg::Done(true, name, answer)
            }))
        }
        Msg::TurnOff(collection, name) => {
            state.busy = state.open;
            let off = store.handle().distrust_scripts(collection);
            Step::task(store::ask(off, move |answer| {
                Msg::Done(false, name, answer)
            }))
        }
        Msg::Done(is_on, name, answer) => {
            state.busy = false;
            match answer {
                Ok(()) => {
                    state.close();
                    let on = if is_on { "on" } else { "off" };
                    let told = format!("Scripts in \"{}\" are {on}", words::name(&name.0));
                    Step::effect(Effect::Toast(New::info(told)))
                }
                Err(error) => Step::effect(Effect::Failed(error)),
            }
        }
        Msg::Close => {
            state.close();
            Step::none()
        }
    }
}

fn line_view(script: &StoredScript, status: RowStatus) -> Element<'_, Msg> {
    let (name, above) = script
        .path
        .split_last()
        .map_or(("", &[][..]), |(name, above)| (name.as_str(), above));
    let name = label(name).fill();
    let name = if status.selected {
        name.font(font::UI_MEDIUM)
    } else {
        name
    };
    let mut place = when_text(script.when).to_owned();
    if !above.is_empty() {
        place = format!("{place} · {}", above.join(" / "));
    }
    boxed(column![name, label(place).size(size::SMALL).muted().fill()].spacing(2))
        .height(ROW)
        .padding([4, 10])
        .center_y(ROW)
        .into()
}

fn scripts_view<'a>(state: &'a State, list: &'a ScriptList, theme: &Theme) -> Element<'a, Msg> {
    if list.scripts.is_empty() {
        return aside("There are no scripts in it.");
    }
    let rows = virtual_rows(
        &state.list,
        list.scripts.len(),
        ROW,
        |index| index as u64,
        |index, status| line_view(&list.scripts[index], status),
    )
    .id(LIST)
    .selected(Some(state.selected))
    .on_click(Msg::Click)
    .on_nav(Msg::Nav);
    let text: Element<'a, Msg> = match &state.viewer {
        Some(viewer) => viewer.view(theme).map(|msg| Msg::Viewer(Hidden(msg))),
        None => label("").into(),
    };
    row![
        outlined(boxed(rows).padding(4), radius::CONTROL)
            .width(LIST_WIDTH)
            .height(HEIGHT),
        outlined(boxed(text).padding([6, 0]), radius::CONTROL)
            .width(Fill)
            .height(HEIGHT),
    ]
    .spacing(12)
    .into()
}

/// The dialog, while it is open.
pub fn view<'a>(state: &'a State, theme: &Theme) -> Option<Element<'a, Msg>> {
    if !state.open {
        return None;
    }
    let content = dialog("Review scripts", Msg::Close).width(WIDTH);
    let keep = |name| secondary(name).id(KEEP).on_press(Msg::Close);
    let list = match &state.stage {
        Stage::Reading => {
            let body = boxed(label("Reading…").muted()).height(HEIGHT);
            return Some(content.body(body).button(keep("Cancel")).into());
        }
        Stage::Failed(why) => {
            return Some(
                content
                    .body(aside(why.as_str()))
                    .button(keep("Done"))
                    .into(),
            );
        }
        Stage::Ready(list) => list,
    };
    let name = words::name(&list.root_name);
    let scripts = count(list.scripts.len(), "script", "scripts");
    let about = if list.trusted {
        format!("{scripts} in \"{name}\" run when you send a request.")
    } else {
        format!(
            "{scripts} in \"{name}\" are off. Once they are on, they run when you send a request. \
             They can read and change the request, the response and your variables, and send \
             requests of their own. Turn them on only if you trust where they come from."
        )
    };
    let body = column![aside(about), scripts_view(state, list, theme)].spacing(12);
    let content = content.body(body);
    let free = !state.busy;
    Some(match (&list.root, list.trusted) {
        (_, false) => content
            .button(keep("Keep scripts off"))
            .button(
                primary("Trust and enable scripts")
                    .id(TRUST)
                    .on_press_maybe((free && !list.scripts.is_empty()).then_some(Msg::Trust)),
            )
            .into(),
        (ItemId::Collection(id), true) => {
            let off = Msg::TurnOff(id.clone(), Hidden(list.root_name.clone()));
            content
                .button(
                    secondary("Turn scripts off")
                        .id(TURN_OFF)
                        .on_press_maybe(free.then_some(off)),
                )
                .button(keep("Done"))
                .into()
        }
        (_, true) => content.button(keep("Done")).into(),
    })
}
