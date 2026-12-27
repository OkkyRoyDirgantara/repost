//! The tab bar, and for every tab its record: which item it shows, its page, and how far the
//! store knows about it.
//!
//! Owner: the tabs author.
//!
//! Rules that hold here and must keep holding:
//! - The strip changes at once; the store follows through calls that are sent in the same
//!   order. A tab that the store refused is taken away again, unless it is a new request or
//!   holds what was typed; those are told again when storage works ([`State::catch_up`]).
//! - A draft goes to the store only between a successful `open_tab` and the close of the
//!   tab ([`Link::Open`]). What was typed before that waits in the record.
//! - A tab without unsaved changes has no draft in the store.
//! - Answers for a tab that is gone, and answers that a newer call overtook, are dropped
//!   ([`Jobs`]).
//! - No way of closing drops changes without the question "Save changes?". "Close others"
//!   and "Close all" ask for one tab after the other ([`State::queue`]).
//! - The list of closed tabs is the one of the store. The strip of the kit keeps none.
//! - Two tabs never show the same item. The name of a tab in the strip is the id of the tab
//!   in the store, so the strip never joins two tabs by itself.
//! - A tab that comes to the screen gets the focus it had, or the first field of its page.
//!   Only the arrow keys of the strip leave the focus in the strip, so that they can go on.
//! - After a start only the tab on the screen has its page. The others are
//!   [`Page::Waiting`], some with unsaved content in [`Record::restored_draft`]. What
//!   happens to an item must reach them as well: a new name, a deletion, a save from
//!   elsewhere, and the answer "Save" to the question.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;

use api_core::error::{AppError, ErrorCode};
use api_core::model::{Collection, Item};
use api_editor::code::Near;
use api_store::{
    CollectionDoc, Draft, ExampleDoc, HistoryEntry, ItemDates, ItemId, NewTab, NodeDoc, Position,
    StoreError, StoreEvent, TabKind, TabRow, Trust, VariableOwner,
};
use api_ui_kit::focus::{self, Move};
use api_ui_kit::icon as icons;
use api_ui_kit::layout::{Element, Fill, boxed, column, row};
use api_ui_kit::model::tabs::{Close, Tab, TabId, Tabs};
use api_ui_kit::model::text::{Action, Field, TextEdit};
use api_ui_kit::tokens::method_label;
use api_ui_kit::widget::button::{icon_button, link};
use api_ui_kit::widget::empty::empty_note;
use api_ui_kit::widget::field::{EditCommand, VarStatus, search_field};
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::later::later;
use api_ui_kit::widget::menu::{MenuItem, action, heading, menu, search_results};
use api_ui_kit::widget::panel::panel;
use api_ui_kit::widget::popover::{Placement, popover, popup};
use api_ui_kit::widget::tabs::{TabCommand, TabEvent, tab_strip};
use api_ui_kit::widget::tooltip::tooltip;
use iced::Task;
use iced::advanced::widget::Id;

use crate::commands::{self, CommandId, Os};
use crate::dialogs::{self, CloseAnswer, ConflictAnswer, Dialog};
use crate::effect::{Effect, Step};
use crate::jobs::Jobs;
use crate::private::Hidden;
use crate::save_request::{self, Outcome, Target};
use crate::store::{self, Bridge};
use crate::variable_box::{Fields, Place, Typing};
use crate::variables::Book;
use crate::{
    environments, page_collection, page_environment, page_example, page_request, request_parts,
    right_panel, trust, variable_table, words,
};

pub const STRIP: &str = "tabs";
pub const NEW: &str = "tabs-new";
pub const ALL: &str = "tabs-all";
/// The search field of the list of open and closed tabs.
pub const SEARCH: &str = "tabs-search";
/// "Clear search" in the list of tabs.
pub const CLEAR_SEARCH: &str = "tabs-clear-search";
/// The width of the list of tabs.
const LIST_WIDTH: f32 = 280.0;

/// The name of a request that was never saved.
pub const UNTITLED: &str = "Untitled request";
/// On a page whose content takes longer than [`api_ui_kit::widget::later::DELAY`].
pub const LOADING: &str = "Loading…";

pub use crate::page_request::NO_RESPONSE;

/// What a tab shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Request {
        id: String,
    },
    Folder {
        id: String,
    },
    Collection {
        id: String,
    },
    /// A request that is not in a collection yet.
    NewRequest,
    /// What was sent once. The tab is no request of a collection until it is saved as one.
    History {
        id: String,
    },
    /// A response that was kept with its request.
    Example {
        id: String,
    },
    Environment {
        id: String,
    },
    /// The variables for every request, by the id that the store keeps them under.
    Globals {
        id: String,
    },
}

/// A wish to show an item in a tab.
#[derive(Debug, Clone)]
pub struct Open {
    pub what: What,
    /// The tab is replaced by the next item that is only looked at.
    pub preview: bool,
    /// The name opens for typing, as after "New request" in the sidebar.
    pub rename: bool,
    /// The keyboard stays where it is, as after Space in the tree. Otherwise it goes to the
    /// page: to where it was there last, or to the first field.
    pub stay: bool,
    /// "Save request" opens as soon as the content is there.
    pub save: bool,
    /// What the tab shows until the item is loaded.
    pub title: Hidden<String>,
    pub method: Option<String>,
}

pub enum Page {
    /// The item is not loaded yet.
    Waiting,
    Request(Box<page_request::State>),
    Collection(Box<page_collection::State>),
    Example(Box<page_example::State>),
    /// An environment or the globals. There is no document: every change is stored at once.
    Environment(Box<page_environment::State>),
    Failed(AppError),
}

#[derive(Debug, Clone)]
pub enum PageMsg {
    Request(page_request::Msg),
    Collection(page_collection::Msg),
    Example(page_example::Msg),
    Environment(page_environment::Msg),
}

impl PageMsg {
    /// What the message means for the names that a field offers.
    pub fn typing(&self, tab: TabId) -> Typing {
        match self {
            Self::Request(msg) => msg.typing(tab),
            Self::Collection(msg) => msg.typing(tab),
            Self::Example(msg) => msg.typing(tab),
            Self::Environment(msg) => msg.typing(tab),
        }
    }
}

/// How far the store knows about the tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    /// `open_tab` is sent and not answered.
    Opening,
    Open,
    /// The store did not take the tab, and the tab stayed because it holds content of its
    /// own. It is told again at the next chance; until then that content is only in memory.
    Refused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Job {
    Open,
    Load,
    Save,
    Dates,
}

/// The lists that are read from the store as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum List {
    Open,
    Closed,
}

/// Where a saved item lives.
struct Home {
    collection: String,
    folder: Option<String>,
}

pub struct Record {
    /// The id of the tab in the store.
    store_id: String,
    kind: TabKind,
    /// The item in the store. `None` for a request that was never saved.
    target: Option<String>,
    base_rev: Option<i64>,
    trust: Trust,
    link: Link,
    page: Page,
    /// The item as it is saved, in the form that the page writes.
    baseline: Option<String>,
    /// What the page of a request can change, as it is saved.
    baseline_key: Option<page_request::DocKey>,
    /// Unsaved content from the last run, until the item is loaded.
    restored_draft: Option<String>,
    /// The content changed while the store did not know the tab yet.
    draft_waits: bool,
    /// The store was given a draft that it may still have. A tab can have one without the
    /// dot: a blank request that is nowhere.
    has_draft: bool,
    /// The preview tab whose place this one took, until the store has taken this one.
    replaced: Option<String>,
    rename_on_load: bool,
    save_on_load: bool,
    close_after_save: bool,
    /// The widget of the page that had the focus last.
    focus: Option<Id>,
    /// The tab came to the screen while the keyboard stayed elsewhere: in the strip for its
    /// arrow keys, in the tree for Space. A page that is still loading must not take the
    /// keyboard when it is there.
    passed_by: bool,
    /// The item is in the trash. Until Undo brings it back, the tab counts as a request
    /// that was never saved.
    deleted: bool,
    home: Option<Home>,
    /// When the item was made and last changed, as the Info view shows it.
    dates: Option<(String, String)>,
}

impl Record {
    /// True if Save has to ask for a place first: a request that was never saved, or whose
    /// item is in the trash.
    fn needs_place(&self) -> bool {
        match self.kind {
            TabKind::Request => self.target.is_none() || self.deleted,
            TabKind::History => true,
            _ => false,
        }
    }

    /// True for a request that is nowhere but in its tab. An entry of the history is safe where
    /// it is, as long as nothing is changed.
    fn never_saved(&self) -> bool {
        self.needs_place() && self.kind != TabKind::History
    }

    /// True for a page with a request, wherever it comes from.
    fn is_request(&self) -> bool {
        is_request(self.kind)
    }

    fn set_baseline(&mut self, text: Option<String>) {
        self.baseline_key = match (self.kind, &text) {
            (kind, Some(text)) if is_request(kind) => page_request::key_of(text),
            _ => None,
        };
        self.baseline = text;
    }

    /// True if saving the page would give the item another name, which the tree shows.
    fn renames_item(&self) -> bool {
        let (Some(name), Some(saved)) = (self.page.name(), &self.baseline) else {
            return false;
        };
        let saved = match self.kind {
            TabKind::Collection => Collection::parse(saved)
                .ok()
                .and_then(|doc| doc.name().map(Cow::into_owned)),
            _ => Item::parse(saved)
                .ok()
                .and_then(|doc| doc.name().map(Cow::into_owned)),
        };
        saved.unwrap_or_default() != name
    }

    /// True if the page holds what is saved. A request page whose changes were all taken
    /// back goes on with the saved document, so the two are the same text again.
    fn is_saved(&mut self, text: &str) -> bool {
        if self.baseline.as_deref() == Some(text) {
            return true;
        }
        match (&mut self.page, &self.baseline, &self.baseline_key) {
            (Page::Request(page), Some(saved), Some(key)) if page.key() == *key => {
                page.adopt_saved(saved);
                true
            }
            _ => false,
        }
    }

    fn page_kind(&self) -> Option<page_collection::Kind> {
        match self.kind {
            TabKind::Collection => Some(page_collection::Kind::Collection),
            TabKind::Folder => Some(page_collection::Kind::Folder),
            _ => None,
        }
    }
}

impl Page {
    /// True if there is a document to look at, change and save.
    fn has_doc(&self) -> bool {
        matches!(
            self,
            Self::Request(_) | Self::Collection(_) | Self::Example(_)
        )
    }

    /// True if the page shows what the tab is for.
    fn is_built(&self) -> bool {
        !matches!(self, Self::Waiting | Self::Failed(_))
    }

    /// The page of a tab that needs nothing from the store before it can be shown.
    fn at_once(kind: TabKind, id: &str, name: &str) -> Option<Self> {
        let page = match kind {
            TabKind::Environment => page_environment::State::environment(id, name),
            TabKind::Globals => page_environment::State::globals(id),
            _ => return None,
        };
        Some(Self::Environment(Box::new(page)))
    }

    /// The document of the page as it would be saved now.
    fn doc_json(&self) -> Option<String> {
        match self {
            Self::Request(page) => Some(page.doc_json()),
            Self::Collection(page) => Some(page.doc_json()),
            Self::Example(page) => Some(page.doc_json()),
            Self::Environment(_) | Self::Waiting | Self::Failed(_) => None,
        }
    }

    fn name(&self) -> Option<String> {
        match self {
            Self::Request(page) => Some(page.name()),
            Self::Collection(page) => Some(page.name()),
            Self::Example(page) => Some(page.name()),
            Self::Environment(page) => Some(page.name().to_owned()),
            Self::Waiting | Self::Failed(_) => None,
        }
    }

    fn method(&self) -> Option<String> {
        match self {
            Self::Request(page) => Some(page.method()),
            _ => None,
        }
    }

    fn is_renaming(&self) -> bool {
        match self {
            Self::Request(page) => page.is_renaming(),
            Self::Collection(page) => page.is_renaming(),
            Self::Example(page) => page.request().is_renaming(),
            Self::Environment(page) => page.is_renaming(),
            Self::Waiting | Self::Failed(_) => false,
        }
    }

    fn owns(&self, tab: TabId, id: &Id) -> bool {
        match self {
            Self::Request(page) => page.owns(tab, id),
            Self::Collection(page) => page.owns(tab, id),
            Self::Example(page) => page.owns(tab, id),
            Self::Environment(page) => page.owns(tab, id),
            Self::Waiting | Self::Failed(_) => false,
        }
    }

    /// The part with a request: of a request or of an example.
    fn request_mut(&mut self) -> Option<&mut page_request::State> {
        match self {
            Self::Request(page) => Some(page),
            Self::Example(page) => Some(page.request_mut()),
            _ => None,
        }
    }

    /// The table of variables, where the page has one.
    fn table(&self) -> Option<&variable_table::State> {
        match self {
            Self::Collection(page) => page.table(),
            Self::Environment(page) => Some(page.table()),
            _ => None,
        }
    }

    fn table_mut(&mut self) -> Option<&mut variable_table::State> {
        match self {
            Self::Collection(page) => page.table_mut(),
            Self::Environment(page) => Some(page.table_mut()),
            _ => None,
        }
    }

    /// True if the item has to be read from the store before the page can be shown. A
    /// read that failed is tried again; an item that is damaged stays damaged.
    fn wants_item(&self) -> bool {
        match self {
            Self::Waiting => true,
            Self::Failed(error) => error.code != DAMAGED,
            _ => false,
        }
    }
}

/// A tab that was closed and can be opened again.
struct Closed {
    store_id: String,
    kind: TabKind,
    title: String,
    method: Option<String>,
    target: Option<String>,
    has_draft: bool,
}

/// How a tab of [`State::recent`] comes to the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recall {
    /// It is open: show it.
    Open(TabId),
    /// It was closed: open it again, by its id in the store.
    Closed(String),
}

/// A tab that was opened at some time, for the start page.
pub struct Recent<'a> {
    pub kind: TabKind,
    pub title: &'a str,
    pub method: Option<&'a str>,
    /// The item of the tab. A request that was never saved has none.
    pub target: Option<&'a str>,
    pub recall: Recall,
}

/// What comes back from the store for a page.
pub enum Loaded {
    Node(NodeDoc),
    Collection(CollectionDoc),
    History(Box<HistoryEntry>),
    Example(ExampleDoc),
    Nothing,
}

