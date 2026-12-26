//! The dialog "Import": a file, a folder or a pasted text becomes collections, environments,
//! globals or a request (ui-spec section 9).
//!
//! First it asks for the source. What was read stands there as a card, or as one line for each
//! file of a folder, with everything to check before the import. Nothing is stored until the
//! user says so, and each file is stored as a whole or not at all.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use api_core::error::AppError;
use api_formats::import::{Content, Import};
use api_formats::variables::NewVariable;
use api_store::{GlobalsMode, ImportMode, ImportUndo, Imported, ItemId};
use api_ui_kit::focus::Move;
use api_ui_kit::layout::{
    Center, Element, Fill, Padding, boxed, column, filled, outlined, row, scroll,
};
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::tokens::{radius, size};
use api_ui_kit::widget::button::{checkbox, line, link, primary, radio_group, secondary};
use api_ui_kit::widget::dialog::{aside, dialog, form_heading, notice};
use api_ui_kit::widget::field::text_field;
use api_ui_kit::widget::label::{icon, label};
use api_ui_kit::{font, icon as icons};
use iced::Task;
use iced::advanced::widget::Id;

use crate::effect::{Effect, Step};
use crate::grant::{Grants, Picked};
use crate::import_read::{self, Found, FoundFile, Once, Source, Warning, count, is_globals, names};
use crate::page_request::curl_note;
use crate::private::Hidden;
use crate::store::{self, Bridge};
use crate::toasts::New;
use crate::words;

pub const PASTE: &str = "import-paste";
pub const FILE: &str = "import-file";
pub const FOLDER: &str = "import-folder";
/// "Choose another file" on the card.
pub const OTHER: &str = "import-other";
pub const LIST: &str = "import-list";
pub const CANCEL: &str = "import-cancel";
pub const IMPORT: &str = "import-confirm";

/// The box in front of a file of a folder.
pub fn check_id(index: usize) -> String {
    format!("import-check-{index}")
}

/// The two answers to a name that is there already get the ids `…-0` and `…-1`.
pub fn same_id(index: usize) -> String {
    format!("import-same-{index}")
}

/// The list of a folder draws no more files than this.
const MOST_LINES: usize = 200;
const WIDTH: f32 = 560.0;
/// The most room for the files and warnings between the title and the buttons.
const BODY_HEIGHT: f32 = 420.0;

/// What is in the workspace already: ids and names.
#[derive(Debug, Default)]
pub struct Existing {
    pub collections: Vec<(String, String)>,
    pub environments: Vec<(String, String)>,
}

/// Something with the same name.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Same {
    Nothing,
    One(ItemId),
    /// More than one, so it is not clear which of them to replace.
    Many(usize),
    /// There is always exactly one set of globals.
    Globals,
}

struct Line {
    /// `None` once it was handed to the store.
    content: Option<Import>,
    /// The path in the folder.
    path: String,
    name: String,
    facts: String,
    warnings: Vec<Warning>,
    same: Same,
    /// The second answer: replace what is there.
    replace: bool,
    /// Variables whose local value has no place in the new file.
    lost: Vec<String>,
    checked: bool,
    is_collection: bool,
    /// Why it can't be imported, or why storing it failed.
    problem: Option<String>,
    stored: bool,
}

enum Stage {
    /// Nothing is chosen yet, or it could not be read.
    Choose,
    Reading,
    Ready {
        lines: Vec<Line>,
        notes: Vec<String>,
        /// Every file has a line of its own.
        is_list: bool,
    },
}

/// What was stored so far.
#[derive(Default)]
struct Storing {
    waiting: VecDeque<usize>,
    now: Option<usize>,
    items: Vec<ItemId>,
    undo: Vec<ImportUndo>,
    count: usize,
}

