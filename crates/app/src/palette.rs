//! The search box of the header and the command palette (ui-spec section 3).
//!
//! One box for both. It finds collections, folders and requests by their words. A text
//! that starts with `>` turns it into the list of commands, narrowed by what follows. While
//! nothing is typed it lists the items that were open last.
//!
//! The field keeps the focus the whole time: the arrow keys move the mark in the list,
//! `Enter` takes the marked entry, `Escape` closes. An item opens in a tab, a command runs
//! one step later like every command.
//!
//! Requests and folders are found by the store (`StoreHandle::search`, the full-text
//! index). Collections are not in that index; they are matched here by the same rule, every
//! word at the start of a word of the name.

use std::borrow::Cow;
use std::collections::HashMap;
use std::time::Instant;

use api_core::error::AppError;
use api_store::{CollectionTree, Environments, Hit, TabKind, TabRow};
use api_ui_kit::focus::Move;
use api_ui_kit::icon as icons;
use api_ui_kit::layout::{Element, column};
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::widget::button::link;
use api_ui_kit::widget::empty::{empty_note, note};
use api_ui_kit::widget::field::text_field;
use api_ui_kit::widget::menu::{MenuItem, action, heading, search_results};
use iced::advanced::widget::Id;

use crate::commands::{COMMANDS, Command, CommandId, Facts, Os};
use crate::effect::{Effect, Step};
use crate::jobs::Jobs;
use crate::private::Hidden;
use crate::store::{self, Bridge};
use crate::{tabs, words};

pub const QUERY: &str = "palette-query";
/// "Clear search" below a text that found nothing.
pub const CLEAR: &str = "palette-clear";
/// Width of the box.
pub const WIDTH: f32 = 560.0;
/// A text that starts with this looks for commands only.
pub const COMMANDS_ONLY: char = '>';
/// More results than this are not shown; the user types another letter instead.
const LIMIT: u32 = 30;
const RECENT: usize = 8;

pub const HINT: &str = "Type to find a request, a folder, a collection or an environment.";

/// What kind of item an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Collection,
    Folder,
    Request,
    Environment,
}

/// A collection, folder, request or environment in the list. Its name and address were typed by the
/// user, so the whole entry stays out of debug output (it travels as `Hidden`).
#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    pub kind: Kind,
    pub id: String,
    pub name: String,
    pub method: Option<String>,
    /// The collection and folders above the item, for example "Shop / Orders".
    pub path: String,
}

impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Entry")
            .field("kind", &self.kind)
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// The work that can be on its way. A newer one of the same kind makes the older stale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Work {
    Index,
    Environments,
    Recent,
    Search,
}

/// Names and parents of everything in the workspace, to show where a result lies.
#[derive(Default)]
struct Index {
    /// Id and name, in the order of their list.
    environments: Vec<(String, String)>,
    /// Id and name, in the order of the sidebar.
    collections: Vec<(String, String)>,
    /// For every folder and request: its parent folder, if any, its collection and its name.
    nodes: HashMap<String, Node>,
}

struct Node {
    parent: Option<String>,
    collection: String,
    name: String,
}

#[derive(Default)]
pub struct State {
    pub open: bool,
    query: Field,
    jobs: Jobs<Work>,
    index: Index,
    recent: Vec<Entry>,
    /// What the store found for `searched`.
    hits: Vec<Hit>,
    searched: String,
    /// Whether a text field had the focus when the box opened. The edit commands in the
    /// list act on that field, not on the box.
    text_before: bool,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Query(Hidden<Action>),
    Run(CommandId),
    Open(Hidden<Entry>),
    Indexed(u64, Result<Hidden<Vec<CollectionTree>>, AppError>),
    Recent(u64, Result<Hidden<Vec<TabRow>>, AppError>),
    Environments(u64, Result<Hidden<Environments>, AppError>),
    /// The answer of the store, with the words it was asked for.
    Found(u64, Hidden<String>, Result<Hidden<Vec<Hit>>, AppError>),
    /// Empties the text. The list of commands stays the list of commands.
    Clear,
    Close,
}

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// The title of a group. It cannot be chosen.
    Heading(&'static str),
    Item(Entry),
    Command {
        id: CommandId,
        /// The title of the registry, or for Undo what it would take back.
        title: Cow<'static, str>,
        enabled: bool,
    },
}