/// Where to go after the tab on the screen has been left.
#[derive(Debug, Clone)]
pub enum Switch {
    To(TabId),
    /// To a tab with the arrow keys of the strip: the focus stays in the strip.
    Step(TabId),
    Open(Open),
    /// A new request with this content: "Duplicate".
    Copy(Open, Hidden<String>),
    /// A tab that the store opened again.
    Adopt(Hidden<TabRow>),
}

#[derive(Debug, Clone)]
pub enum Msg {
    Strip(TabEvent),
    /// The `+` of the tab bar.
    New,
    /// The answer to "open a tab", and inside it the item of the tab. The store can have
    /// the tab although its item could not be read.
    Opened(TabId, u64, Result<Read, AppError>),
    /// The answer to a second try to tell the store of a tab.
    ToldAgain(TabId, u64, Result<(), AppError>),
    Loaded(TabId, u64, Result<Hidden<Loaded>, AppError>),
    Saved(TabId, u64, Hidden<String>, Result<i64, AppError>),
    /// A request was saved for the first time, or as a new one. The answer is the request
    /// as it is stored now.
    /// The request as it was stored, and whether it has scripts that stay off in a place
    /// where the others run.
    SavedNew(TabId, u64, Result<(Hidden<NodeDoc>, bool), AppError>),
    Dates(TabId, u64, Result<ItemDates, AppError>),
    CloseAnswer(TabId, CloseAnswer),
    ConflictAnswer(TabId, ConflictAnswer),
    /// The focus of the tab that is being left, then the switch.
    Left(Option<Id>, Switch),
    /// The focus after a message of a page.
    Focused(TabId, Option<Id>),
    /// The answer to a call that matters only when it failed.
    Done(Result<(), AppError>),
    /// The answer to "close a tab", with its id in the store.
    ClosedInStore(String, Result<(), AppError>),
    /// The answer to "throw the unsaved content of this tab away".
    Discarded(TabId, Result<(), AppError>),
    /// The store has the new place of a tab, or not.
    Moved(Result<(), AppError>),
    Synced(u64, Result<Hidden<Vec<TabRow>>, AppError>),
    /// The menu of a tab closed without a choice.
    MenuClosed,
    /// An entry of the menu of a tab.
    Command(TabId, TabCommand),
    /// Opens or closes the list of open and closed tabs.
    List(bool),
    Query(Hidden<Action>),
    ClearQuery,
    /// An open tab was chosen in the list.
    Pick(TabId),
    /// A closed tab was chosen in the list: its id in the store.
    Reopen(String),
    Reopened(Result<Hidden<TabRow>, AppError>),
    ClosedRead(u64, Result<Hidden<Vec<TabRow>>, AppError>),
    /// The dialog "Save request".
    Place(save_request::Msg),
}

/// What came of reading the item of a tab.
pub type Read = Result<Hidden<Loaded>, AppError>;

impl Clone for Loaded {
    fn clone(&self) -> Self {
        match self {
            Self::Node(doc) => Self::Node(doc.clone()),
            Self::Collection(doc) => Self::Collection(doc.clone()),
            Self::History(entry) => Self::History(entry.clone()),
            Self::Example(doc) => Self::Example(doc.clone()),
            Self::Nothing => Self::Nothing,
        }
    }
}

#[derive(Default)]
pub struct State {
    strip: Tabs,
    records: HashMap<TabId, Record>,
    jobs: Jobs<(TabId, Job)>,
    lists: Jobs<List>,
    /// The tab whose menu is open.
    menu: Option<TabId>,
    /// The search text of the list of open and closed tabs, while that list is open.
    list: Option<Field>,
    /// The closed tabs of the store, newest first.
    closed: Vec<Closed>,
    /// Tabs that this run closed, by their id in the store. An older reading of the open
    /// tabs may still name them.
    gone: HashSet<String>,
    /// Tabs that closed here while storage could not write it down, by their id in the
    /// store. Without another word it would bring them back at the next start.
    unclosed: Vec<String>,
    /// "Close others" and "Close all": the tabs that still need the question.
    queue: Vec<TabId>,
    /// The dialog "Save request", while it is open.
    place: Option<save_request::State>,
}

fn done(answer: Result<(), AppError>) -> Msg {
    Msg::Done(answer)
}

fn close_in_store(store_id: String, store: &Bridge) -> Task<Msg> {
    let reply = store.handle().close_tab(store_id.clone(), false);
    store::ask(reply, move |answer| Msg::ClosedInStore(store_id, answer))
}

fn read<Doc>(answer: Result<Doc, StoreError>, wrap: impl FnOnce(Doc) -> Loaded) -> Read {
    answer.map(wrap).map(Hidden).map_err(Into::into)
}

/// The text of a stored document in the form that a page writes, so the two can be compared.
fn canonical(kind: TabKind, doc: &str) -> Option<String> {
    match kind {
        TabKind::Collection => page_collection::canonical(page_collection::Kind::Collection, doc),
        TabKind::Folder => page_collection::canonical(page_collection::Kind::Folder, doc),
        TabKind::Example => page_example::canonical(doc),
        _ => Item::parse(doc).ok().map(|item| item.to_json()),
    }
}

fn is_request(kind: TabKind) -> bool {
    matches!(kind, TabKind::Request | TabKind::History)
}

/// The name and the method that a tab of the store shows before its item is loaded.
fn title_of(row: &TabRow) -> (String, Option<String>) {
    let draft = row.draft.as_ref().map(|draft| draft.doc.as_str());
    let drafted = draft
        .filter(|_| row.kind != TabKind::Collection)
        .and_then(|doc| Item::parse(doc).ok());
    let target = row.target.as_ref();
    // The name of a collection is in another place of its document.
    let drafted_name = match row.kind {
        TabKind::Collection => draft
            .and_then(|doc| Collection::parse(doc).ok())
            .and_then(|doc| doc.name().map(|name| name.into_owned())),
        _ => drafted
            .as_ref()
            .and_then(|item| item.name().map(|name| name.into_owned())),
    };
    if row.kind == TabKind::Globals {
        return (environments::GLOBALS.to_owned(), None);
    }
    let title = drafted_name
        .or_else(|| target.and_then(|target| target.name.clone()))
        .unwrap_or_else(|| UNTITLED.to_owned());
    let method = is_request(row.kind).then(|| {
        drafted
            .as_ref()
            .and_then(|item| item.method().map(|method| method.into_owned()))
            .or_else(|| target.and_then(|target| target.method.clone()))
            .unwrap_or_else(|| api_core::model::DEFAULT_METHOD.to_owned())
    });
    (title, method)
}

fn new_request() -> Page {
    let doc = Item::new_request(&api_store::new_id(), UNTITLED);
    Page::Request(Box::new(page_request::State::new(doc)))
}

/// True if the item of the tab is in the trash or gone for good.
fn target_is_gone(row: &TabRow) -> bool {
    // The store tells nothing about an entry of the history here. Reading it does.
    row.kind != TabKind::History
        && row.target_id.is_some()
        && row.target.as_ref().is_none_or(|target| target.deleted)
}

impl State {
    /// The tabs of the last run, in their order, with the same tab active, and the tabs
    /// that can be opened again. The first tab gets the number `first`.
    pub fn restore(first: u64, rows: &[TabRow], closed: &[TabRow]) -> Self {
        let mut state = Self {
            strip: Tabs::numbered_from(first),
            ..Self::default()
        };
        let mut active = None;
        for row in rows {
            let Some(tab) = state.adopt(row) else {
                continue;
            };
            if row.is_active {
                active = Some(tab);
            }
        }
        if let Some(active) = active {
            state.strip.activate(active);
        }
        state.set_closed(closed);
        state
    }

    /// Puts a tab of the store into the strip, after the active one, and makes it active.
    fn adopt(&mut self, row: &TabRow) -> Option<TabId> {
        let draft = row.draft.as_ref().map(|draft| draft.doc.clone());
        let (title, method) = title_of(row);
        // The strip holds one preview tab at most.
        let deleted = target_is_gone(row);
        // A request in the trash is nowhere but in its tab, also when the app was killed
        // before the store had it as unsaved content.
        let only_here = deleted && row.kind == TabKind::Request;
        // A request that is nowhere always has a draft, also when nothing was typed yet.
        let nowhere = only_here || row.target_id.is_none();
        let unsaved = match &draft {
            Some(draft) => {
                let blank = || page_request::State::parse(draft).is_ok_and(|page| page.is_blank());
                !(nowhere && blank())
            }
            None => only_here,
        };
        let preview =
            row.is_preview && !unsaved && !self.strip.list().iter().any(|tab| tab.preview);
        let tab = self.strip.open(&row.id, &title, method.as_deref(), preview);
        if unsaved {
            self.strip.set_dirty(tab, true);
            // Saved from somewhere else while this tab had changes of its own.
            let stored = row.target.as_ref().map(|target| target.rev);
            if !deleted && row.base_rev.is_some() && stored.is_some() && stored != row.base_rev {
                self.strip.set_conflict(tab, true);
            }
        }
        // A request that was never saved lives in its draft alone.
        let page = match (&row.target_id, &draft) {
            (None, Some(doc)) => match page_request::State::parse(doc) {
                Ok(page) => Page::Request(Box::new(page)),
                Err(_) => Page::Failed(damaged()),
            },
            // The app was killed before the first draft of a new request was on disk.
            (None, None) if row.kind == TabKind::Request => new_request(),
            (None, None) => Page::Failed(damaged()),
            (Some(id), _) => Page::at_once(row.kind, id, &title).unwrap_or(Page::Waiting),
        };
        let has_draft = draft.is_some();
        // A page that shows the draft already must not go back to it later.
        let restored_draft = draft.filter(|_| !page.has_doc());
        self.records.insert(
            tab,
            Record {
                store_id: row.id.clone(),
                kind: row.kind,
                target: row.target_id.clone(),
                base_rev: row.base_rev,
                trust: row.draft.as_ref().map_or(Trust::Trusted, |d| d.trust),
                link: Link::Open,
                page,
                baseline: None,
                baseline_key: None,
                has_draft,
                replaced: None,
                restored_draft,
                draft_waits: false,
                rename_on_load: false,
                save_on_load: false,
                close_after_save: false,
                focus: None,
                passed_by: false,
                deleted,
                home: None,
                dates: None,
            },
        );
        Some(tab)
    }

    /// Takes the closed tabs of the store as they are now.
    fn set_closed(&mut self, rows: &[TabRow]) {
        self.closed = rows
            .iter()
            // A tab without content whose item is gone has nothing to open again. The tab
            // of a folder or collection in the trash comes back with Undo, not from here.
            .filter(|row| {
                let has_item = row.target_id.is_some() && !target_is_gone(row);
                has_item || (row.kind == TabKind::Request && row.draft.is_some())
            })
            .filter(|row| {
                !self
                    .records
                    .values()
                    .any(|record| record.store_id == row.id)
            })
            .map(|row| {
                let (title, method) = title_of(row);
                Closed {
                    store_id: row.id.clone(),
                    kind: row.kind,
                    title,
                    method,
                    target: row.target_id.clone(),
                    has_draft: row.draft.is_some(),
                }
            })
            .collect();
    }

    fn read_closed(&mut self, store: &Bridge) -> Task<Msg> {
        let number = self.lists.start(List::Closed);
        store::ask(
            store.handle().closed_tabs(store.workspace()),
            move |answer| Msg::ClosedRead(number, answer.map(Hidden)),
        )
    }

    fn read_open(&mut self, store: &Bridge) -> Task<Msg> {
        let number = self.lists.start(List::Open);
        store::ask(store.handle().tabs(store.workspace()), move |answer| {
            Msg::Synced(number, answer.map(Hidden))
        })
    }

    /// The closed tabs that the list offers, newest first. A tab whose item is open again
    /// in another tab is left out, unless it still holds unsaved content.
    fn offered(&self) -> impl Iterator<Item = &Closed> {
        self.closed.iter().filter(|closed| {
            closed.has_draft
                || closed
                    .target
                    .as_deref()
                    .is_none_or(|target| self.tab_of(target).is_none())
        })
    }

    pub fn strip(&self) -> &Tabs {
        &self.strip
    }

    pub fn active(&self) -> Option<TabId> {
        self.strip.active()
    }

    pub fn is_empty(&self) -> bool {
        self.strip.list().is_empty()
    }

    pub fn page(&self, tab: TabId) -> Option<&Page> {
        self.records.get(&tab).map(|record| &record.page)
    }

    /// The request page of the active tab.
    pub fn active_request(&self) -> Option<&page_request::State> {
        match self.page(self.active()?)? {
            Page::Request(page) => Some(page.as_ref()),
            _ => None,
        }
    }

    /// What a send needs of a tab: its id in the store and the request as it is on the page.
    pub fn to_send(&self, tab: TabId) -> Option<(&str, &api_core::model::Item)> {
        let record = self.records.get(&tab)?;
        match &record.page {
            Page::Request(page) => Some((&record.store_id, page.doc())),
            _ => None,
        }
    }

    /// The document of a tab whose authorization can get a token, and its id in the store.
    pub fn for_token(&self, tab: TabId) -> Option<(&str, String)> {
        let record = self.records.get(&tab)?;
        match &record.page {
            Page::Request(_) | Page::Collection(_) => {
                Some((&record.store_id, record.page.doc_json()?))
            }
            _ => None,
        }
    }

    /// The page of a tab with a request.
    pub fn request(&self, tab: TabId) -> Option<&page_request::State> {
        match &self.records.get(&tab)?.page {
            Page::Request(page) => Some(page),
            _ => None,
        }
    }

    /// The page of the active tab, to change it.
    fn active_request_mut(&mut self) -> Option<(TabId, &mut Record)> {
        let tab = self.active()?;
        self.records.get_mut(&tab).map(|record| (tab, record))
    }

    /// Runs a command of the Edit menu in an editor of the page, if one has the keyboard.
    pub fn perform(&mut self, command: EditCommand) -> Option<Step<(TabId, PageMsg)>> {
        let (tab, record) = self.active_request_mut()?;
        let step = match &mut record.page {
            Page::Request(page) => page.perform(tab, command)?.map(PageMsg::Request),
            Page::Example(page) => page.perform(tab, command)?.map(PageMsg::Example),
            Page::Collection(page) => page.perform(tab, command)?.map(PageMsg::Collection),
            _ => return None,
        };
        Some(step.map(move |msg| (tab, msg)))
    }

    /// The colors of the window, for the editors of the pages.
    pub fn set_dark(&mut self, dark: bool) {
        for record in self.records.values_mut() {
            match &mut record.page {
                Page::Request(page) => page.parts_mut().set_dark(dark),
                Page::Example(page) => page.set_dark(dark),
                Page::Collection(page) => page.set_dark(dark),
                _ => {}
            }
        }
    }