pub struct State {
    pub open: bool,
    stage: Stage,
    paste: Field,
    problem: Option<String>,
    /// Counts what was read and stored. An answer with an older number is not wanted.
    run: u64,
    stop: Arc<AtomicBool>,
    /// Files that were dropped while another one was read.
    dropped: VecDeque<Source>,
    storing: Option<Storing>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: false,
            stage: Stage::Choose,
            paste: Field::default(),
            problem: None,
            run: 0,
            stop: Arc::default(),
            dropped: VecDeque::new(),
            storing: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Paste(Hidden<Action>),
    /// `Enter` in the field.
    Submit,
    ChooseFile,
    ChooseFolder,
    /// The answer of a dialog of the system.
    Chosen(Hidden<Picked>),
    /// A file or folder was dropped on the window.
    Dropped(Hidden<Picked>),
    Read(u64, bool, Hidden<Once<Result<Found, String>>>),
    /// "Choose another file".
    Another,
    Check(usize),
    /// The first or the second answer to "this name is there already".
    Same(usize, usize),
    Lost(u64, usize, Result<Hidden<Vec<String>>, AppError>),
    Import,
    Stored(u64, usize, Result<Imported, AppError>),
    /// Cancel, `Escape` and the cross.
    Close,
    Undo(Vec<ImportUndo>),
    Undone(Result<(), AppError>),
}

impl std::fmt::Debug for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Found({} files)", self.files.len())
    }
}

/// A name that is still free: "Shop Copy", "Shop Copy 2".
fn copy_name(name: &str, taken: &[(String, String)]) -> String {
    let is_taken = |name: &str| taken.iter().any(|(_, other)| other == name);
    let first = format!("{name} Copy");
    if !is_taken(&first) {
        return first;
    }
    (2..)
        .map(|number| format!("{first} {number}"))
        .find(|name| !is_taken(name))
        .unwrap_or(first)
}

fn same_name(import: &Import, existing: &Existing) -> Same {
    let (name, list, item): (_, _, fn(String) -> ItemId) = match &import.content {
        Content::Collection(file) => (
            file.name().to_owned(),
            &existing.collections,
            ItemId::Collection,
        ),
        Content::Variables(file) if is_globals(file) => return Same::Globals,
        Content::Variables(file) => (
            file.name().unwrap_or_default().into_owned(),
            &existing.environments,
            ItemId::Environment,
        ),
        Content::Curl(_) => return Same::Nothing,
    };
    let mut with_name = list.iter().filter(|(_, other)| *other == name);
    match (with_name.next(), with_name.count()) {
        (None, _) => Same::Nothing,
        (Some((id, _)), 0) => Same::One(item(id.clone())),
        (Some(_), more) => Same::Many(more + 1),
    }
}

impl Line {
    fn new(file: FoundFile, existing: &Existing) -> Self {
        let FoundFile {
            path,
            name,
            facts,
            warnings,
            content,
        } = file;
        let (content, problem) = match content {
            Ok(content) => (Some(content), None),
            Err(why) => (None, Some(why)),
        };
        let same = content
            .as_ref()
            .map_or(Same::Nothing, |import| same_name(import, existing));
        Self {
            path,
            name,
            facts,
            warnings,
            same,
            replace: false,
            lost: Vec::new(),
            checked: content.is_some(),
            is_collection: content
                .as_ref()
                .is_some_and(|import| matches!(import.content, Content::Collection(_))),
            content,
            problem,
            stored: false,
        }
    }

    fn can_be_stored(&self) -> bool {
        self.content.is_some()
    }

    /// The variables of the file, to see which local values have no place in it.
    fn variables(&self) -> Vec<NewVariable> {
        match self.content.as_ref().map(|import| &import.content) {
            Some(Content::Collection(file)) => file.variables(),
            Some(Content::Variables(file)) => file.rows().iter().map(NewVariable::from).collect(),
            _ => Vec::new(),
        }
    }
}

impl State {
    /// Opens the dialog for something new.
    pub fn show(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        *self = Self {
            open: true,
            run: self.run + 1,
            ..Self::default()
        };
    }

    /// Where the keyboard goes when the dialog opens, and after what it shows has changed.
    pub fn first_focus(&self) -> Move {
        Move::To(Id::from(match &self.stage {
            Stage::Choose | Stage::Reading => PASTE,
            Stage::Ready { .. } if self.chosen() > 0 => IMPORT,
            Stage::Ready { .. } => CANCEL,
        }))
    }