impl Line {
    /// What the line is called in the list.
    pub fn title(&self) -> String {
        match self {
            Self::Heading(title) => (*title).to_owned(),
            Self::Item(entry) if entry.name.is_empty() => "Untitled".to_owned(),
            Self::Item(entry) => entry.name.clone(),
            Self::Command { title, .. } => title.clone().into_owned(),
        }
    }

    /// What stands at the right end of the line: what an item is and where it lies, or
    /// the shortcut of a command.
    pub fn hint(&self) -> String {
        match self {
            Self::Heading(_) => String::new(),
            Self::Item(entry) => place(entry),
            Self::Command { id, .. } => crate::commands::command(*id)
                .shortcut_label(Os::CURRENT)
                .unwrap_or_default(),
        }
    }
}

impl State {
    /// Opens the box. `commands_only` starts it with `>`; `text_before` says whether a text
    /// field has the focus now.
    pub fn show(&mut self, store: &Bridge, commands_only: bool, text_before: bool) -> Step<Msg> {
        self.open = true;
        self.query = if commands_only {
            Field::new(COMMANDS_ONLY.to_string())
        } else {
            Field::default()
        };
        self.hits.clear();
        self.searched.clear();
        self.text_before = text_before;
        // Items may have changed since the box was open last: read their names again. The
        // old ones are shown until the answer is here.
        let handle = store.handle();
        let workspace = store.workspace().to_owned();
        let index = self.jobs.start(Work::Index);
        let environments = self.jobs.start(Work::Environments);
        let listed = store::ask(handle.environments(workspace.clone()), move |answer| {
            Msg::Environments(environments, answer.map(Hidden))
        });
        let recent = self.jobs.start(Work::Recent);
        let open_tabs = handle.tabs(workspace.clone());
        let closed_tabs = handle.closed_tabs(workspace.clone());
        let both = async move {
            let mut rows = open_tabs.await?;
            rows.extend(closed_tabs.await?);
            Ok(rows)
        };
        Step::task(store::ask(handle.sidebar(workspace), move |answer| {
            Msg::Indexed(index, answer.map(Hidden))
        }))
        .and(listed)
        .and(iced::Task::perform(both, move |answer| {
            Msg::Recent(
                recent,
                answer
                    .map(Hidden)
                    .map_err(|error: api_store::StoreError| AppError::from(error)),
            )
        }))
    }

    /// What was typed, without the `>` and the spaces around it.
    fn words(&self) -> (bool, &str) {
        let text = self.query.value().trim_start();
        match text.strip_prefix(COMMANDS_ONLY) {
            Some(rest) => (true, rest.trim()),
            None => (false, text.trim()),
        }
    }

    fn path_of(&self, id: &str) -> Option<String> {
        let node = self.index.nodes.get(id)?;
        let mut names = Vec::new();
        let mut above = node.parent.as_deref();
        // A tree is never this deep; the limit only guards against a loop in broken data.
        for _ in 0..64 {
            let Some(parent) = above.and_then(|id| self.index.nodes.get(id)) else {
                break;
            };
            names.push(parent.name.as_str());
            above = parent.parent.as_deref();
        }
        let collection = self
            .index
            .collections
            .iter()
            .find(|(id, _)| *id == node.collection)
            .map_or("", |(_, name)| name.as_str());
        names.push(collection);
        names.reverse();
        Some(names.join(" / "))
    }