    // ---- variables ----

    /// The collection whose variables the page of this tab can use.
    pub fn collection_of(&self, tab: TabId) -> Option<&str> {
        let record = self.records.get(&tab)?;
        if record.kind == TabKind::Collection {
            return record.target.as_deref();
        }
        let home = record.home.as_ref().filter(|_| !record.deleted)?;
        Some(&home.collection)
    }

    /// The variables that the page on the screen shows as a table.
    pub fn shown_table(&self) -> Option<&VariableOwner> {
        let page = self.page(self.active()?)?;
        page.table().map(variable_table::State::owner)
    }

    /// The tables of the pages follow what is known about their variables.
    pub fn follow_variables(&mut self, book: &Book) {
        for record in self.records.values_mut() {
            if let Some(table) = record.page.table_mut() {
                table.follow(book);
            }
        }
    }

    /// The names of the environments as their list has them.
    pub fn follow_environments(&mut self, list: &environments::State) {
        for (tab, record) in &mut self.records {
            let row = record.target.as_deref().and_then(|id| list.get(id));
            if let (TabKind::Environment, Some(row)) = (record.kind, row) {
                if let Page::Environment(page) = &mut record.page {
                    page.set_name(&row.name);
                }
                if self
                    .strip
                    .get(*tab)
                    .is_some_and(|tab| tab.title != row.name)
                {
                    self.strip.retitle(*tab, &row.name, None);
                }
            }
        }
    }

    /// How the editors of this tab colour their variables.
    pub fn set_variables(
        &mut self,
        tab: TabId,
        stamp: u64,
        judge: impl Fn(&str) -> VarStatus + Send + Sync + 'static,
    ) {
        let page = self.records.get_mut(&tab).map(|record| &mut record.page);
        if let Some(page) = page.and_then(Page::request_mut) {
            page.parts_mut().set_variables(stamp, judge);
        }
    }

    /// The text in the field with this widget, on the page of this tab.
    pub fn text(&self, tab: TabId, id: &Id) -> Option<&TextEdit> {
        match self.page(tab)? {
            Page::Request(page) => page.text(tab, id),
            Page::Collection(page) => page.text(tab, id),
            Page::Example(page) => page.text(tab, id),
            Page::Environment(page) => page.text(tab, id),
            Page::Waiting | Page::Failed(_) => None,
        }
    }

    /// The message that does this in the field with this widget, as if the user did.
    pub fn field_message(&self, tab: TabId, id: &Id, action: Action) -> Option<PageMsg> {
        match self.page(tab)? {
            Page::Request(page) => page.message(tab, id, action).map(PageMsg::Request),
            Page::Collection(page) => page.message(tab, id, action).map(PageMsg::Collection),
            Page::Example(page) => page.message(tab, id, action).map(PageMsg::Example),
            Page::Environment(page) => page.message(tab, id, action).map(PageMsg::Environment),
            Page::Waiting | Page::Failed(_) => None,
        }
    }

    /// The message that puts a text in the place of a part of these lines of an editor.
    pub fn editor_message(
        &self,
        place: &Place,
        near: &Arc<Near>,
        range: Range<usize>,
        text: String,
    ) -> Option<PageMsg> {
        let replace = |parts: &request_parts::State| {
            let slot = parts.slot_of(&place.field)?;
            Some(request_parts::Msg::Replace(
                slot,
                Arc::clone(near),
                range,
                Hidden(text),
            ))
        };
        match self.page(place.tab)? {
            Page::Request(page) => {
                let msg = replace(page.parts())?;
                Some(PageMsg::Request(page_request::Msg::Parts(msg)))
            }
            Page::Example(page) => {
                let msg = replace(page.parts())?;
                let msg = page_request::Msg::Parts(msg);
                Some(PageMsg::Example(page_example::Msg::Request(msg)))
            }
            Page::Collection(_) | Page::Environment(_) | Page::Waiting | Page::Failed(_) => None,
        }
    }

    /// A message for the form of the authorization on the page of this tab.
    pub fn auth_message(&self, tab: TabId, msg: crate::auth_form::Msg) -> Option<PageMsg> {
        let parts = |msg| page_request::Msg::Parts(crate::request_parts::Msg::Auth(msg));
        Some(match self.page(tab)? {
            Page::Request(_) => PageMsg::Request(parts(msg)),
            Page::Example(_) => PageMsg::Example(page_example::Msg::Request(parts(msg))),
            Page::Collection(_) => PageMsg::Collection(page_collection::Msg::Auth(msg)),
            _ => return None,
        })
    }

    /// What a send would add may be another thing now, on every page.
    pub fn ask_previews(&mut self, now: Instant) {
        for record in self.records.values_mut() {
            if let Page::Request(page) = &mut record.page {
                page.parts_mut().ask_preview(now);
            }
        }
    }

    /// True while the page on the screen waits to ask what a send would add.
    pub fn waits_for_preview(&self) -> bool {
        self.active_request()
            .is_some_and(|page| page.parts().waits_for_preview())
    }

    /// The tab whose preview has to be asked for now, once.
    pub fn take_preview(&mut self, now: Instant) -> Option<TabId> {
        let (tab, record) = self.active_request_mut()?;
        let Page::Request(page) = &mut record.page else {
            return None;
        };
        page.parts_mut().take_preview(now).then_some(tab)
    }

    /// Certificates are not checked for the request of this tab any more.
    pub fn verify_off(&mut self, tab: TabId, store: &mut Bridge) -> Step<Msg> {
        if let Some(record) = self.records.get_mut(&tab)
            && let Page::Request(page) = &mut record.page
        {
            page.verify_off();
        }
        self.edited(tab, store)
    }

    /// The id of the item that the tab shows: of the tree or of the environments.
    pub fn target(&self, tab: TabId) -> Option<&str> {
        let record = self.records.get(&tab)?;
        record
            .target
            .as_deref()
            .filter(|_| record.kind != TabKind::History)
    }

    /// The request in the store that this tab shows as it is there, for a new example.
    pub fn saved_request(&self, tab: TabId) -> Option<&str> {
        let record = self.records.get(&tab)?;
        let is_saved = record.kind == TabKind::Request && !record.needs_place();
        record.target.as_deref().filter(|_| is_saved)
    }

    pub fn kind(&self, tab: TabId) -> Option<TabKind> {
        self.records.get(&tab).map(|record| record.kind)
    }

    /// Whether the scripts in what the tab holds may run, as far as the tab knows: what lies
    /// above it in the tree is not looked at.
    pub fn is_untrusted(&self, tab: TabId) -> bool {
        let record = self.records.get(&tab);
        record.is_some_and(|record| record.trust == Trust::Untrusted)
    }

    /// True for a tab with an entry of the history.
    pub fn is_history(&self, tab: TabId) -> bool {
        let record = self.records.get(&tab);
        record.is_some_and(|record| record.kind == TabKind::History)
    }

    /// The tab that shows this item.
    fn tab_of(&self, target: &str) -> Option<TabId> {
        self.records
            .iter()
            .find(|(_, record)| record.target.as_deref() == Some(target))
            .map(|(tab, _)| *tab)
    }

    /// True if Save has something to do: content to write, or a place to ask for.
    pub fn can_save(&self, tab: TabId) -> bool {
        let Some(record) = self.records.get(&tab) else {
            return false;
        };
        let changed = self
            .strip
            .get(tab)
            .is_some_and(|tab| tab.dirty || tab.conflict);
        record.page.has_doc()
            && (changed || record.needs_place())
            && !self.jobs.is_running(&(tab, Job::Save))
    }

    /// The numbers of the tabs from left to right.
    pub fn order(&self) -> Vec<TabId> {
        self.strip.list().iter().map(|tab| tab.id).collect()
    }

    /// The closed tabs that can be opened again, newest first: their titles.
    pub fn closed_titles(&self) -> Vec<&str> {
        self.offered().map(|closed| closed.title.as_str()).collect()
    }