    fn lines(&self) -> &[Line] {
        match &self.stage {
            Stage::Ready { lines, .. } => lines,
            _ => &[],
        }
    }

    fn line_mut(&mut self, index: usize) -> Option<&mut Line> {
        match &mut self.stage {
            Stage::Ready { lines, .. } => lines.get_mut(index),
            _ => None,
        }
    }

    fn chosen(&self) -> usize {
        let lines = self.lines().iter();
        lines
            .filter(|line| line.checked && line.can_be_stored())
            .count()
    }

    pub fn is_storing(&self) -> bool {
        self.storing.is_some()
    }

    /// Reads one more source. `adds`: next to what is there already.
    fn read(&mut self, source: Source, adds: bool, grants: &Grants, store: &Bridge) -> Task<Msg> {
        self.run += 1;
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::default();
        self.problem = None;
        if !adds {
            self.stage = Stage::Reading;
        }
        let (run, stop, grants) = (self.run, self.stop.clone(), grants.clone());
        let secrets = store.handle().secret_names(store.workspace());
        let work = async move {
            // Without the names of the secrets nobody could be warned about them.
            let secrets = match secrets.await {
                Ok(secrets) => secrets,
                Err(error) => return Err(AppError::from(error).message),
            };
            let read = move || import_read::read(&source, &grants, &secrets, &stop);
            match tokio::task::spawn_blocking(read).await {
                Ok(found) => found,
                Err(_) => Err("This can't be read.".to_owned()),
            }
        };
        Task::perform(work, move |found| {
            Msg::Read(run, adds, Hidden(Once::new(found)))
        })
    }

    fn take(&mut self, found: Result<Found, String>, adds: bool, existing: &Existing) {
        let found = match found {
            Ok(found) => found,
            Err(why) => {
                self.problem = Some(why);
                if !adds {
                    self.stage = Stage::Choose;
                }
                return;
            }
        };
        let new = found
            .files
            .into_iter()
            .map(|file| Line::new(file, existing));
        match &mut self.stage {
            Stage::Ready {
                lines,
                notes,
                is_list,
            } if adds => {
                lines.extend(new);
                notes.extend(found.notes);
                *is_list = true;
            }
            stage => {
                *stage = Stage::Ready {
                    lines: new.collect(),
                    notes: found.notes,
                    is_list: found.is_folder,
                }
            }
        }
    }

    /// Hands the next file to the store. Nothing left: says what came of it all.
    fn next(&mut self, store: &Bridge, existing: &Existing) -> Step<Msg> {
        let run = self.run;
        let Some(storing) = &mut self.storing else {
            return Step::none();
        };
        let Some(index) = storing.waiting.pop_front() else {
            storing.now = None;
            return self.finish();
        };
        storing.now = Some(index);
        let Some(line) = self.line_mut(index) else {
            return Step::none();
        };
        let Some(import) = line.content.take() else {
            return self.next(store, existing);
        };
        let mode = match (&line.same, line.replace) {
            (Same::One(item), true) => ImportMode::Replace(item.id().to_owned()),
            _ => ImportMode::Add,
        };
        let is_copy = !line.replace && !matches!(line.same, Same::Nothing | Same::Globals);
        let handle = store.handle();
        let reply = match import.content {
            Content::Collection(mut file) => {
                if is_copy {
                    let name = copy_name(file.name(), &existing.collections);
                    file.set_name(&name);
                }
                handle.import_collection(store.workspace(), file, mode)
            }
            Content::Variables(file) if is_globals(&file) => {
                let mode = if line.replace {
                    GlobalsMode::Replace
                } else {
                    GlobalsMode::Merge
                };
                handle.import_globals(store.workspace(), file, mode)
            }
            Content::Variables(mut file) => {
                if is_copy {
                    let name = copy_name(&file.name().unwrap_or_default(), &existing.environments);
                    file.set_name(&name);
                }
                handle.import_environment(store.workspace(), file, mode)
            }
            // A request of its own is a new tab, and stored when the user saves it.
            Content::Curl(command) => {
                line.stored = true;
                line.checked = false;
                if let Some(storing) = &mut self.storing {
                    storing.count += 1;
                }
                let note = curl_note(&command);
                let request = Effect::NewRequest(Hidden(command.into_item("").to_json()));
                let step = Step::effect(request).join(self.next(store, existing));
                return match note {
                    Some(note) => step.with(Effect::Toast(New::info(note))),
                    None => step,
                };
            }
        };
        Step::task(store::ask(reply, move |answer| {
            Msg::Stored(run, index, answer)
        }))
    }