    /// The items that match what was typed: collections and environments first, then what the
    /// store found.
    fn found(&self, words: &str) -> Vec<Entry> {
        let named = |kind: Kind, list: &[(String, String)]| -> Vec<Entry> {
            let fits = list.iter().filter(|(_, name)| starts_words(name, words));
            fits.map(|(id, name)| Entry {
                kind,
                id: id.clone(),
                name: name.clone(),
                method: None,
                path: String::new(),
            })
            .collect()
        };
        let mut lists = named(Kind::Collection, &self.index.collections);
        lists.extend(named(Kind::Environment, &self.index.environments));
        // The answer for an older text is not shown under a newer one.
        let hits = self
            .hits
            .iter()
            .filter(|_| self.searched == words)
            .filter_map(|hit| {
                // An item that the index does not know was deleted meanwhile.
                let path = self.path_of(&hit.node_id)?;
                Some(Entry {
                    kind: if hit.is_folder {
                        Kind::Folder
                    } else {
                        Kind::Request
                    },
                    id: hit.node_id.clone(),
                    name: hit.name.clone().unwrap_or_default(),
                    method: hit.method.clone().filter(|_| !hit.is_folder),
                    path,
                })
            });
        lists.into_iter().chain(hits).collect()
    }

    /// The list on the screen. `facts` are those of the window below the box, `deleted` is the
    /// name of the item that Undo would bring back.
    pub fn lines(&self, facts: Facts, deleted: Option<&str>) -> Vec<Line> {
        let (commands_only, words) = self.words();
        let mut lines = Vec::new();
        if commands_only {
            // The box is gone when the command runs, and the field it acts on is the one
            // that had the focus before.
            let mut facts = facts.without(Facts::DIALOG);
            facts.set(Facts::TEXT, self.text_before);
            facts.set(Facts::DELETION, deleted.is_some());
            let deleted = deleted.filter(|_| !self.text_before);
            let needle = words.to_lowercase();
            // The first one is chosen from the start. In the menu that is About, which is of
            // no use here.
            let (about, others): (Vec<&Command>, Vec<_>) = COMMANDS
                .iter()
                .partition(|command| command.id == CommandId::About);
            let commands: Vec<Line> = others
                .into_iter()
                .chain(about)
                // A command of a later milestone is not there yet.
                .filter(|command| command.is_built())
                .filter_map(|command| {
                    // Undo is found by its own words, not by the name of what was deleted.
                    let (title, sought) = match deleted {
                        Some(name) if command.id == CommandId::Undo => (
                            Cow::Owned(words::undo_delete(name)),
                            Cow::Borrowed(words::UNDO_DELETE),
                        ),
                        _ => (command.title(), command.title()),
                    };
                    let fits = sought.to_lowercase().contains(&needle);
                    fits.then(|| Line::Command {
                        id: command.id,
                        title,
                        enabled: command.is_enabled(facts),
                    })
                })
                .collect();
            if !commands.is_empty() {
                lines.push(Line::Heading("Commands"));
                lines.extend(commands);
            }
            return lines;
        }
        let (title, items) = if words.is_empty() {
            ("Recent", self.recent.clone())
        } else {
            ("Items", self.found(words))
        };
        if !items.is_empty() {
            lines.push(Line::Heading(title));
            lines.extend(items.into_iter().map(Line::Item));
        }
        lines
    }

    /// True while the store has not answered for the text that is typed now.
    fn waits_for_answer(&self) -> bool {
        let (commands_only, words) = self.words();
        !commands_only && !words.is_empty() && words != self.searched
    }

    fn search(&mut self, store: &Bridge) -> Step<Msg> {
        let (commands_only, words) = self.words();
        if commands_only || words.is_empty() || words == self.searched {
            return Step::none();
        }
        let words = words.to_owned();
        let number = self.jobs.start(Work::Search);
        let reply = store
            .handle()
            .search(store.workspace().to_owned(), words.clone(), LIMIT);
        Step::task(store::ask(reply, move |answer| {
            Msg::Found(number, Hidden(words), answer.map(Hidden))
        }))
    }
}