    /// The tabs that were opened at some time: the open ones in the order of the bar, then
    /// the closed ones that can be opened again, from the newest.
    pub fn recent(&self) -> Vec<Recent<'_>> {
        let open = self.strip.list().iter().filter_map(|tab| {
            let record = self.records.get(&tab.id)?;
            Some(Recent {
                kind: record.kind,
                title: tab.title.as_str(),
                method: tab.method.as_deref(),
                target: record.target.as_deref(),
                recall: Recall::Open(tab.id),
            })
        });
        let closed = self.offered().map(|closed| Recent {
            kind: closed.kind,
            title: closed.title.as_str(),
            method: closed.method.as_deref(),
            target: closed.target.as_deref(),
            recall: Recall::Closed(closed.store_id.clone()),
        });
        open.chain(closed).collect()
    }

    /// The tab that waits for the answer of "Save request".
    pub fn place_tab(&self) -> Option<TabId> {
        self.place.as_ref().map(save_request::State::tab)
    }

    /// True if a closed tab can be opened again.
    pub fn has_closed(&self) -> bool {
        self.offered().next().is_some()
    }

    /// True while the dialog "Save request" is open.
    pub fn asks_place(&self) -> bool {
        self.place.is_some()
    }

    /// Where the focus goes when the dialog "Save request" opens.
    pub fn dialog_focus(&self) -> Option<Move> {
        self.place
            .as_ref()
            .map(|_| Move::To(Id::from(save_request::NAME)))
    }

    /// True while the list of open and closed tabs is open.
    pub fn list_is_open(&self) -> bool {
        self.list.is_some()
    }

    /// What the Info view of the right panel tells about the active tab. `path` are the
    /// names from the collection down to the item, as the tree has them.
    pub fn info<'a>(&'a self, path: &[&'a str]) -> Option<right_panel::Info<'a>> {
        let tab = self.strip.get(self.active()?)?;
        let record = self.records.get(&tab.id)?;
        let from_history = record.kind == TabKind::History;
        let in_sidebar_tree = !matches!(record.kind, TabKind::Environment | TabKind::Globals);
        let in_tree = record.target.is_some() && !record.deleted && !from_history;
        let dates = record.dates.as_ref().filter(|_| in_tree);
        Some(right_panel::Info {
            kind: match record.kind {
                TabKind::History => "Request",
                TabKind::Folder => "Folder",
                TabKind::Collection => "Collection",
                TabKind::Example => "Example",
                TabKind::Environment => "Environment",
                TabKind::Globals => "Globals",
                TabKind::Request => "Request",
            },
            name: &tab.title,
            state: match (
                record.target.is_some(),
                record.deleted,
                tab.conflict,
                tab.dirty,
            ) {
                _ if from_history => "From the history",
                _ if !in_sidebar_tree => page_environment::SAVED,
                (false, ..) => "Not saved yet",
                (true, true, ..) => "Deleted",
                (true, false, true, _) => "Changed somewhere else",
                (true, false, false, true) => "Unsaved changes",
                (true, false, false, false) => "Saved",
            },
            id: record.target.as_deref().filter(|_| in_tree),
            location: in_sidebar_tree.then(|| path[..path.len().saturating_sub(1)].to_vec()),
            created: dates.map(|(created, _)| created.as_str()),
            changed: dates.map(|(_, changed)| changed.as_str()),
        })
    }

    // ---- showing ----

    /// Leaves the tab on the screen, remembering where its focus was, then goes on.
    pub fn switch(&mut self, to: Switch, store: &mut Bridge) -> Step<Msg> {
        if self.active().is_none() {
            return self.arrive(to, store);
        }
        Step::task(focus::current().map(move |focused| Msg::Left(focused, to.clone())))
    }

    fn arrive(&mut self, to: Switch, store: &mut Bridge) -> Step<Msg> {
        match to {
            Switch::To(tab) | Switch::Step(tab) => {
                if self.strip.get(tab).is_none() {
                    return Step::none();
                }
                self.strip.activate(tab);
                let step = self.activate_in_store(tab, store);
                if matches!(to, Switch::Step(_)) {
                    return step.join(self.pass_by(tab, store));
                }
                step.join(self.show(tab, store))
            }
            Switch::Open(open) => self.open(open, None, store),
            Switch::Copy(open, doc) => self.open(open, Some(doc.into_inner()), store),
            Switch::Adopt(row) => {
                if self
                    .records
                    .values()
                    .any(|record| record.store_id == row.id)
                {
                    return Step::none();
                }
                let Some(tab) = self.adopt(&row) else {
                    return Step::none();
                };
                // The store put it at the end of the bar and made it the active one. Said
                // again, because another tab may have been opened while the answer was on its
                // way, and for the store that one is in front.
                let last = self.strip.list().len().saturating_sub(1);
                self.strip.move_to(tab, last);
                Step::task(self.read_closed(store))
                    .join(self.show(tab, store))
                    .join(self.activate_in_store(tab, store))
            }
        }
    }

    fn activate_in_store(&self, tab: TabId, store: &Bridge) -> Step<Msg> {
        match self.records.get(&tab) {
            Some(record) => Step::task(store::ask(
                store.handle().activate_tab(record.store_id.clone()),
                done,
            )),
            None => Step::none(),
        }
    }

    /// The tab is on the screen now: load its item if needed, and give it the focus it had.
    pub fn show(&mut self, tab: TabId, store: &Bridge) -> Step<Msg> {
        if let Some(record) = self.records.get_mut(&tab) {
            record.passed_by = false;
        }
        self.bring(tab, store).join(self.focus_page(tab))
    }

    /// The person went on with the keyboard somewhere else while the page of the tab on the
    /// screen is still on its way: it does not take the keyboard when it comes. What is typed
    /// must not end in its URL.
    pub fn keyboard_went_on(&mut self) {
        let active = self.active();
        if let Some(record) = active.and_then(|tab| self.records.get_mut(&tab))
            && matches!(record.page, Page::Waiting)
        {
            record.passed_by = true;
        }
    }

    /// The tab is on the screen, and the keyboard stays where the person left it, also when
    /// the page is there only later.
    fn pass_by(&mut self, tab: TabId, store: &Bridge) -> Step<Msg> {
        if let Some(record) = self.records.get_mut(&tab) {
            record.passed_by = true;
        }
        self.bring(tab, store)
    }

    /// Like [`Self::show`], but the focus stays where it is.
    fn bring(&mut self, tab: TabId, store: &Bridge) -> Step<Msg> {
        Step::task(self.load_missing(tab, store)).and(self.scroll_page(tab))
    }

    /// Reads the item of a tab that has no page yet. The tab need not be on the screen.
    fn load_missing(&mut self, tab: TabId, store: &Bridge) -> Task<Msg> {
        let Some(record) = self.records.get(&tab) else {
            return Task::none();
        };
        let (kind, target) = (record.kind, record.target.clone());
        let on_its_way =
            self.jobs.is_running(&(tab, Job::Load)) || self.jobs.is_running(&(tab, Job::Open));
        match target {
            Some(target) if record.page.wants_item() && !on_its_way => {
                self.load(tab, kind, target, store)
            }
            _ => Task::none(),
        }
    }

    /// Closes the menu of the tab bar or of the page on the screen that is open, if there is
    /// one. Returns what opened it, or `None` inside if that has the keyboard still.
    pub fn close_menus(&mut self) -> Option<Option<Id>> {
        let list = self.list.take().map(|_| Some(Id::from(ALL)));
        let menu = self.menu.take().map(|_| None);
        let page = self.active().and_then(|tab| self.records.get_mut(&tab));
        let page = match page.and_then(|record| record.page.request_mut()) {
            Some(page) => {
                let methods = page.chooses_method();
                let open = methods || page.has_menu();
                page.close_menus();
                open.then(|| methods.then(|| Id::from(page_request::METHOD)))
            }
            None => None,
        };
        list.or(menu).or(page)
    }

    /// The tab on the screen is left: a menu of its page must not wait there, open and
    /// without the keyboard, until the user comes back.
    fn leave(&mut self) {
        let active = self.active();
        if let Some(record) = active.and_then(|tab| self.records.get_mut(&tab))
            && let Some(page) = record.page.request_mut()
        {
            page.close_menus();
        }
    }

    /// Puts the scroll areas of the page back where they were.
    fn scroll_page(&self, tab: TabId) -> Task<Msg> {
        match self.records.get(&tab).map(|record| &record.page) {
            Some(Page::Request(page)) => page.restore().discard(),
            Some(Page::Collection(page)) => page.restore().discard(),
            Some(Page::Example(page)) => page.restore().discard(),
            Some(Page::Environment(page)) => page.restore().discard(),
            _ => Task::none(),
        }
    }

    fn load(&mut self, tab: TabId, kind: TabKind, target: String, store: &Bridge) -> Task<Msg> {
        let number = self.jobs.start((tab, Job::Load));
        let handle = store.handle();
        match kind {
            TabKind::Collection => store::ask(handle.load_collection(target), move |answer| {
                Msg::Loaded(tab, number, answer.map(Loaded::Collection).map(Hidden))
            }),
            TabKind::History => store::ask(handle.history_entry(target), move |answer| {
                Msg::Loaded(
                    tab,
                    number,
                    answer
                        .map(|entry| Loaded::History(Box::new(entry)))
                        .map(Hidden),
                )
            }),
            TabKind::Example => store::ask(handle.load_example(target), move |answer| {
                Msg::Loaded(tab, number, answer.map(Loaded::Example).map(Hidden))
            }),
            _ => store::ask(handle.load_node(target), move |answer| {
                Msg::Loaded(tab, number, answer.map(Loaded::Node).map(Hidden))
            }),
        }
    }

    /// Asks when the item of the tab was made and changed, for the Info view.
    fn read_dates(&mut self, tab: TabId, store: &Bridge) -> Task<Msg> {
        let Some(record) = self.records.get(&tab) else {
            return Task::none();
        };
        let Some(target) = record
            .target
            .clone()
            .filter(|_| !matches!(record.kind, TabKind::History | TabKind::Globals))
        else {
            return Task::none();
        };
        let item = match record.kind {
            TabKind::Collection => ItemId::Collection(target),
            TabKind::Example => ItemId::Example(target),
            TabKind::Environment => ItemId::Environment(target),
            _ => ItemId::Node(target),
        };
        let number = self.jobs.start((tab, Job::Dates));
        store::ask(store.handle().item_dates(item), move |answer| {
            Msg::Dates(tab, number, answer)
        })
    }

    /// The focus of a page that just appeared: where it was, or the first field.
    fn focus_page(&self, tab: TabId) -> Step<Msg> {
        let Some(record) = self.records.get(&tab) else {
            return Step::none();
        };
        let first = match &record.page {
            Page::Request(page) => Some(page.first_focus()),
            // The page of a collection takes the focus only for a name that waits to be
            // typed: opened from the tree, the keyboard stays in the tree.
            Page::Collection(page) => page.first_focus(),
            Page::Example(page) => Some(page.request().first_focus()),
            Page::Environment(page) => page.first_focus(),
            Page::Waiting | Page::Failed(_) => None,
        };
        // A new name that waits to be typed comes before what the tab remembers.
        let to = if record.page.is_renaming() {
            first
        } else {
            record.focus.clone().or(first)
        };
        match to {
            Some(to) => Step::effect(Effect::Focus(Move::To(to))),
            None => Step::none(),
        }
    }

    /// Opens a tab for an item, or goes to the tab that shows it already. `copy` is the
    /// content of a new request that starts as a copy.
    fn open(&mut self, open: Open, copy: Option<String>, store: &mut Bridge) -> Step<Msg> {
        let (kind, target) = match &open.what {
            What::Request { id } => (TabKind::Request, Some(id.clone())),
            What::Folder { id } => (TabKind::Folder, Some(id.clone())),
            What::Collection { id } => (TabKind::Collection, Some(id.clone())),
            What::NewRequest => (TabKind::Request, None),
            What::History { id } => (TabKind::History, Some(id.clone())),
            What::Example { id } => (TabKind::Example, Some(id.clone())),
            What::Environment { id } => (TabKind::Environment, Some(id.clone())),
            What::Globals { id } => (TabKind::Globals, Some(id.clone())),
        };

        // The item is open already: go there.
        if let Some(tab) = target.as_deref().and_then(|target| self.tab_of(target)) {
            let mut step = Step::none();
            if !open.preview && self.strip.get(tab).is_some_and(|t| t.preview) {
                step = self.keep(tab, store);
            }
            self.strip.activate(tab);
            step = step.join(self.activate_in_store(tab, store));
            if open.save {
                return step.join(self.show(tab, store)).join(self.save(tab, store));
            }
            return step.join(if open.stay {
                self.pass_by(tab, store)
            } else {
                self.show(tab, store)
            });
        }

        let mut new = NewTab::new(store.workspace(), kind);
        let old_preview = self.strip.list().iter().find(|t| t.preview).map(|t| t.id);
        let tab = self
            .strip
            .open(&new.id, &open.title, open.method.as_deref(), open.preview);
        // The strip put the new tab in the place of the preview tab.
        let replaced = old_preview
            .filter(|old| self.strip.get(*old).is_none())
            .and_then(|old| self.forget(old, store));
        new.target_id = target.clone();
        new.is_preview = open.preview;
        new.replaces = replaced.map(|record| record.store_id);
        let new_replaces = new.replaces.clone();
        new.position = self.position_of(tab);

        // Sent now, in this order; the task only waits for the answers.
        let handle = store.handle();
        let store_id = new.id.clone();
        let opened = handle.open_tab(new);
        let is_copy = copy.is_some();
        let page = match (&open.what, copy) {
            (What::NewRequest, Some(doc)) => match page_request::State::parse(&doc) {
                Ok(page) => Page::Request(Box::new(page)),
                Err(_) => Page::Failed(damaged()),
            },
            (What::NewRequest, None) => new_request(),
            (What::Environment { id } | What::Globals { id }, _) => {
                let mut page = Page::at_once(kind, id, &open.title).unwrap_or(Page::Waiting);
                if let (true, Page::Environment(page)) = (open.rename, &mut page) {
                    page.start_rename(Instant::now());
                }
                page
            }
            _ => Page::Waiting,
        };
        let number = self.jobs.start((tab, Job::Open));
        let task = match (kind, target.clone()) {
            (TabKind::Collection, Some(id)) => {
                let loaded = handle.load_collection(id);
                Task::perform(
                    async move {
                        opened.await?;
                        Ok::<_, StoreError>(read(loaded.await, Loaded::Collection))
                    },
                    move |answer| Msg::Opened(tab, number, answer.map_err(Into::into)),
                )
            }
            (TabKind::History, Some(id)) => {
                let loaded = handle.history_entry(id);
                Task::perform(
                    async move {
                        opened.await?;
                        Ok::<_, StoreError>(read(loaded.await, |entry| {
                            Loaded::History(Box::new(entry))
                        }))
                    },
                    move |answer| Msg::Opened(tab, number, answer.map_err(Into::into)),
                )
            }
            (TabKind::Example, Some(id)) => {
                let loaded = handle.load_example(id);
                Task::perform(
                    async move {
                        opened.await?;
                        Ok::<_, StoreError>(read(loaded.await, Loaded::Example))
                    },
                    move |answer| Msg::Opened(tab, number, answer.map_err(Into::into)),
                )
            }
            (TabKind::Environment | TabKind::Globals, _) | (_, None) => {
                store::ask(opened, move |answer| {
                    Msg::Opened(tab, number, answer.map(|()| Ok(Hidden(Loaded::Nothing))))
                })
            }
            (_, Some(id)) => {
                let loaded = handle.load_node(id);
                Task::perform(
                    async move {
                        opened.await?;
                        Ok::<_, StoreError>(read(loaded.await, Loaded::Node))
                    },
                    move |answer| Msg::Opened(tab, number, answer.map_err(Into::into)),
                )
            }
        };
        self.records.insert(
            tab,
            Record {
                store_id,
                kind,
                target: target.clone(),
                base_rev: None,
                trust: Trust::Trusted,
                link: Link::Opening,
                page,
                baseline: None,
                baseline_key: None,
                restored_draft: None,
                // A request that was never saved exists only as a draft, so it gets one
                // as soon as the store knows the tab.
                draft_waits: target.is_none(),
                has_draft: false,
                replaced: new_replaces,
                rename_on_load: open.rename,
                save_on_load: open.save,
                close_after_save: false,
                focus: None,
                passed_by: open.stay,
                deleted: false,
                home: None,
                dates: None,
            },
        );
        // A copy holds content that is nowhere else: it shows the dot from the start.
        if is_copy {
            self.strip.set_dirty(tab, true);
        }
        if open.stay {
            return Step::task(task);
        }
        Step::task(task).join(self.focus_page(tab))
    }

    /// Where the tab lies in the strip, in the words of the store: after the nearest tab to
    /// its left that the store has.
    fn position_of(&self, tab: TabId) -> Position {
        let index = self.strip.index_of(tab).unwrap_or(0);
        let left = self.strip.list().get(..index).unwrap_or_default();
        // A tab that the store refused counts again once it is on its way there.
        let known = |left: &Tab| {
            let record = self.records.get(&left.id)?;
            let there = record.link != Link::Refused || self.jobs.is_running(&(left.id, Job::Open));
            there.then(|| Position::After(record.store_id.clone()))
        };
        left.iter().rev().find_map(known).unwrap_or(Position::First)
    }

    /// True if the tab is of use although the store does not have it: it holds content that
    /// is nowhere else, or it is a new request. That one is empty, but somebody asked for it
    /// a moment ago and types already; without it the letters would end in another tab.
    fn stands_alone(&self, tab: TabId) -> bool {
        let dirty = self.strip.get(tab).is_some_and(|tab| tab.dirty);
        self.records
            .get(&tab)
            .is_some_and(|record| record.page.has_doc() && (dirty || record.target.is_none()))
    }

    /// Tells the store again of a tab that it did not take.
    fn tell_again(&mut self, tab: TabId, store: &Bridge) -> Step<Msg> {
        let Some(record) = self.records.get(&tab) else {
            return Step::none();
        };
        if record.link != Link::Refused || self.jobs.is_running(&(tab, Job::Open)) {
            return Step::none();
        }
        let mut new = NewTab::new(store.workspace(), record.kind);
        new.id.clone_from(&record.store_id);
        new.target_id.clone_from(&record.target);
        new.base_rev = record.base_rev;
        new.position = self.position_of(tab);
        new.activate = self.active() == Some(tab);
        let number = self.jobs.start((tab, Job::Open));
        // One step for the store, sent now: whatever is sent after it, a close for
        // example, finds the tab there.
        let told = store.handle().call(move |store| {
            // The first call may have reached the disk although its answer was an error.
            let known = api_store::session::tabs(store, &new.workspace_id)?;
            if known.iter().any(|row| row.id == new.id) {
                return Ok(());
            }
            api_store::session::open_tab(store, &new)
        });
        Step::task(store::ask(told, move |answer| {
            Msg::ToldAgain(tab, number, answer)
        }))
    }

    /// A start: the page of the tab on the screen, and of every tab whose request went to
    /// the trash before its content was a draft. The other pages wait until they are shown.
    pub fn begin(&mut self, store: &Bridge) -> Step<Msg> {
        let only_here: Vec<TabId> = self
            .records
            .iter()
            .filter(|(_, record)| record.deleted && record.restored_draft.is_none())
            .map(|(tab, _)| *tab)
            .collect();
        let mut step = match self.active() {
            Some(tab) => self.show(tab, store),
            None => Step::none(),
        };
        for tab in only_here {
            step = step.and(self.load_missing(tab, store));
        }
        step
    }

    /// Storage works again: it hears of everything that it did not take. The tabs that
    /// closed first, then the new ones from left to right, so each finds its left neighbour
    /// there, then the order and which ones are lasting, and at last which one is in front.
    pub fn catch_up(&mut self, store: &mut Bridge) -> Step<Msg> {
        let mut step = Step::none();
        for store_id in std::mem::take(&mut self.unclosed) {
            step = step.and(close_in_store(store_id, store));
        }
        let tabs: Vec<TabId> = self.strip.list().iter().map(|tab| tab.id).collect();
        for tab in tabs {
            step = step.join(self.tell_again(tab, store));
            // What was typed and taken back in the meantime is not unsaved content.
            let clean = self.strip.get(tab).is_some_and(|tab| !tab.dirty);
            let left = self
                .records
                .get(&tab)
                .is_some_and(|record| record.has_draft);
            if clean && left {
                step = step.join(self.refresh(tab, store));
            }
        }
        step = step.and(self.tell_order(store));
        match self.active() {
            Some(tab) => step.join(self.activate_in_store(tab, store)),
            None => step,
        }
    }

    /// Tells the store the whole order, and which tabs are no longer previews. It writes
    /// only what is another there.
    fn tell_order(&self, store: &Bridge) -> Task<Msg> {
        let told = |tab: &Tab| {
            let record = self.records.get(&tab.id)?;
            Some((record.store_id.clone(), tab.preview))
        };
        let shown: Vec<(String, bool)> = self.strip.list().iter().filter_map(told).collect();
        let workspace = store.workspace().to_owned();
        let reply = store.handle().call(move |store| {
            let rows = api_store::session::tabs(store, &workspace)?;
            // A tab that was refused again is not there.
            let shown: Vec<_> = shown
                .into_iter()
                .filter_map(|(id, preview)| {
                    let row = rows.iter().find(|row| row.id == id)?;
                    Some((id, row.is_preview && !preview))
                })
                .collect();
            let ids = shown.iter().map(|(id, _)| id);
            let in_order = ids.eq(rows
                .iter()
                .map(|row| &row.id)
                .filter(|id| shown.iter().any(|(shown, _)| shown == *id)));
            let tx = store.conn.transaction()?;
            let mut before = None;
            for (id, keep) in &shown {
                if *keep {
                    api_store::session::keep_tab(&tx, id)?;
                }
                if !in_order {
                    let place = before.map_or(Position::First, |before: &String| {
                        Position::After(before.clone())
                    });
                    api_store::session::move_tab(&tx, id, &place)?;
                }
                before = Some(id);
            }
            tx.commit()?;
            Ok(())
        });
        store::ask(reply, done)
    }

    /// True if a tab holds content that the store cannot have, because it does not have
    /// the tab. A quit would lose it.
    pub fn has_unsent(&self) -> bool {
        let unsent = |tab: &Tab| {
            let record = self.records.get(&tab.id);
            tab.dirty && record.is_some_and(|record| record.link != Link::Open)
        };
        self.strip.list().iter().any(unsent)
    }

    /// True while the store has not answered to "open a tab" for a tab with unsaved content:
    /// the content is handed over with the answer.
    pub fn is_handing_over(&self) -> bool {
        self.strip.list().iter().any(|tab| {
            let record = self.records.get(&tab.id);
            tab.dirty && record.is_some_and(|record| record.link == Link::Opening)
        })
    }

    /// The tab on the screen, if this widget belongs to its page.
    pub fn page_of(&self, id: &Id) -> Option<TabId> {
        let tab = self.active()?;
        self.records.get(&tab)?.page.owns(tab, id).then_some(tab)
    }

    /// A preview tab becomes a lasting one.
    fn keep(&mut self, tab: TabId, store: &Bridge) -> Step<Msg> {
        self.strip.keep(tab);
        match self.records.get(&tab) {
            Some(record) => Step::task(store::ask(
                store.handle().keep_tab(record.store_id.clone()),
                done,
            )),
            None => Step::none(),
        }
    }

    /// Moves a tab to another place of the strip: dragging, the keyboard, the menu.
    fn move_tab(&mut self, tab: TabId, index: usize, store: &Bridge) -> Step<Msg> {
        if !self.strip.move_to(tab, index) {
            return Step::none();
        }
        let Some(record) = self.records.get(&tab) else {
            return Step::none();
        };
        Step::task(store::ask(
            store
                .handle()
                .move_tab(record.store_id.clone(), self.position_of(tab)),
            Msg::Moved,
        ))
    }

    /// Builds the page from what the store answered.
    fn loaded(
        &mut self,
        tab: TabId,
        loaded: Loaded,
        store: &mut Bridge,
        now: Instant,
    ) -> Step<Msg> {
        let Some(record) = self.records.get_mut(&tab) else {
            return Step::none();
        };
        let mut step = Step::none();
        // A page that is there already was only brought up to date: the keyboard stays.
        let first = !record.page.is_built() && !record.passed_by;
        // Unsaved content from the last run keeps the revision that it was made on.
        let drafted = record.restored_draft.is_some();
        let (id, doc, rev) = match loaded {
            Loaded::Nothing => (None, None, None),
            Loaded::Collection(doc) => {
                record.trust = doc.trust;
                record.deleted = doc.deleted;
                (Some(doc.id), Some(doc.doc), Some(doc.rev))
            }
            Loaded::Node(doc) => {
                record.trust = doc.trust;
                record.deleted = doc.deleted;
                record.home = Some(Home {
                    collection: doc.collection_id,
                    folder: doc.parent_id,
                });
                (Some(doc.id), Some(doc.doc), Some(doc.rev))
            }
            Loaded::Example(doc) => {
                record.trust = doc.trust;
                record.deleted = doc.deleted;
                record.home = Some(Home {
                    collection: doc.collection_id,
                    folder: None,
                });
                (Some(doc.id), Some(doc.doc), Some(doc.rev))
            }
            // An entry never changes, so there is no revision to keep.
            Loaded::History(mut entry) => {
                record.trust = entry.trust;
                let id = entry.row.id.clone();
                let doc = std::mem::take(&mut entry.doc);
                if !record.page.has_doc() && entry.response.is_some() {
                    step = step.with(Effect::PastResponse(tab, Hidden(entry)));
                }
                (Some(id), Some(doc), None)
            }
        };
        if let (Some(id), Some(doc)) = (id, doc) {
            record.set_baseline(canonical(record.kind, &doc));
            let text = record.restored_draft.take().unwrap_or(doc);
            let rename = std::mem::take(&mut record.rename_on_load);
            let before = std::mem::replace(&mut record.page, Page::Waiting);
            record.page = match record.page_kind() {
                Some(kind) => match page_collection::State::parse(kind, &id, &text) {
                    Ok(mut page) => {
                        if let Page::Collection(before) = before {
                            page.go_on_from(*before);
                        }
                        if rename {
                            page.start_rename(now);
                        }
                        Page::Collection(Box::new(page))
                    }
                    Err(_) => Page::Failed(damaged()),
                },
                None if record.kind == TabKind::Example => {
                    match page_example::State::parse(&text) {
                        Ok(mut page) => {
                            if rename {
                                page.request_mut().start_rename(now);
                            }
                            Page::Example(Box::new(page))
                        }
                        Err(_) => Page::Failed(damaged()),
                    }
                }
                None => match page_request::State::parse(&text) {
                    Ok(mut page) => {
                        if rename {
                            page.start_rename(now);
                        }
                        Page::Request(Box::new(page))
                    }
                    Err(_) => Page::Failed(damaged()),
                },
            };
            // Both sides wrote the same.
            if record
                .page
                .doc_json()
                .is_some_and(|text| record.is_saved(&text))
            {
                self.strip.set_conflict(tab, false);
                record.base_rev = None;
            }
        }
        if let (Some(rev), Some(target)) = (rev, record.target.clone()) {
            if record.base_rev.is_none() || !drafted {
                record.base_rev = Some(rev);
            }
            if let (Some(base), Link::Open) = (record.base_rev, record.link) {
                step = step.and(store::ask(
                    store
                        .handle()
                        .set_tab_target(record.store_id.clone(), Some((target, base))),
                    done,
                ));
            }
        }
        step = step
            .and(self.read_dates(tab, store))
            .join(self.refresh(tab, store));
        if first && self.active() == Some(tab) {
            step = step.join(self.focus_page(tab));
        }
        let save = self.records.get_mut(&tab);
        if save.is_some_and(|record| std::mem::take(&mut record.save_on_load)) {
            step = step.join(self.ask_place(tab, store, false));
        }
        // "Save" was the answer to the question while the content was still on its way.
        if self
            .records
            .get(&tab)
            .is_some_and(|record| record.close_after_save)
        {
            step = step.join(self.save_and_close(tab, store));
        }
        step
    }

    /// The item of the tab could not be read. The tab stays and says why; the next time it
    /// is shown, the item is read again.
    fn not_loaded(&mut self, tab: TabId, error: AppError) -> Step<Msg> {
        let Some(record) = self.records.get_mut(&tab) else {
            return Step::none();
        };
        // A page that is there already keeps what it shows.
        if record.page.has_doc() {
            return Step::effect(Effect::Failed(error));
        }
        record.page = Page::Failed(error.clone());
        if record.close_after_save {
            self.save_stopped(tab);
            return Step::effect(Effect::Failed(error));
        }
        Step::none()
    }

    // ---- content ----

    /// The page of this tab changed its document.
    pub fn edited(&mut self, tab: TabId, store: &mut Bridge) -> Step<Msg> {
        self.compare(tab, true, store)
    }

    /// Compares the page with what is saved: the name and the dot of the tab follow, and
    /// the unsaved content goes to the store.
    fn refresh(&mut self, tab: TabId, store: &mut Bridge) -> Step<Msg> {
        self.compare(tab, false, store)
    }

    /// `by_user` is true when the person changed the page just now.
    fn compare(&mut self, tab: TabId, by_user: bool, store: &mut Bridge) -> Step<Msg> {
        let Some(record) = self.records.get_mut(&tab) else {
            return Step::none();
        };
        let (Some(text), Some(name)) = (record.page.doc_json(), record.page.name()) else {
            return Step::none();
        };
        let never_saved = record.never_saved();
        // In a conflict the item on disk is another than the one this page was made from:
        // Undo back to that old one does not make the page a saved one.
        let conflict = self.strip.get(tab).is_some_and(|tab| tab.conflict);
        let dirty = never_saved || conflict || !record.is_saved(&text);
        self.strip
            .retitle(tab, &name, record.page.method().as_deref());
        let (was_dirty, was_preview) = self
            .strip
            .get(tab)
            .map_or((false, false), |tab| (tab.dirty, tab.preview));
        let mut step = Step::none();
        // A new request shows the dot from its first change on, also when that change comes
        // before the store has answered: without the dot the tab would close with no
        // question. The same rule holds for its draft after a restart, see `adopt`.
        let blank = matches!(&record.page, Page::Request(page) if page.is_blank());
        let show_dirty = dirty && !(never_saved && blank);
        if show_dirty != was_dirty {
            self.strip.set_dirty(tab, show_dirty);
        }
        if show_dirty && was_preview {
            step = step.and(store::ask(
                store.handle().keep_tab(record.store_id.clone()),
                done,
            ));
        }
        if record.link != Link::Open {
            record.draft_waits = dirty;
            // Every change is a chance to hand a refused tab to the store again.
            return if by_user {
                step.join(self.tell_again(tab, store))
            } else {
                step
            };
        }
        record.draft_waits = false;
        let had_draft = std::mem::replace(&mut record.has_draft, dirty);
        if dirty {
            store.put_draft(Draft {
                tab_id: record.store_id.clone(),
                doc: text,
                trust: record.trust,
            });
        } else if had_draft {
            step = step.and(store::ask(
                store.handle().discard_draft(record.store_id.clone()),
                move |answer| Msg::Discarded(tab, answer),
            ));
        }
        step
    }

    /// Storage started again and lost what was not on disk: hand the unsaved content over
    /// once more.
    pub fn resend_drafts(&mut self, store: &mut Bridge) {
        for (tab, record) in &self.records {
            let dirty = self.strip.get(*tab).is_some_and(|tab| tab.dirty) || record.never_saved();
            if let (Some(doc), Link::Open, true) = (record.page.doc_json(), record.link, dirty) {
                store.put_draft(Draft {
                    tab_id: record.store_id.clone(),
                    doc,
                    trust: record.trust,
                });
            }
        }
    }

    /// True if a tab holds content that is neither saved nor known to be in the store.
    pub fn has_unsaved(&self) -> bool {
        self.strip.list().iter().any(|tab| tab.dirty)
    }

    // ---- saving ----

    pub fn save(&mut self, tab: TabId, store: &Bridge) -> Step<Msg> {
        self.save_from(tab, store, false)
    }

    pub fn save_active(&mut self, store: &Bridge) -> Step<Msg> {
        match self.active() {
            Some(tab) => self.save(tab, store),
            None => Step::none(),
        }
    }

    /// "Save as": the request of the active tab goes to a new place under a new name, and
    /// the tab shows that new request afterwards.
    pub fn save_as_active(&mut self, store: &Bridge) -> Step<Msg> {
        match self.active() {
            Some(tab) => self.ask_place(tab, store, false),
            None => Step::none(),
        }
    }

    /// Saves the tab. `from_dialog`: the wish comes from a dialog that just closed, so a
    /// dialog that opens now has to take the focus itself.
    fn save_from(&mut self, tab: TabId, store: &Bridge, from_dialog: bool) -> Step<Msg> {
        let Some(record) = self.records.get(&tab) else {
            return Step::none();
        };
        let Some(text) = record.page.doc_json() else {
            // Nothing can be written without the content. Whoever waits is told why.
            let Page::Failed(error) = &record.page else {
                return Step::none();
            };
            let error = error.clone();
            self.save_stopped(tab);
            return Step::effect(Effect::Failed(error));
        };
        if self.jobs.is_running(&(tab, Job::Save)) {
            return Step::none();
        }
        if record.needs_place() {
            return self.ask_place(tab, store, from_dialog);
        }
        let (Some(target), Some(rev)) = (record.target.clone(), record.base_rev) else {
            return Step::none();
        };
        let (dirty, conflict) = self
            .strip
            .get(tab)
            .map_or((false, false), |tab| (tab.dirty, tab.conflict));
        if conflict {
            return self.ask_conflict(tab, from_dialog);
        }
        if !dirty {
            return Step::none();
        }
        let number = self.jobs.start((tab, Job::Save));
        let sent = Hidden(text.clone());
        let handle = store.handle();
        let by = Some(record.store_id.clone());
        let saved = match record.kind {
            TabKind::Collection => handle.save_collection(target, text, rev, by),
            TabKind::Example => handle.save_example(target, text, rev, by),
            _ => handle.save_node(target, text, rev, by),
        };
        let step = Step::task(store::ask(saved, move |answer| {
            Msg::Saved(tab, number, sent, answer)
        }));
        if record.renames_item() {
            return step.with(Effect::TreeChanged);
        }
        step
    }

    /// "Save" as the answer to "Save changes?": the tab closes once it is saved. A tab that
    /// was not on the screen since the start may still be reading its content; the save
    /// goes on when that is there, see [`Self::loaded`].
    fn save_and_close(&mut self, tab: TabId, store: &mut Bridge) -> Step<Msg> {
        let Some(record) = self.records.get_mut(&tab) else {
            return Step::none();
        };
        record.close_after_save = true;
        if matches!(record.page, Page::Waiting) {
            return Step::task(self.load_missing(tab, store));
        }
        if self.strip.get(tab).is_some_and(|tab| !tab.dirty) {
            return self.close(tab, store);
        }
        self.save_from(tab, store, true)
    }

    /// The item was saved from somewhere else: ask what to do with the content of the tab.
    fn ask_conflict(&self, tab: TabId, from_dialog: bool) -> Step<Msg> {
        let name = self.strip.get(tab).map_or("", |tab| tab.title.as_str());
        // Only a request can go on as a new item.
        let as_new = self.records.get(&tab).is_some_and(Record::is_request);
        let mut step = Step::effect(Effect::Dialog(Dialog::Conflict {
            tab,
            name: Hidden(name.to_owned()),
            as_new,
        }));
        if from_dialog {
            step = step.with(Effect::Focus(Move::To(Id::from(dialogs::CANCEL))));
        }
        step
    }

    /// Opens "Save request" for the tab.
    fn ask_place(&mut self, tab: TabId, store: &Bridge, from_dialog: bool) -> Step<Msg> {
        let Some(record) = self.records.get(&tab) else {
            return Step::none();
        };
        let Page::Request(page) = &record.page else {
            return Step::none();
        };
        if self.jobs.is_running(&(tab, Job::Save)) {
            return Step::none();
        }
        // A request that has a place already is saved as a copy next to it.
        let name = if record.needs_place() {
            page.name()
        } else {
            format!("{} Copy", page.name())
        };
        let wish = record.home.as_ref().map(|home| match &home.folder {
            Some(folder) => Target::Folder(folder.clone()),
            None => Target::Collection(home.collection.clone()),
        });
        // The request may have been moved since its tab was loaded: the dialog looks it up.
        let near = record.target.clone();
        let (dialog, task) =
            save_request::State::open(tab, &name, near, wish, store, Instant::now());
        self.place = Some(dialog);
        self.menu = None;
        self.list = None;
        let mut step = Step::task(task.map(Msg::Place));
        if from_dialog {
            step = step.with(Effect::Focus(Move::To(Id::from(save_request::NAME))));
        }
        step
    }

    /// Writes the request of the tab as a new item at `target`.
    fn save_new(&mut self, tab: TabId, name: &str, target: &Target, store: &Bridge) -> Step<Msg> {
        let Some(record) = self.records.get_mut(&tab) else {
            return Step::none();
        };
        let Page::Request(page) = &mut record.page else {
            return Step::none();
        };
        page.set_name(name);
        let text = page.doc_json();
        let method = page.method();
        self.strip.retitle(tab, name, Some(&method));
        let number = self.jobs.start((tab, Job::Save));
        let handle = store.handle().clone();
        // Sent now. The second call reads the request as it was stored, with its new id.
        // A tab that the store does not have cannot be named there; it is handed over
        // with its new item when the answer comes.
        let by = (record.link == Link::Open).then(|| record.store_id.clone());
        let saved = handle.save_new_request(target.place(), text, by);
        Step::task(Task::perform(
            async move {
                let row = saved.await?.row;
                let stays_off = row.untrusted && row.has_scripts;
                Ok((Hidden(handle.load_node(row.id).await?), stays_off))
            },
            move |answer: Result<_, StoreError>| {
                Msg::SavedNew(tab, number, answer.map_err(Into::into))
            },
        ))
        .with(Effect::TreeChanged)
    }

    /// "Overwrite": what the tab holds replaces what was saved from somewhere else.
    fn overwrite(&mut self, tab: TabId, store: &Bridge) -> Step<Msg> {
        let Some(record) = self.records.get(&tab) else {
            return Step::none();
        };
        let (Some(text), Some(target)) = (record.page.doc_json(), record.target.clone()) else {
            return Step::none();
        };
        if self.jobs.is_running(&(tab, Job::Save)) {
            return Step::none();
        }
        let number = self.jobs.start((tab, Job::Save));
        let sent = Hidden(text.clone());
        let handle = store.handle().clone();
        let store_id = Some(record.store_id.clone());
        // Sent now, in this order: the revision that is stored, then the save on top of it.
        let task = if record.kind == TabKind::Collection {
            let stored = handle.load_collection(target.clone());
            Task::perform(
                async move {
                    let rev = stored.await?.rev;
                    handle.save_collection(target, text, rev, store_id).await
                },
                move |answer| Msg::Saved(tab, number, sent, answer.map_err(Into::into)),
            )
        } else if record.kind == TabKind::Example {
            let stored = handle.load_example(target.clone());
            Task::perform(
                async move {
                    let rev = stored.await?.rev;
                    handle.save_example(target, text, rev, store_id).await
                },
                move |answer| Msg::Saved(tab, number, sent, answer.map_err(Into::into)),
            )
        } else {
            let stored = handle.load_node(target.clone());
            Task::perform(
                async move {
                    let rev = stored.await?.rev;
                    handle.save_node(target, text, rev, store_id).await
                },
                move |answer| Msg::Saved(tab, number, sent, answer.map_err(Into::into)),
            )
        };
        let step = Step::task(task);
        if record.renames_item() {
            return step.with(Effect::TreeChanged);
        }
        step
    }

    /// A save did not happen: the tab stays, and nothing that waited for it goes on.
    fn save_stopped(&mut self, tab: TabId) {
        if let Some(record) = self.records.get_mut(&tab) {
            record.close_after_save = false;
        }
        self.queue.clear();
    }

    // ---- closing ----

    pub fn close(&mut self, tab: TabId, store: &mut Bridge) -> Step<Msg> {
        match self.strip.close(tab) {
            Close::Closed(data) => self.closed(&data, store, false),
            Close::Ask(tab) => self.ask_about(tab, store, false),
            Close::Unknown => Step::none(),
        }
    }

    /// Asks "Save changes?" with the tab on the screen, so the user sees what the question
    /// is about.
    fn ask_about(&mut self, tab: TabId, store: &mut Bridge, from_dialog: bool) -> Step<Msg> {
        let mut step = Step::effect(Effect::Home(false));
        // The bar may be there already after the tab before it closed. The store chooses for
        // itself in that case, so it is told either way.
        step = step.join(self.activate_in_store(tab, store));
        if self.active() != Some(tab) {
            self.leave();
            self.strip.activate(tab);
        }
        step = step.join(self.show(tab, store));
        step.join(self.question(tab, from_dialog))
    }

    pub fn close_active(&mut self, store: &mut Bridge) -> Step<Msg> {
        match self.active() {
            Some(tab) => self.close(tab, store),
            None => Step::none(),
        }
    }

    /// "Close others" and "Close all": tabs without changes close at once, the others ask
    /// one after the other.
    fn close_many(&mut self, tabs: &[TabId], store: &mut Bridge) -> Step<Msg> {
        let (closed, ask) = self.strip.close_clean(tabs);
        let mut step = Step::none();
        for data in &closed {
            step = step.join(self.let_go(data, store));
        }
        if !closed.is_empty() {
            step = step.and(self.read_closed(store));
        }
        self.queue = ask;
        step.join(self.after_close(store, false))
    }

    /// "Save changes to *name*?"
    fn question(&self, tab: TabId, from_dialog: bool) -> Step<Msg> {
        let name = self.strip.get(tab).map_or("", |tab| tab.title.as_str());
        let mut step = Step::effect(Effect::Dialog(Dialog::CloseTab {
            tab,
            name: Hidden(name.to_owned()),
        }));
        if from_dialog {
            step = step.with(Effect::Focus(Move::To(Id::from(dialogs::SAVE))));
        }
        step
    }

    /// Takes the record away and everything that waits for it. The store is not told.
    fn forget(&mut self, tab: TabId, store: &mut Bridge) -> Option<Record> {
        self.jobs.forget(|(owner, _)| *owner == tab);
        self.queue.retain(|queued| *queued != tab);
        if self.menu == Some(tab) {
            self.menu = None;
        }
        let record = self.records.remove(&tab)?;
        store.forget_tab(&record.store_id);
        Some(record)
    }

    /// The strip has let go of the tab: the store follows.
    fn let_go(&mut self, data: &Tab, store: &mut Bridge) -> Step<Msg> {
        // The list of closed tabs is the one of the store.
        self.strip.forget_closed(&data.item);
        match self.forget(data.id, store) {
            Some(record) => {
                self.gone.insert(record.store_id.clone());
                Step::task(close_in_store(record.store_id, store))
            }
            None => Step::none(),
        }
    }

    /// A tab closed: the list of closed tabs is read again, and what comes next shows.
    fn closed(&mut self, data: &Tab, store: &mut Bridge, from_dialog: bool) -> Step<Msg> {
        self.let_go(data, store)
            .and(self.read_closed(store))
            .join(self.after_close(store, from_dialog))
    }

    /// The next tab that waits for its question, or the tab that is active now.
    fn after_close(&mut self, store: &mut Bridge, from_dialog: bool) -> Step<Msg> {
        let mut step = Step::none();
        while !self.queue.is_empty() {
            let tab = self.queue.remove(0);
            match self.strip.close(tab) {
                // It has nothing unsaved any more.
                Close::Closed(data) => {
                    step = step
                        .join(self.let_go(&data, store))
                        .and(self.read_closed(store));
                }
                Close::Ask(tab) => return step.join(self.ask_about(tab, store, from_dialog)),
                Close::Unknown => {}
            }
        }
        if let Some(next) = self.active() {
            step = step
                .join(self.activate_in_store(next, store))
                .join(self.show(next, store));
        }
        step
    }

    /// Goes to the tab at the left or at the right of the active one.
    pub fn step_to(&mut self, forward: bool, store: &mut Bridge) -> Step<Msg> {
        match self.strip.neighbour(forward) {
            Some(tab) => self.switch(Switch::To(tab), store),
            None => Step::none(),
        }
    }

    // ---- the list of open and closed tabs ----

    /// Opens the list behind the arrow, with the focus in its search field.
    pub fn open_list(&mut self, store: &Bridge) -> Step<Msg> {
        self.list = Some(Field::default());
        self.menu = None;
        Step::task(self.read_closed(store)).with(Effect::Focus(Move::To(Id::from(SEARCH))))
    }

    /// Opens the tab again that was closed last.
    pub fn reopen_last(&mut self, store: &mut Bridge) -> Step<Msg> {
        let newest = self.offered().next().map(|closed| closed.store_id.clone());
        match newest {
            Some(id) => self.reopen(&id, store),
            None => Step::none(),
        }
    }

    fn reopen(&mut self, store_id: &str, store: &mut Bridge) -> Step<Msg> {
        let Some(at) = self
            .closed
            .iter()
            .position(|closed| closed.store_id == store_id)
        else {
            return Step::none();
        };
        // Taken off the list now, so asking twice opens two different tabs.
        let closed = self.closed.remove(at);
        // The item came back in another tab meanwhile: that one is shown.
        if let Some(open) = closed.target.as_deref().and_then(|t| self.tab_of(t)) {
            return self.switch(Switch::To(open), store);
        }
        self.gone.remove(&closed.store_id);
        Step::task(store::ask(
            store.handle().reopen_tab(closed.store_id, true),
            |answer| Msg::Reopened(answer.map(Hidden)),
        ))
    }

    /// "Duplicate": a new request that starts with the content of this tab.
    fn duplicate(&mut self, tab: TabId, store: &mut Bridge) -> Step<Msg> {
        let Some(Page::Request(page)) = self.page(tab) else {
            return Step::none();
        };
        let Ok(mut doc) = Item::parse(&page.doc_json()) else {
            return Step::none();
        };
        doc.set_name(&format!("{} Copy", page.name()));
        self.open_new(doc, store)
    }

    /// Shows a request with this content that is not saved yet.
    pub fn open_new(&mut self, mut doc: Item, store: &mut Bridge) -> Step<Msg> {
        doc.set_id(&api_store::new_id());
        let open = Open {
            what: What::NewRequest,
            preview: false,
            rename: false,
            stay: false,
            save: false,
            title: Hidden(doc.name().unwrap_or_default().into_owned()),
            method: doc.method().map(|method| method.into_owned()),
        };
        self.switch(Switch::Copy(open, Hidden(doc.to_json())), store)
    }

    /// The tabs of the store as they are now: what the store closed goes, what it opened
    /// comes, and every tab learns whether its item is in the trash.
    fn synced(&mut self, rows: &[TabRow], store: &mut Bridge) -> Step<Msg> {
        let mut step = Step::none();
        let gone: Vec<TabId> = self
            .records
            .iter()
            .filter(|(_, record)| {
                record.link == Link::Open && !rows.iter().any(|row| row.id == record.store_id)
            })
            .map(|(tab, _)| *tab)
            .collect();
        for tab in gone {
            if let Close::Closed(data) = self.strip.discard(tab) {
                self.strip.forget_closed(&data.item);
            }
            self.forget(tab, store);
        }

        let before = self.active();
        let mut came = Vec::new();
        for (at, row) in rows.iter().enumerate() {
            let known = self
                .records
                .iter()
                .find(|(_, record)| record.store_id == row.id)
                .map(|(tab, _)| *tab);
            match known {
                Some(tab) => {
                    let deleted = target_is_gone(row);
                    let changed = self.records.get_mut(&tab).is_some_and(|record| {
                        std::mem::replace(&mut record.deleted, deleted) != deleted
                    });
                    if changed {
                        // A request in the trash is nowhere but in its tab: the tab shows
                        // the dot at once, and needs its content also when it was not on
                        // the screen since the start.
                        if deleted && row.kind == TabKind::Request {
                            self.strip.set_dirty(tab, true);
                        }
                        step = step
                            .join(self.refresh(tab, store))
                            .and(self.load_missing(tab, store));
                    }
                }
                None if !self.gone.contains(&row.id) => {
                    came.extend(self.adopt(row).map(|tab| (tab, at)));
                }
                None => {}
            }
        }
        if !came.is_empty() {
            // Each goes to the right of the tab that is its neighbour in the store. The
            // others stay: they may have been moved while the answer was on its way.
            for (tab, at) in came {
                let left = rows[..at].iter().rev().find_map(|row| {
                    let mut records = self.records.iter();
                    let (tab, _) = records.find(|(_, record)| record.store_id == row.id)?;
                    self.strip.index_of(*tab)
                });
                let mut index = left.map_or(0, |left| left + 1);
                if self.strip.index_of(tab).is_some_and(|now| now < index) {
                    index -= 1;
                }
                self.strip.move_to(tab, index);
            }
            step = step.and(self.tell_order(store));
            if let Some(before) = before.filter(|tab| self.strip.get(*tab).is_some()) {
                self.strip.activate(before);
            }
        }
        step = step.and(self.read_closed(store));
        // The keyboard stays where it is: what changed came from the sidebar, a toast or
        // another hand, and the person may be in the middle of something there.
        if let Some(next) = self.active() {
            step = step.join(self.bring(next, store));
            // The store made another tab the active one when it closed or opened some. The
            // next start has to show the tab that is on the screen now.
            let theirs = rows.iter().find(|row| row.is_active).map(|row| &row.id);
            let ours = self.records.get(&next);
            if ours.is_some_and(|ours| ours.link == Link::Open && theirs != Some(&ours.store_id)) {
                step = step.join(self.activate_in_store(next, store));
            }
        }
        step
    }

    /// The store changed something that tabs show.
    pub fn on_event(&mut self, event: &StoreEvent, store: &mut Bridge) -> Step<Msg> {
        match event {
            StoreEvent::Renamed { item, name } => {
                let id = item.id();
                let tabs: Vec<TabId> = self
                    .records
                    .iter()
                    .filter(|(_, record)| record.target.as_deref() == Some(id))
                    .map(|(tab, _)| *tab)
                    .collect();
                let mut step = Step::none();
                for tab in tabs {
                    let Some(record) = self.records.get_mut(&tab) else {
                        continue;
                    };
                    let kind = record.page_kind();
                    match &mut record.page {
                        Page::Request(page) => {
                            page.set_name(name);
                            let saved = record
                                .baseline
                                .take()
                                .and_then(|saved| page_request::renamed(&saved, name));
                            record.set_baseline(saved);
                        }
                        Page::Collection(page) => {
                            page.set_name(name);
                            let saved = record
                                .baseline
                                .take()
                                .and_then(|saved| page_collection::renamed(kind?, &saved, name));
                            record.set_baseline(saved);
                        }
                        Page::Example(page) => {
                            page.set_name(name);
                            let saved = record
                                .baseline
                                .take()
                                .and_then(|saved| page_example::renamed(&saved, name));
                            record.set_baseline(saved);
                        }
                        // The list of environments brings the name, see
                        // [`Self::follow_environments`].
                        Page::Environment(_) => continue,
                        // The page is not there yet; it loads the new name. Unsaved content
                        // from the last run was made under the old one: it gets the new one
                        // here, as the store did with its copy.
                        Page::Waiting | Page::Failed(_) => {
                            if let Some(draft) = record.restored_draft.take() {
                                record.restored_draft = Some(
                                    match kind {
                                        Some(kind) => page_collection::renamed(kind, &draft, name),
                                        None => page_request::renamed(&draft, name),
                                    }
                                    .unwrap_or(draft),
                                );
                            }
                            let method = self.strip.get(tab).and_then(|tab| tab.method.clone());
                            self.strip.retitle(tab, name, method.as_deref());
                            continue;
                        }
                    }
                    step = step
                        .join(self.refresh(tab, store))
                        .and(self.read_dates(tab, store));
                }
                for closed in &mut self.closed {
                    if closed.target.as_deref() == Some(id) && !closed.has_draft {
                        closed.title.clone_from(name);
                    }
                }
                step
            }
            // New content of an item is on disk. A tab that loaded an older revision and
            // has changes of its own is in conflict now; one without changes shows the new
            // content.
            StoreEvent::Saved { item, rev } => {
                let id = item.id();
                let Some(tab) = self.tab_of(id) else {
                    return Step::none();
                };
                let Some(record) = self.records.get_mut(&tab) else {
                    return Step::none();
                };
                // The save of this tab itself: its answer brings the revision.
                if self.jobs.is_running(&(tab, Job::Save)) || record.base_rev == Some(*rev) {
                    return Step::none();
                }
                if self.strip.get(tab).is_some_and(|tab| tab.dirty) {
                    self.strip.set_conflict(tab, true);
                    return Step::none();
                }
                // It reads the new content when it is shown.
                if matches!(record.page, Page::Waiting) {
                    return Step::none();
                }
                let (kind, target) = (record.kind, id.to_owned());
                Step::task(self.load(tab, kind, target, store))
            }
            // The store closed or opened tabs itself, or an item went to the trash or came
            // back: read the tabs again.
            StoreEvent::TabsChanged { .. }
            | StoreEvent::Deleted { .. }
            | StoreEvent::Restored { .. } => Step::task(self.read_open(store)),
            _ => Step::none(),
        }
    }
}