    fn finish(&mut self) -> Step<Msg> {
        let Some(storing) = self.storing.take() else {
            return Step::none();
        };
        let failed = self.lines().iter().any(|line| {
            // One that could not be read was never part of the import.
            line.checked && line.problem.is_some() && !line.can_be_stored()
        });
        let mut step = Step::none();
        // A command only opens a tab, which speaks for itself.
        if storing.count > 0 && !storing.undo.is_empty() {
            let text = match self.lines() {
                [line] if line.replace => format!("Replaced \"{}\"", words::name(&line.name)),
                [line] => format!("Imported \"{}\"", words::name(&line.name)),
                _ => format!("Imported {}", count(storing.count, "file", "files")),
            };
            let undo = Effect::Import(Msg::Undo(storing.undo));
            step = step.with(Effect::Toast(New::info(text).action("Undo", undo)));
        }
        if let Some(item) = storing.items.into_iter().next() {
            step = step.with(match item {
                ItemId::Environment(id) => Effect::RevealEnvironment(id),
                item => Effect::RevealNew(item.id().to_owned()),
            });
        }
        // What did not work stays on the screen with its reason.
        if !failed {
            self.close();
        }
        step
    }

    fn close(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        *self = Self {
            run: self.run + 1,
            ..Self::default()
        };
    }
}

fn refused(state: &mut State, why: &str) -> Step<Msg> {
    state.problem = Some(why.to_owned());
    Step::none()
}