/// Whether every word of `words` starts a word of `name`, in any case of the letters.
fn starts_words(name: &str, words: &str) -> bool {
    let name = name.to_lowercase();
    let starts: Vec<&str> = name
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let mut asked = words
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .peekable();
    asked.peek().is_some()
        && asked.all(|word| {
            let word = word.to_lowercase();
            starts.iter().any(|start| start.starts_with(&word))
        })
}

fn index_of(trees: Vec<CollectionTree>) -> Index {
    let mut index = Index::default();
    for tree in trees {
        let collection = tree.collection.id;
        for node in tree.nodes {
            index.nodes.insert(
                node.id,
                Node {
                    parent: node.parent_id,
                    collection: collection.clone(),
                    name: node.name.unwrap_or_default(),
                },
            );
        }
        index.collections.push((collection, tree.collection.name));
    }
    index
}

/// The items of the tabs, open ones first and then the closed ones from the newest. The tab
/// that is shown now is left out: nobody looks for what is in front of them.
fn recent_of(rows: Vec<TabRow>, path: impl Fn(&str) -> Option<String>) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    for row in rows {
        let (Some(id), Some(target)) = (row.target_id, row.target) else {
            continue;
        };
        let kind = match row.kind {
            TabKind::Request => Kind::Request,
            TabKind::Folder => Kind::Folder,
            TabKind::Collection => Kind::Collection,
            TabKind::Environment => Kind::Environment,
            _ => continue,
        };
        let shown_now = row.is_active && row.closed_at.is_none();
        if target.deleted || shown_now || entries.iter().any(|entry| entry.id == id) {
            continue;
        }
        let path = match kind {
            Kind::Collection | Kind::Environment => String::new(),
            _ => path(&id).unwrap_or_default(),
        };
        entries.push(Entry {
            kind,
            id,
            name: target.name.unwrap_or_default(),
            method: target.method.filter(|_| kind == Kind::Request),
            path,
        });
        if entries.len() == RECENT {
            break;
        }
    }
    entries
}

pub fn update(state: &mut State, msg: Msg, store: &Bridge, now: Instant) -> Step<Msg> {
    match msg {
        Msg::Query(action) => {
            state.query.perform(&action, now);
            state.search(store)
        }
        Msg::Clear => {
            let (commands_only, _) = state.words();
            state.query = if commands_only {
                Field::new(COMMANDS_ONLY.to_string())
            } else {
                Field::default()
            };
            // The link took the focus with the click; typing goes on in the field.
            Step::effect(Effect::Focus(Move::To(Id::from(QUERY))))
        }
        Msg::Run(id) => {
            state.open = false;
            Step::effect(Effect::Command(id))
        }
        Msg::Open(entry) => {
            state.open = false;
            let entry = entry.into_inner();
            let what = match entry.kind {
                Kind::Collection => tabs::What::Collection { id: entry.id },
                Kind::Environment => tabs::What::Environment { id: entry.id },
                Kind::Folder => tabs::What::Folder { id: entry.id },
                Kind::Request => tabs::What::Request { id: entry.id },
            };
            Step::effect(Effect::Open(tabs::Open {
                what,
                // Chosen by name, so it is not a tab that the next click replaces.
                preview: false,
                rename: false,
                stay: false,
                save: false,
                title: Hidden(entry.name),
                method: entry.method,
            }))
        }
        Msg::Indexed(number, answer) => {
            if !state.jobs.finish(&Work::Index, number) {
                return Step::none();
            }
            match answer {
                Ok(trees) => {
                    let environments = std::mem::take(&mut state.index.environments);
                    state.index = Index {
                        environments,
                        ..index_of(trees.into_inner())
                    };
                    // The recent items came first and waited for their paths.
                    let paths: Vec<Option<String>> = state
                        .recent
                        .iter()
                        .map(|entry| state.path_of(&entry.id))
                        .collect();
                    for (entry, path) in state.recent.iter_mut().zip(paths) {
                        if let Some(path) = path {
                            entry.path = path;
                        }
                    }
                    Step::none()
                }
                Err(error) => Step::effect(Effect::Failed(error)),
            }
        }
        Msg::Environments(number, answer) => {
            if !state.jobs.finish(&Work::Environments, number) {
                return Step::none();
            }
            match answer {
                Ok(found) => {
                    let rows = found.into_inner().list.into_iter();
                    state.index.environments = rows.map(|row| (row.id, row.name)).collect();
                    Step::none()
                }
                Err(error) => Step::effect(Effect::Failed(error)),
            }
        }
        Msg::Recent(number, answer) => {
            if !state.jobs.finish(&Work::Recent, number) {
                return Step::none();
            }
            match answer {
                Ok(rows) => {
                    state.recent = recent_of(rows.into_inner(), |id| state.path_of(id));
                    Step::none()
                }
                Err(error) => Step::effect(Effect::Failed(error)),
            }
        }
        Msg::Found(number, words, answer) => {
            // A letter typed while the store searched has asked again: only the newest
            // answer counts.
            if !state.jobs.finish(&Work::Search, number) {
                return Step::none();
            }
            match answer {
                Ok(hits) => {
                    state.hits = hits.into_inner();
                    state.searched = words.into_inner();
                    Step::none()
                }
                Err(error) => Step::effect(Effect::Failed(error)),
            }
        }
        Msg::Close => {
            state.open = false;
            Step::none()
        }
    }
}