const DAMAGED: ErrorCode = ErrorCode::new("app.damaged_item");

fn damaged() -> AppError {
    AppError::new(
        DAMAGED,
        "This item can't be shown because its stored data is damaged",
    )
}

pub fn update(state: &mut State, msg: Msg, store: &mut Bridge, now: Instant) -> Step<Msg> {
    match msg {
        Msg::Strip(TabEvent::Activate(tab)) => {
            state.menu = None;
            if state.active() == Some(tab) {
                return Step::none();
            }
            state.switch(Switch::To(tab), store)
        }
        Msg::Strip(TabEvent::Step(tab)) => {
            state.menu = None;
            if state.active() == Some(tab) {
                return Step::none();
            }
            state.switch(Switch::Step(tab), store)
        }
        Msg::Strip(TabEvent::Keep(tab)) => {
            state.menu = None;
            state.keep(tab, store)
        }
        Msg::Strip(TabEvent::Close(tab)) => state.close(tab, store),
        Msg::Strip(TabEvent::Menu(tab)) => {
            state.menu = state.strip.get(tab).map(|tab| tab.id);
            state.list = None;
            // What the menu offers depends on the page.
            Step::task(state.load_missing(tab, store))
        }
        Msg::Strip(TabEvent::Move(tab, index)) => state.move_tab(tab, index, store),
        Msg::MenuClosed => {
            state.menu = None;
            Step::none()
        }
        Msg::Command(tab, command) => {
            state.menu = None;
            let at = state.strip.index_of(tab);
            match command {
                TabCommand::Close => state.close(tab, store),
                TabCommand::CloseOthers => {
                    let others = state.strip.others(tab);
                    state.close_many(&others, store)
                }
                TabCommand::CloseAll => {
                    let all: Vec<TabId> = state.strip.list().iter().map(|tab| tab.id).collect();
                    state.close_many(&all, store)
                }
                TabCommand::Duplicate => state.duplicate(tab, store),
                TabCommand::RevealInSidebar => {
                    match state.records.get(&tab).filter(|record| !record.deleted) {
                        Some(Record {
                            target: Some(target),
                            kind,
                            ..
                        }) => Step::effect(match kind {
                            TabKind::Environment => Effect::RevealEnvironment(target.clone()),
                            _ => Effect::Reveal(target.clone()),
                        }),
                        _ => Step::none(),
                    }
                }
                TabCommand::MoveLeft => match at.and_then(|at| at.checked_sub(1)) {
                    Some(to) => state.move_tab(tab, to, store),
                    None => Step::none(),
                },
                TabCommand::MoveRight => match at {
                    Some(at) => state.move_tab(tab, at + 1, store),
                    None => Step::none(),
                },
            }
        }
        Msg::New => state.switch(
            Switch::Open(Open {
                what: What::NewRequest,
                preview: false,
                rename: false,
                stay: false,
                save: false,
                title: Hidden(UNTITLED.to_owned()),
                method: Some(api_core::model::DEFAULT_METHOD.to_owned()),
            }),
            store,
        ),
        Msg::List(true) => state.open_list(store),
        Msg::List(false) => {
            if state.list.take().is_none() {
                return Step::none();
            }
            Step::effect(Effect::Focus(Move::To(Id::from(ALL))))
        }
        Msg::Query(action) => {
            if let Some(query) = &mut state.list {
                query.perform(&action, now);
            }
            Step::none()
        }
        Msg::ClearQuery => {
            if let Some(query) = &mut state.list {
                *query = Field::default();
            }
            Step::effect(Effect::Focus(Move::To(Id::from(SEARCH))))
        }
        Msg::Pick(tab) => {
            state.list = None;
            let step = Step::effect(Effect::Home(false));
            if state.active() == Some(tab) {
                return step.join(state.focus_page(tab));
            }
            step.join(state.switch(Switch::To(tab), store))
        }
        Msg::Reopen(id) => {
            state.list = None;
            Step::effect(Effect::Home(false)).join(state.reopen(&id, store))
        }
        Msg::Reopened(Ok(row)) => state.switch(Switch::Adopt(row), store),
        Msg::Reopened(Err(error)) => {
            Step::task(state.read_closed(store)).with(Effect::Failed(error))
        }
        Msg::ClosedRead(number, answer) => {
            if !state.lists.finish(&List::Closed, number) {
                return Step::none();
            }
            match answer {
                Ok(rows) => {
                    state.set_closed(&rows);
                    Step::none()
                }
                Err(error) => Step::effect(Effect::Failed(error)),
            }
        }
        Msg::Left(focused, to) => {
            if let Some(tab) = state.active() {
                state.remember_focus(tab, focused);
            }
            state.leave();
            state.arrive(to, store)
        }
        Msg::Focused(tab, focused) => {
            // All pages use the same ids: an answer that comes after the tab was left
            // would tell where the focus is in another page.
            if state.active() == Some(tab) {
                state.remember_focus(tab, focused);
            }
            Step::none()
        }
        Msg::Opened(tab, number, answer) => {
            if !state.jobs.finish(&(tab, Job::Open), number) {
                return Step::none();
            }
            match answer {
                Ok(read) => {
                    if let Some(record) = state.records.get_mut(&tab) {
                        record.link = Link::Open;
                    }
                    match read {
                        Ok(loaded) => state.loaded(tab, loaded.into_inner(), store, now),
                        Err(error) => state.not_loaded(tab, error),
                    }
                }
                Err(error) => {
                    // The store still has the preview tab that is gone from the strip.
                    let replaced = state.records.get_mut(&tab);
                    let replaced = replaced.and_then(|record| record.replaced.take());
                    state.unclosed.extend(replaced);
                    // Closing it here would drop what was typed without a question.
                    if state.stands_alone(tab) {
                        if let Some(record) = state.records.get_mut(&tab) {
                            record.link = Link::Refused;
                        }
                        return Step::effect(Effect::Failed(error));
                    }
                    // The store does not have the tab, so nothing is closed there.
                    if let Close::Closed(data) = state.strip.discard(tab) {
                        state.strip.forget_closed(&data.item);
                    }
                    state.forget(tab, store);
                    let mut step = Step::effect(Effect::Failed(error));
                    if let Some(next) = state.active() {
                        step = step.join(state.show(next, store));
                    }
                    step
                }
            }
        }
        Msg::ToldAgain(tab, number, answer) => {
            if !state.jobs.finish(&(tab, Job::Open), number) {
                return Step::none();
            }
            match answer {
                Ok(()) => {
                    if let Some(record) = state.records.get_mut(&tab) {
                        record.link = Link::Open;
                    }
                    // The content that waited goes to the store now.
                    state.refresh(tab, store)
                }
                // The tab stays as it is, for the next try.
                Err(error) => Step::effect(Effect::Failed(error)),
            }
        }
        Msg::Loaded(tab, number, answer) => {
            if !state.jobs.finish(&(tab, Job::Load), number) {
                return Step::none();
            }
            // The content was read again because it was saved from somewhere else, and the
            // user has typed into the page since: that is a conflict now, and what was typed
            // stays.
            let has_page = state.page(tab).is_some_and(|page| page.has_doc());
            if has_page && state.strip.get(tab).is_some_and(|tab| tab.dirty) {
                state.strip.set_conflict(tab, true);
                return Step::none();
            }
            match answer {
                Ok(loaded) => state.loaded(tab, loaded.into_inner(), store, now),
                Err(error) => state.not_loaded(tab, error),
            }
        }
        Msg::Dates(tab, number, answer) => {
            if !state.jobs.finish(&(tab, Job::Dates), number) {
                return Step::none();
            }
            // Without an answer the Info view shows no dates; nothing else depends on it.
            if let (Some(record), Ok(dates)) = (state.records.get_mut(&tab), answer) {
                record.dates = Some((
                    right_panel::date_text(dates.created_ms),
                    right_panel::date_text(dates.updated_ms),
                ));
            }
            Step::none()
        }
        Msg::Saved(tab, number, sent, answer) => {
            if !state.jobs.finish(&(tab, Job::Save), number) {
                return Step::none();
            }
            let Some(record) = state.records.get_mut(&tab) else {
                return Step::none();
            };
            match answer {
                Ok(rev) => {
                    record.base_rev = Some(rev);
                    record.set_baseline(Some(sent.into_inner()));
                    let close = std::mem::take(&mut record.close_after_save);
                    state.strip.set_conflict(tab, false);
                    // What was typed while the save was under way is unsaved again.
                    let step = state.refresh(tab, store).and(state.read_dates(tab, store));
                    let clean = state.strip.get(tab).is_some_and(|tab| !tab.dirty);
                    if close && clean {
                        return step.join(state.close(tab, store));
                    }
                    if close {
                        state.queue.clear();
                    }
                    step
                }
                Err(error) => {
                    // The item was saved from somewhere else. Whether the tab still closes
                    // is decided by the answer to the question.
                    if error.code.as_str() == "store.conflict" {
                        state.strip.set_conflict(tab, true);
                        return state.ask_conflict(tab, false);
                    }
                    state.save_stopped(tab);
                    Step::effect(Effect::Failed(error))
                }
            }
        }
        Msg::SavedNew(tab, number, answer) => {
            if !state.jobs.finish(&(tab, Job::Save), number) {
                return Step::none();
            }
            let Some(record) = state.records.get_mut(&tab) else {
                return Step::none();
            };
            match answer {
                Ok((doc, stays_off)) => {
                    let doc = doc.into_inner();
                    let item = ItemId::Node(doc.id.clone());
                    if let Page::Request(page) = &mut record.page {
                        page.adopt_id(&doc.id);
                    }
                    record.kind = TabKind::Request;
                    record.target = Some(doc.id);
                    record.base_rev = Some(doc.rev);
                    record.set_baseline(canonical(TabKind::Request, &doc.doc));
                    record.trust = doc.trust;
                    record.deleted = false;
                    record.draft_waits = false;
                    record.dates = None;
                    record.home = Some(Home {
                        collection: doc.collection_id,
                        folder: doc.parent_id,
                    });
                    let close = std::mem::take(&mut record.close_after_save);
                    state.strip.set_conflict(tab, false);
                    let step = state
                        .refresh(tab, store)
                        .and(state.read_dates(tab, store))
                        .join(state.tell_again(tab, store));
                    let clean = state.strip.get(tab).is_some_and(|tab| !tab.dirty);
                    if close && clean {
                        return step.join(state.close(tab, store));
                    }
                    if close {
                        state.queue.clear();
                    }
                    if stays_off {
                        return step.with(Effect::Trust(trust::Msg::Open(item)));
                    }
                    step
                }
                Err(error) => {
                    state.save_stopped(tab);
                    // The name from the dialog stays in the tab, so it is unsaved content.
                    state.refresh(tab, store).with(Effect::Failed(error))
                }
            }
        }
        Msg::CloseAnswer(tab, answer) => match answer {
            CloseAnswer::Cancel => {
                state.queue.clear();
                Step::none()
            }
            CloseAnswer::DontSave => match state.strip.discard(tab) {
                Close::Closed(data) => state.closed(&data, store, true),
                _ => Step::none(),
            },
            CloseAnswer::Save => state.save_and_close(tab, store),
        },
        Msg::ConflictAnswer(tab, answer) => match answer {
            ConflictAnswer::Cancel => {
                state.save_stopped(tab);
                Step::none()
            }
            ConflictAnswer::Overwrite => state.overwrite(tab, store),
            ConflictAnswer::SaveAsNew => state.ask_place(tab, store, true),
        },
        Msg::Place(msg) => {
            let Some(dialog) = &mut state.place else {
                return Step::none();
            };
            let tab = dialog.tab();
            let (step, outcome) = save_request::update(dialog, msg, store, now);
            let step = step.map(Msg::Place);
            match outcome {
                Outcome::Stay => step,
                Outcome::Cancel => {
                    state.place = None;
                    state.save_stopped(tab);
                    step
                }
                Outcome::Save { name, target } => {
                    state.place = None;
                    step.join(state.save_new(tab, &name, &target, store))
                }
            }
        }
        Msg::ClosedInStore(store_id, answer) => {
            if let Err(error) = &answer
                && error.code.as_str() != "store.not_found"
            {
                state.unclosed.push(store_id);
            }
            update(state, Msg::Done(answer), store, now)
        }
        Msg::Done(Ok(())) | Msg::Moved(Ok(())) | Msg::Discarded(_, Ok(())) => Step::none(),
        Msg::Discarded(tab, Err(error)) => {
            // It is still there, and would come back at the next start.
            if let Some(record) = state.records.get_mut(&tab) {
                record.has_draft = true;
            }
            Step::effect(Effect::Failed(error))
        }
        // The neighbour may be a tab that the store has closed already, because its item was
        // deleted a moment ago.
        Msg::Moved(Err(_)) => Step::task(state.tell_order(store)),
        Msg::Done(Err(error)) => {
            // A tab that is gone in the store is no trouble for a call that closes or
            // moves it.
            if error.code.as_str() == "store.not_found" {
                return Step::none();
            }
            Step::effect(Effect::Failed(error))
        }
        Msg::Synced(number, answer) => {
            if !state.lists.finish(&List::Open, number) {
                return Step::none();
            }
            match answer {
                Ok(rows) => state.synced(&rows, store),
                Err(error) => Step::effect(Effect::Failed(error)),
            }
        }
    }
}