pub fn update(
    state: &mut State,
    msg: Msg,
    existing: &Existing,
    grants: &Grants,
    store: &Bridge,
    now: Instant,
) -> Step<Msg> {
    match msg {
        Msg::Undo(all) => {
            // The newest first, so every one finds what it left behind.
            let undo = all.into_iter().rev();
            let undo = undo.map(|undo| store::ask(store.handle().undo_import(undo), Msg::Undone));
            return Step::task(Task::batch(undo));
        }
        Msg::Undone(Ok(())) => return Step::none(),
        Msg::Undone(Err(error)) => return Step::effect(Effect::Failed(error)),
        _ => {}
    }
    if !state.open {
        return Step::none();
    }
    match msg {
        Msg::Paste(action) => {
            match action.into_inner() {
                // What is pasted is never a part of something longer.
                Action::Paste(text) if !text.trim().is_empty() => {
                    state.paste = Field::default();
                    return Step::task(state.read(
                        Source::Text(Hidden(text)),
                        false,
                        grants,
                        store,
                    ));
                }
                action => state.paste.perform(&action, now),
            };
            Step::none()
        }
        Msg::Submit => {
            let text = state.paste.value().to_owned();
            if text.trim().is_empty() {
                return Step::none();
            }
            Step::task(state.read(Source::Text(Hidden(text)), false, grants, store))
        }
        Msg::ChooseFile => Step::effect(Effect::ChooseImport { folder: false }),
        Msg::ChooseFolder => Step::effect(Effect::ChooseImport { folder: true }),
        Msg::Chosen(picked) => match picked.into_inner() {
            Picked::Granted(path) => {
                Step::task(state.read(Source::Path(path), false, grants, store))
            }
            Picked::Refused(why) => refused(state, why.message()),
            Picked::Cancelled => Step::none(),
        },
        Msg::Dropped(_) if state.is_storing() => Step::none(),
        Msg::Dropped(picked) => match picked.into_inner() {
            Picked::Granted(path) => {
                let source = Source::Path(path);
                match state.stage {
                    Stage::Reading => {
                        state.dropped.push_back(source);
                        Step::none()
                    }
                    Stage::Choose => Step::task(state.read(source, false, grants, store)),
                    Stage::Ready { .. } => Step::task(state.read(source, true, grants, store)),
                }
            }
            Picked::Refused(why) => refused(state, why.message()),
            Picked::Cancelled => Step::none(),
        },
        Msg::Read(run, adds, found) => {
            let Some(found) = found.take().filter(|_| run == state.run) else {
                return Step::none();
            };
            state.take(found, adds, existing);
            let adds = matches!(state.stage, Stage::Ready { .. });
            match state.dropped.pop_front() {
                Some(next) => Step::task(state.read(next, adds, grants, store)),
                None => Step::effect(Effect::Focus(state.first_focus())),
            }
        }
        Msg::Another if !state.is_storing() => {
            state.run += 1;
            state.stage = Stage::Choose;
            state.problem = None;
            Step::effect(Effect::Focus(state.first_focus()))
        }
        Msg::Check(index) if !state.is_storing() => {
            if let Some(line) = state.line_mut(index) {
                line.checked = !line.checked && line.can_be_stored();
            }
            Step::none()
        }
        Msg::Same(index, answer) if !state.is_storing() => {
            let run = state.run;
            let Some(line) = state.line_mut(index) else {
                return Step::none();
            };
            line.replace = answer == 1 && matches!(line.same, Same::One(_) | Same::Globals);
            line.lost.clear();
            if !line.replace {
                return Step::none();
            }
            let replaced = match &line.same {
                Same::One(item) => Some(item.clone()),
                _ => None,
            };
            let lost =
                store
                    .handle()
                    .lost_local_values(store.workspace(), replaced, line.variables());
            Step::task(store::ask(lost, move |lost| {
                Msg::Lost(run, index, lost.map(Hidden))
            }))
        }
        Msg::Lost(run, index, lost) => {
            if run == state.run
                && let Some(line) = state.line_mut(index).filter(|line| line.replace)
            {
                match lost {
                    Ok(lost) => line.lost = lost.into_inner(),
                    Err(error) => return Step::effect(Effect::Failed(error)),
                }
            }
            Step::none()
        }
        Msg::Import => {
            let lines = state.lines().iter().enumerate();
            let waiting: VecDeque<usize> = lines
                .filter(|(_, line)| line.checked && line.can_be_stored())
                .map(|(index, _)| index)
                .collect();
            if state.is_storing() || waiting.is_empty() {
                return Step::none();
            }
            state.problem = None;
            state.storing = Some(Storing {
                waiting,
                ..Storing::default()
            });
            state.next(store, existing)
        }
        Msg::Stored(run, index, answer) => {
            if run != state.run {
                return Step::none();
            }
            let mut failed = None;
            match answer {
                Ok(imported) => {
                    if let Some(line) = state.line_mut(index) {
                        line.stored = true;
                        line.checked = false;
                    }
                    if let Some(storing) = &mut state.storing {
                        storing.count += 1;
                        storing.items.extend(imported.item);
                        storing.undo.push(imported.undo);
                    }
                }
                Err(error) => {
                    if let Some(line) = state.line_mut(index) {
                        line.problem = Some(format!("Not imported. {}", error.message));
                    }
                    failed = Some(error);
                }
            }
            let step = state.next(store, existing);
            match failed {
                // Trouble of storage itself has its strip above the tabs.
                Some(error) if store::is_storage(&error) => step.with(Effect::Failed(error)),
                _ => step,
            }
        }
        Msg::Close => {
            match &mut state.storing {
                // The file that is being stored is finished, and the others stay out.
                Some(storing) => storing.waiting.clear(),
                None => state.close(),
            }
            Step::none()
        }
        Msg::Another | Msg::Check(_) | Msg::Same(..) | Msg::Undo(_) | Msg::Undone(_) => {
            Step::none()
        }
    }
}