/// What stands at the right of an item: its kind or method, and where it lies.
fn place(entry: &Entry) -> String {
    let kind = match entry.kind {
        Kind::Collection => "Collection",
        Kind::Environment => "Environment",
        Kind::Folder => "Folder",
        Kind::Request => entry.method.as_deref().unwrap_or("Request"),
    };
    if entry.path.is_empty() {
        kind.to_owned()
    } else {
        format!("{kind} · {}", entry.path)
    }
}

/// The box, while it is open. `app.rs` puts it below the header, where it stays while the
/// list changes its length.
pub fn view<'a>(state: &'a State, facts: Facts, deleted: Option<&str>) -> Option<Element<'a, Msg>> {
    if !state.open {
        return None;
    }
    let query = text_field("palette", state.query.edit())
        .id(QUERY)
        .icon(icons::SEARCH)
        .placeholder("Search items, or type > for commands")
        .on_action(|action| Msg::Query(Hidden(action)));
    let lines = state.lines(facts, deleted);
    let can_choose = lines.iter().any(|line| !matches!(line, Line::Heading(_)));
    let (commands_only, typed) = state.words();
    let list: Element<'a, Msg> = if can_choose {
        let mut items: Vec<MenuItem<Msg>> = Vec::with_capacity(lines.len());
        for line in lines {
            let (title, hint) = (line.title(), line.hint());
            match line {
                Line::Heading(_) => {
                    if !items.is_empty() {
                        items.push(MenuItem::Separator);
                    }
                    items.push(heading(title));
                }
                Line::Item(entry) => items.push(action(title, hint, Msg::Open(Hidden(entry)))),
                Line::Command { id, enabled, .. } => {
                    items.push(action(title, hint, Msg::Run(id)).disabled(!enabled));
                }
            }
        }
        search_results(items).width(WIDTH).into()
    } else if typed.is_empty() && !commands_only {
        // Nothing was opened yet, so there is nothing to list before the first letter.
        note(HINT)
    } else if state.waits_for_answer() {
        // The store has not answered yet: no "Nothing matches" for a text that may match.
        note("")
    } else {
        let clear = link("Clear search").id(CLEAR).on_press(Msg::Clear).into();
        let sentence = if commands_only {
            words::no_command_matches(typed)
        } else {
            words::nothing_matches(typed)
        };
        empty_note(sentence, [clear])
    };
    Some(column![query, list].spacing(10).width(WIDTH).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_must_start_a_word_of_the_name() {
        assert!(starts_words("Shop orders", "sho"));
        assert!(starts_words("Shop orders", "ORD sh"));
        assert!(starts_words("user-accounts", "acc"));
        assert!(!starts_words("Shop orders", "hop"));
        assert!(!starts_words("Shop orders", "shop x"));
        assert!(!starts_words("Shop orders", ""));
        assert!(!starts_words("Shop orders", " - "));
    }

    fn entry(name: &str) -> Entry {
        Entry {
            kind: Kind::Request,
            id: "n1".into(),
            name: name.into(),
            method: Some("GET".into()),
            path: "Shop / Orders".into(),
        }
    }

    #[test]
    fn a_request_shows_its_method_and_where_it_lies() {
        assert_eq!(place(&entry("List")), "GET · Shop / Orders");
        let collection = Entry {
            kind: Kind::Collection,
            path: String::new(),
            method: None,
            ..entry("Shop")
        };
        assert_eq!(place(&collection), "Collection");
    }

    #[test]
    fn what_the_user_named_stays_out_of_debug_output() {
        let msg = Msg::Open(Hidden(entry("payroll export")));
        let text = format!("{msg:?}");
        assert!(!text.contains("payroll"), "{text}");
        assert!(!text.contains("Shop"), "{text}");
    }

    fn commands_mode() -> State {
        State {
            query: Field::new(COMMANDS_ONLY.to_string()),
            ..State::default()
        }
    }

    fn command_ids(state: &State) -> Vec<CommandId> {
        let lines = state.lines(Facts::NONE, None);
        let ids = lines.iter().filter_map(|line| match line {
            Line::Command { id, .. } => Some(*id),
            _ => None,
        });
        ids.collect()
    }

    #[test]
    fn the_sign_turns_the_search_into_the_list_of_all_built_commands() {
        // Without the sign the box looks for items only.
        assert!(command_ids(&State::default()).is_empty());
        let ids = command_ids(&commands_mode());
        let mut built: Vec<CommandId> = COMMANDS
            .iter()
            .filter(|command| command.is_built())
            .map(|command| command.id)
            .collect();
        // All in the order of the menus, but not the one that nobody looks for first.
        built.retain(|id| *id != CommandId::About);
        built.push(CommandId::About);
        assert_eq!(ids, built);
        assert!(ids.contains(&CommandId::NewCollection));
        assert!(ids.contains(&CommandId::Import));
        assert!(ids.contains(&CommandId::About));
    }

    #[test]
    fn the_words_after_the_sign_narrow_the_commands() {
        let mut state = commands_mode();
        state.query = Field::new("> close tab".to_owned());
        assert_eq!(command_ids(&state), [CommandId::CloseTab]);
        state.query = Field::new(">zzz".to_owned());
        assert!(state.lines(Facts::NONE, None).is_empty());
    }

    #[test]
    fn a_command_that_cannot_run_now_is_listed_as_disabled() {
        let mut state = commands_mode();
        let enabled = |state: &State, facts, wanted| {
            let lines = state.lines(facts, None);
            lines.into_iter().find_map(|line| match line {
                Line::Command { id, enabled, .. } if id == wanted => Some(enabled),
                _ => None,
            })
        };
        assert_eq!(
            enabled(&state, Facts::NONE, CommandId::CloseTab),
            Some(false)
        );
        assert_eq!(enabled(&state, Facts::TAB, CommandId::CloseTab), Some(true));
        // The box is a dialog, but the commands are those of the window below it.
        assert_eq!(
            enabled(&state, Facts::TAB | Facts::DIALOG, CommandId::CloseTab),
            Some(true)
        );
        // The field of the box has the focus now. Paste is for the field that had it before.
        assert_eq!(enabled(&state, Facts::TEXT, CommandId::Paste), Some(false));
        state.text_before = true;
        assert_eq!(enabled(&state, Facts::NONE, CommandId::Paste), Some(true));
    }
}