impl State {
    /// The page of this tab sent the focus to one of its widgets.
    pub fn note_focus(&mut self, tab: TabId, id: Id) {
        self.remember_focus(tab, Some(id));
    }

    fn remember_focus(&mut self, tab: TabId, focused: Option<Id>) {
        let Some(record) = self.records.get_mut(&tab) else {
            return;
        };
        if focused.as_ref().is_some_and(|id| record.page.owns(tab, id)) {
            record.focus = focused;
        }
    }
}

/// A message of the page of a tab. Messages for a tab that is gone are dropped.
pub fn page_update(
    state: &mut State,
    tab: TabId,
    msg: PageMsg,
    book: &Book,
    now: Instant,
) -> Step<(TabId, PageMsg)> {
    let Some(record) = state.records.get_mut(&tab) else {
        return Step::none();
    };
    let step = match (&mut record.page, msg) {
        (Page::Request(page), PageMsg::Request(msg)) => {
            page_request::update(page, tab, msg, now).map(PageMsg::Request)
        }
        (Page::Collection(page), PageMsg::Collection(msg)) => {
            page_collection::update(page, tab, msg, book, now).map(PageMsg::Collection)
        }
        (Page::Example(page), PageMsg::Example(msg)) => {
            page_example::update(page, tab, msg, now).map(PageMsg::Example)
        }
        (Page::Environment(page), PageMsg::Environment(msg)) => {
            page_environment::update(page, tab, msg, book, now).map(PageMsg::Environment)
        }
        _ => Step::none(),
    };
    step.map(move |msg| (tab, msg))
}