/// The dialog, while it is open.
pub fn view(state: &State) -> Option<Element<'_, Msg>> {
    if !state.open {
        return None;
    }
    let content = dialog("Import", Msg::Close).width(WIDTH);
    let cancel = secondary("Cancel").id(CANCEL).on_press(Msg::Close);
    let content = match &state.stage {
        Stage::Choose | Stage::Reading => content.body(choose(state)).button(cancel),
        Stage::Ready {
            lines,
            notes,
            is_list,
        } => {
            let chosen = state.chosen();
            let name = match lines.as_slice() {
                [line] if !is_list && line.is_collection => "Import collection",
                _ => "Import",
            };
            // After a failure nothing is left to import.
            let done = chosen == 0 && lines.iter().any(|line| line.stored);
            let content = content.body(ready(state, lines, notes, *is_list));
            if done {
                content.button(secondary("Done").id(CANCEL).on_press(Msg::Close))
            } else {
                let import = primary(name)
                    .id(IMPORT)
                    .on_press_maybe((chosen > 0 && !state.is_storing()).then_some(Msg::Import));
                content.button(cancel).button(import)
            }
        }
    };
    Some(content.into())
}

fn problem_line<'a>(problem: &str) -> Element<'a, Msg> {
    row![
        boxed(icon(icons::CIRCLE_ALERT, 14.0).color(|t| t.danger)).padding([2, 0]),
        aside(problem.to_owned())
    ]
    .spacing(8)
    .into()
}

fn choose(state: &State) -> Element<'_, Msg> {
    let reading = matches!(state.stage, Stage::Reading);
    let paste = text_field("import-paste", state.paste.edit())
        .id(PASTE)
        .placeholder("Paste a cURL command or JSON")
        .font(font::CODE, size::SMALL)
        .on_action(|action| Msg::Paste(Hidden(action)))
        .on_submit(Msg::Submit);
    let inside: Element<'_, Msg> = if reading {
        label("Reading…").muted().into()
    } else {
        column![
            icon(icons::UPLOAD, 20.0).muted(),
            label("Drop a file or folder here").font(font::UI_MEDIUM),
            row![
                secondary("Choose file").id(FILE).on_press(Msg::ChooseFile),
                secondary("Choose folder")
                    .id(FOLDER)
                    .on_press(Msg::ChooseFolder),
            ]
            .spacing(8)
        ]
        .spacing(12)
        .align_x(Center)
        .into()
    };
    let area = outlined(inside, radius::PANEL)
        .width(Fill)
        .height(170)
        .align_x(Center)
        .align_y(Center);
    let problem = state.problem.as_deref().map(problem_line);
    let help = aside(
        "Collections v2.1 and v2.0, environments and globals from Postman, or a folder with them.",
    );
    column![paste, area]
        .push(problem)
        .push(help)
        .spacing(12)
        .into()
}

fn ready<'a>(
    state: &'a State,
    lines: &'a [Line],
    notes: &'a [String],
    is_list: bool,
) -> Element<'a, Msg> {
    let mut all = column![].spacing(16).width(Fill);
    if let ([line], false) = (lines, is_list) {
        all = all.push(card(line, !state.is_storing()));
        all = all.push(line.problem.as_deref().map(problem_line));
        all = all.push(same_view(0, line));
        if !line.warnings.is_empty() {
            all = all.push(checks(&line.warnings));
        }
    } else {
        let shown = lines.iter().take(MOST_LINES).enumerate();
        let files = shown.map(|(index, line)| file_view(index, line));
        let more = lines.len().saturating_sub(MOST_LINES);
        let more = (more > 0).then(|| {
            aside(format!(
                "{more} more files are not shown. They are imported as well."
            ))
        });
        let good = lines.iter().filter(|line| line.can_be_stored()).count();
        let head = row![
            label(count(lines.len(), "file", "files")).font(font::UI_SEMIBOLD),
            label(format!("{} of {good} chosen", state.chosen())).muted(),
            api_ui_kit::layout::spring(),
            link("Choose another file").id(OTHER).on_press(Msg::Another)
        ]
        .spacing(8)
        .align_y(Center);
        all = all
            .push(head)
            .push(column(files).spacing(12))
            .push(more)
            .push((!notes.is_empty()).then(|| aside(notes.join(" "))));
    }
    all = all.push(state.problem.as_deref().map(problem_line));
    let all = boxed(all).padding(Padding::ZERO.right(14));
    boxed(scroll(LIST, all)).max_height(BODY_HEIGHT).into()
}