/// After a message of a page: where is the focus now? Asked only when the page did not
/// move it itself.
pub fn ask_focus(tab: TabId) -> Task<Msg> {
    focus::current().map(move |focused| Msg::Focused(tab, focused))
}

/// The entries of the menu of a tab (ui-spec section 5). "Move left" and "Move right" stand
/// in for dragging.
fn menu_items(state: &State, tab: TabId) -> Vec<MenuItem<Msg>> {
    let on = |command| Msg::Command(tab, command);
    let at = state.strip.index_of(tab).unwrap_or(0);
    let count = state.strip.list().len();
    let record = state.records.get(&tab);
    let mut items = vec![
        action("Close", "", on(TabCommand::Close)),
        action("Close others", "", on(TabCommand::CloseOthers)).disabled(count < 2),
        action("Close all", "", on(TabCommand::CloseAll)),
    ];
    if state.strip.get(tab).is_some_and(|tab| tab.preview) {
        // Stands in for the double click.
        items.insert(0, MenuItem::Separator);
        items.insert(0, action("Keep open", "", Msg::Strip(TabEvent::Keep(tab))));
    }
    let request = record.is_some_and(|record| matches!(record.page, Page::Request(_)));
    // A request that is in no collection has no row to show, and neither have the globals.
    let in_tree =
        record.is_some_and(|record| !record.needs_place() && record.kind != TabKind::Globals);
    if request || in_tree {
        items.push(MenuItem::Separator);
    }
    if request {
        items.push(action("Duplicate", "", on(TabCommand::Duplicate)));
    }
    if in_tree {
        items.push(action(
            "Reveal in sidebar",
            "",
            on(TabCommand::RevealInSidebar),
        ));
    }
    items.push(MenuItem::Separator);
    items.push(action("Move left", "", on(TabCommand::MoveLeft)).disabled(at == 0));
    items.push(action("Move right", "", on(TabCommand::MoveRight)).disabled(at + 1 >= count));
    items
}

/// The entries of the list behind the arrow: the open tabs, then the closed ones, both
/// narrowed by the search text.
fn list_items(state: &State, query: &str) -> Vec<MenuItem<Msg>> {
    let needle = query.trim().to_lowercase();
    let matches = |title: &str, method: Option<&str>| {
        needle.is_empty()
            || title.to_lowercase().contains(&needle)
            || method.is_some_and(|method| method.to_lowercase().contains(&needle))
    };
    let hint = |method: Option<&str>| method.map(method_label).unwrap_or_default().to_owned();
    let mut items: Vec<MenuItem<Msg>> = state
        .strip
        .list()
        .iter()
        .filter(|tab| matches(&tab.title, tab.method.as_deref()))
        .map(|tab| {
            let title = if tab.dirty {
                format!("{} •", tab.title)
            } else {
                tab.title.clone()
            };
            action(title, hint(tab.method.as_deref()), Msg::Pick(tab.id))
                .checked(state.active() == Some(tab.id))
        })
        .collect();
    let closed: Vec<MenuItem<Msg>> = state
        .offered()
        .filter(|closed| matches(&closed.title, closed.method.as_deref()))
        .map(|closed| {
            action(
                closed.title.clone(),
                hint(closed.method.as_deref()),
                Msg::Reopen(closed.store_id.clone()),
            )
        })
        .collect();
    if !closed.is_empty() {
        if !items.is_empty() {
            items.push(MenuItem::Separator);
        }
        items.push(heading("Recently closed"));
        items.extend(closed);
    }
    items
}

pub fn tab_bar(state: &State) -> Element<'_, Msg> {
    let icon_of = |tab: &Tab| match state.records.get(&tab.id).map(|record| record.kind) {
        Some(TabKind::Folder) => icons::FOLDER,
        Some(TabKind::Collection) => icons::BOX,
        Some(TabKind::Example) => icons::FILE_TEXT,
        Some(TabKind::Environment) => icons::LAYERS,
        Some(TabKind::Globals) => icons::GLOBE,
        _ => icons::FILE,
    };
    let list = state.list.as_ref().map(|query| {
        let field = search_field("tabs-search", query.edit(), |action| {
            Msg::Query(Hidden(action))
        })
        .id(SEARCH)
        .placeholder("Search tabs");
        let items = list_items(state, query.value());
        let typed = query.value();
        let found: Element<'_, Msg> = if !items.is_empty() {
            search_results(items).width(LIST_WIDTH).into()
        } else if typed.trim().is_empty() {
            empty_note("No tabs yet", [])
        } else {
            let clear = link("Clear search")
                .id(CLEAR_SEARCH)
                .on_press(Msg::ClearQuery)
                .into();
            empty_note(words::nothing_matches(typed), [clear])
        };
        popup(
            column![boxed(field).padding([8, 8]).width(LIST_WIDTH), found],
            Msg::List(false),
        )
        .placement(Placement::BelowEnd)
    });
    let all = popover(
        tooltip(
            icon_button(icons::CHEVRON_DOWN, 14.0, true)
                .id(ALL)
                .on_press(Msg::List(state.list.is_none())),
            commands::command(CommandId::SearchTabs).tooltip(Os::CURRENT),
        ),
        list,
    );
    let new = tooltip(
        icon_button(icons::PLUS, 16.0, true)
            .id(NEW)
            .on_press(Msg::New),
        commands::command(CommandId::NewTab).tooltip(Os::CURRENT),
    );
    let mut strip = tab_strip(&state.strip, icon_of, Msg::Strip)
        .id(STRIP)
        .after(row![new, all].spacing(4));
    if let Some(tab) = state.menu.filter(|tab| state.strip.get(*tab).is_some()) {
        strip = strip.popup(
            tab,
            popup(
                menu(menu_items(state, tab), Msg::MenuClosed).mark_first(true),
                Msg::MenuClosed,
            ),
        );
    }
    strip.into()
}

/// What a page shows beside its own state.
pub struct Around<'a, 'b> {
    /// What its fields know about variables.
    pub fields: &'b Fields<'a>,
    /// The names from the collection down to the item.
    pub path: &'b [&'a str],
    /// A request shows only its top rows; what lies below them comes from [`page_below`], for
    /// the layout with the response at the right.
    pub top_only: bool,
    /// The collection or folder of the page has nothing in it.
    pub holds_nothing: bool,
    pub sending: bool,
    /// Messages can arrive for as long as the server likes.
    pub streaming: bool,
    pub environments: &'a environments::State,
}

/// The page of a tab.
pub fn page_view<'a>(
    state: &'a State,
    tab: TabId,
    around: &Around<'a, '_>,
) -> Element<'a, PageMsg> {
    let note = |text: &'a str| -> Element<'a, PageMsg> {
        panel(boxed(label(text).muted()).center(Fill)).into()
    };
    let Some(record) = state.records.get(&tab) else {
        return note("");
    };
    let title = state.strip.get(tab).map_or("", |tab| tab.title.as_str());
    let path = around.path;
    // An item in the trash has no place in the tree any more.
    let parents = if record.target.is_none() || record.deleted {
        &[][..]
    } else {
        &path[..path.len().saturating_sub(1)]
    };
    let can_save = state.can_save(tab);
    let fields = around.fields;
    let part = if around.top_only {
        page_request::Part::Top
    } else {
        page_request::Part::All
    };
    match &record.page {
        Page::Waiting => {
            let words = later(label(LOADING).muted());
            panel(boxed(words).center(Fill)).into()
        }
        Page::Failed(error) => note(&error.message),
        Page::Request(page) => {
            let mode = if around.streaming {
                page_request::Mode::Streaming
            } else if around.sending {
                page_request::Mode::Sending
            } else {
                page_request::Mode::Idle
            };
            page_request::view(page, fields, parents, title, can_save, mode, part)
                .map(PageMsg::Request)
        }
        Page::Example(page) => {
            let mode = page_request::Mode::Example;
            page_request::view(page.request(), fields, parents, title, can_save, mode, part)
                .map(|msg| PageMsg::Example(page_example::Msg::Request(msg)))
        }
        Page::Collection(page) => {
            let focus = record.focus.as_ref();
            let empty = around.holds_nothing;
            page_collection::view(page, fields, parents, title, can_save, empty, focus)
                .map(PageMsg::Collection)
        }
        Page::Environment(page) => {
            let list = around.environments;
            let row = record.target.as_deref().and_then(|id| list.get(id));
            let is_active = row.is_some_and(|row| list.is_active(&row.id));
            page_environment::view(page, fields, row, is_active, record.focus.as_ref())
                .map(PageMsg::Environment)
        }
    }
}

/// True if the page of the tab comes with a response panel.
pub fn has_response(state: &State, tab: TabId) -> bool {
    matches!(state.page(tab), Some(Page::Request(_) | Page::Example(_)))
}

/// The response panel of an example. The one of a request comes from what was sent.
pub fn example_response(state: &State, tab: TabId) -> Option<Element<'_, PageMsg>> {
    match state.page(tab)? {
        Page::Example(page) => Some(page_example::response(page, tab).map(PageMsg::Example)),
        _ => None,
    }
}

/// What a page with a request shows below its top rows, as a panel of its own, and the height
/// of those top rows. `None` for pages that are one panel.
pub fn page_below<'a>(
    state: &'a State,
    tab: TabId,
    fields: &Fields<'a>,
) -> Option<(Element<'a, PageMsg>, f32)> {
    let below = match state.page(tab)? {
        Page::Request(page) => page_request::below(page, fields).map(PageMsg::Request),
        Page::Example(page) => page_request::below(page.request(), fields)
            .map(|msg| PageMsg::Example(page_example::Msg::Request(msg))),
        _ => return None,
    };
    Some((below, page_request::TOP_HEIGHT))
}

/// The dialog "Save request", while it is open.
pub fn dialog_view(state: &State) -> Option<Element<'_, Msg>> {
    state
        .place
        .as_ref()
        .map(|dialog| save_request::view(dialog).map(Msg::Place))
}