/// What was chosen, in place of the field and the area.
fn card(line: &Line, can_change: bool) -> Element<'_, Msg> {
    let sign = if line.is_collection {
        icons::TEXT_ALIGN_START
    } else if line.facts.starts_with("cURL") {
        icons::TERMINAL
    } else {
        icons::LAYERS
    };
    let words = column![
        label(line.name.as_str()).font(font::UI_SEMIBOLD),
        label(line.facts.as_str()).size(size::SMALL).muted()
    ]
    .spacing(4)
    .width(Fill);
    let other = link("Choose another file")
        .id(OTHER)
        .on_press_maybe(can_change.then_some(Msg::Another));
    let card = row![icon(sign, 18.0).muted(), words, other]
        .spacing(16)
        .align_y(Center);
    filled(card, |t| t.surface, radius::PANEL)
        .padding(16)
        .width(Fill)
        .into()
}

fn checks(warnings: &[Warning]) -> Element<'_, Msg> {
    let mut all = column![form_heading("Check before you import")].spacing(10);
    for warning in warnings {
        all = all.push(line(false));
        all = all.push(notice(
            warning.code,
            warning.title.as_str(),
            warning.detail.as_str(),
        ));
    }
    all.into()
}

/// What to do with a name that is there already.
fn same_view(index: usize, line: &Line) -> Option<Element<'_, Msg>> {
    let kind = if line.is_collection {
        "collection"
    } else {
        "environment"
    };
    let name = words::name(&line.name);
    if !line.can_be_stored() {
        return None;
    }
    let (question, answers) = match &line.same {
        Same::Nothing => return None,
        Same::Many(number) => {
            return Some(aside(format!(
                "{number} {kind}s are named \"{name}\" already, so this one is added as a copy."
            )));
        }
        Same::One(_) => (
            format!("You already have the {kind} \"{name}\"."),
            ["Create a copy", "Replace existing"],
        ),
        Same::Globals => (
            "You already have globals.".to_owned(),
            [
                "Merge: variables with the same name get the new value",
                "Replace all globals",
            ],
        ),
    };
    let answers = radio_group(
        &same_id(index),
        &answers,
        Some(usize::from(line.replace)),
        move |answer| Msg::Same(index, answer),
    );
    let lost = (!line.lost.is_empty()).then(|| {
        aside(format!(
            "The new file has no place for the local values of {}. Undo brings them back.",
            names(line.lost.iter().map(String::as_str))
        ))
    });
    let all = column![label(question).fill(), answers]
        .push(lost)
        .spacing(6);
    Some(boxed(all).padding(Padding::ZERO.top(6)).into())
}

/// One file of a folder.
fn file_view(index: usize, line: &Line) -> Element<'_, Msg> {
    let sign: Element<'_, Msg> = if line.stored {
        icon(icons::CIRCLE_CHECK, 14.0).color(|t| t.success).into()
    } else if line.can_be_stored() {
        checkbox(check_id(index), line.checked, Msg::Check(index))
    } else {
        icon(icons::CIRCLE_ALERT, 14.0).color(|t| t.danger).into()
    };
    let is_open = line.checked && line.can_be_stored();
    let facts = if line.facts.is_empty() {
        None
    } else if line.path == line.name {
        Some(line.facts.clone())
    } else {
        Some(format!("{} · {}", line.facts, line.path))
    };
    let mut words = column![label(line.name.as_str()).font(font::UI_MEDIUM).fill()].spacing(4);
    words = words.push(facts.map(|facts| label(facts).size(size::SMALL).muted().fill()));
    if let Some(problem) = &line.problem {
        words = words.push(aside(problem.as_str()));
    }
    if is_open {
        words = words.push(same_view(index, line));
        for warning in &line.warnings {
            words = words.push(
                row![
                    boxed(icon(warning.code, 12.0).color(|t| t.warning)).padding([3, 0]),
                    aside(warning.title.as_str())
                ]
                .spacing(8),
            );
        }
    }
    let all = row![boxed(sign).padding([3, 0]), words.width(Fill)].spacing(12);
    column![line_above(), all].spacing(12).into()
}

fn line_above<'a>() -> Element<'a, Msg> {
    line(false)
}
