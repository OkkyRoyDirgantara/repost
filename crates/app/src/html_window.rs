//! The window next to the app that shows the HTML of a response (FR-RES-11) or what its scripts
//! drew with `pm.visualizer` (FR-SCR-06). Each tab has at most one.
//!
//! The window is a locked process of its own without a network, see `api_scripts::html_window`.
//! This part decides what goes into it: a new response of the tab takes the place of the one
//! before, and the window closes together with its tab.

use std::collections::HashMap;

use api_engine::StoredBody;
use api_scripts::html_window::{HtmlWindow, HtmlWindows, MOST_HTML, Page, WindowEvent, fits};
use api_ui_kit::model::tabs::TabId;
use iced::Task;
use iced::futures::channel::mpsc::UnboundedReceiver;

use crate::effect::{Effect, Step};
use crate::private::Hidden;
use crate::{response, toasts};

pub const TOO_LARGE: &str = "This page is too large to show. The limit is 20 MB.";
pub const UNREADABLE: &str = "The file of this response can't be read any more.";
pub const NO_HTML: &str = "The new response is not HTML.";
pub const NO_VISUAL: &str = "The scripts of the new response made no visualization.";
const BAD_TEMPLATE: &str = "The template of the visualization has an error:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Preview,
    Visualize,
}

/// What a response has for a window.
pub enum Content {
    /// The body, and the character set that its `Content-Type` names.
    Html(StoredBody, Option<String>),
    /// The template that a script filled in and its data, or why the template failed.
    Visual(std::sync::Arc<api_scripts::Visualizer>),
    Nothing,
}

type Read = Result<Box<(Page, Vec<u8>)>, &'static str>;

#[derive(Debug, Clone)]
pub enum Msg {
    /// The answer to the reading with this number.
    Read(TabId, u64, Hidden<Read>),
    /// From the process with this number.
    Event(TabId, u64, WindowEvent),
}

type Events = UnboundedReceiver<WindowEvent>;

/// How a window is opened. A test puts something else here, so it never opens one.
pub trait Opener {
    fn open(&self, page: Page, html: Vec<u8>) -> (Box<dyn Shown>, Events);
}

/// A window that is open. Dropping it closes it.
pub trait Shown {
    fn show(&self, page: Page, html: Vec<u8>);
    fn to_front(&self);
}

impl Opener for HtmlWindows {
    fn open(&self, page: Page, html: Vec<u8>) -> (Box<dyn Shown>, Events) {
        let (window, events) = Self::open(self, page, html);
        (Box::new(window), events)
    }
}

impl Shown for HtmlWindow {
    fn show(&self, page: Page, html: Vec<u8>) {
        Self::show(self, page, html);
    }

    fn to_front(&self) {
        Self::to_front(self);
    }
}

struct Window {
    kind: Kind,
    /// The newest reading for it.
    reading: u64,
    /// The response that is in it, see [`response::State::edition`].
    edition: u64,
    /// The process and its number. `None` until the first page was read.
    shown: Option<(u64, Box<dyn Shown>)>,
}

pub struct State {
    opener: Box<dyn Opener>,
    windows: HashMap<TabId, Window>,
    next: u64,
}

impl Default for State {
    fn default() -> Self {
        #[cfg(not(any(test, feature = "testkit")))]
        let opener = HtmlWindows::default();
        #[cfg(any(test, feature = "testkit"))]
        let opener = crate::testkit::NoWindows;
        Self {
            opener: Box::new(opener),
            windows: HashMap::new(),
            next: 0,
        }
    }
}

impl State {
    /// Whether this system has a program for these windows.
    pub const AVAILABLE: bool = HtmlWindows::AVAILABLE;

    #[cfg(any(test, feature = "testkit"))]
    pub fn use_opener(&mut self, opener: impl Opener + 'static) {
        self.opener = Box::new(opener);
    }

    /// What the window of this tab shows, if there is one.
    pub fn kind(&self, tab: TabId) -> Option<Kind> {
        self.windows.get(&tab).map(|window| window.kind)
    }

    /// A button of the response was pressed. True if its content has to be read with
    /// [`Self::fill`]: what is open already only comes to the front.
    pub fn open(&mut self, tab: TabId, kind: Kind) -> bool {
        let window = self.windows.entry(tab).or_insert(Window {
            kind,
            reading: 0,
            edition: 0,
            shown: None,
        });
        if let Some((_, shown)) = &window.shown {
            shown.to_front();
        }
        let is_new = window.reading == 0 || window.kind != kind;
        // The other kind takes the window that is there.
        window.kind = kind;
        is_new
    }

    /// A tab whose window shows an older response than the tab has now.
    pub fn outdated(&self, edition: impl Fn(TabId) -> Option<u64>) -> Option<TabId> {
        let is_old = |(tab, window): (&TabId, &Window)| {
            let is_old = edition(*tab).is_some_and(|edition| edition != window.edition);
            is_old.then_some(*tab)
        };
        self.windows.iter().find_map(is_old)
    }

    /// Reads what the response has for the window of this tab.
    pub fn fill(
        &mut self,
        tab: TabId,
        title: &str,
        dark: bool,
        response: &response::State,
    ) -> Task<Msg> {
        let Some(window) = self.windows.get_mut(&tab) else {
            return Task::none();
        };
        self.next += 1;
        let number = self.next;
        window.edition = response.edition();
        window.reading = number;
        let page = Page {
            title: title.to_owned(),
            dark,
            ..Page::default()
        };
        let (kind, content) = (window.kind, response.html(window.kind));
        let read = async move {
            let work = move || read(kind, page, content);
            let read = tokio::task::spawn_blocking(work).await;
            read.unwrap_or(Err(UNREADABLE))
        };
        Task::perform(read, move |answer| Msg::Read(tab, number, Hidden(answer)))
    }

    /// Closes the windows of these tabs.
    pub fn forget(&mut self, is_gone: impl Fn(TabId) -> bool) {
        self.windows.retain(|tab, _| !is_gone(*tab));
    }

    pub fn update(&mut self, msg: Msg) -> Step<Msg> {
        match msg {
            Msg::Read(tab, number, answer) => {
                let window = self.windows.get_mut(&tab);
                let Some(window) = window.filter(|window| window.reading == number) else {
                    return Step::none();
                };
                match (answer.into_inner(), &window.shown) {
                    (Ok(page), Some((_, shown))) => {
                        shown.show(page.0, page.1);
                        Step::none()
                    }
                    (Ok(page), None) => {
                        let (shown, events) = self.opener.open(page.0, page.1);
                        window.shown = Some((number, shown));
                        Step::task(Task::run(events, move |event| {
                            Msg::Event(tab, number, event)
                        }))
                    }
                    // The window would go on to show the page of an older response.
                    (Err(why), Some((_, shown))) => {
                        shown.show(Page::default(), notice(why, ""));
                        Step::none()
                    }
                    (Err(why), None) => {
                        self.windows.remove(&tab);
                        Step::effect(Effect::Toast(toasts::New::danger(why)))
                    }
                }
            }
            Msg::Event(tab, number, event) => {
                let of_this = |window: &Window| {
                    let shown = window.shown.as_ref();
                    shown.is_some_and(|(process, _)| *process == number)
                };
                if !self.windows.get(&tab).is_some_and(of_this) {
                    return Step::none();
                }
                match event {
                    WindowEvent::Shown => Step::none(),
                    WindowEvent::Closed => {
                        self.windows.remove(&tab);
                        Step::none()
                    }
                    WindowEvent::Failed(error) => {
                        self.windows.remove(&tab);
                        Step::effect(Effect::Failed(error))
                    }
                }
            }
        }
    }
}

/// Runs on a worker thread: the body can be a file.
fn read(kind: Kind, mut page: Page, content: Content) -> Read {
    let html = match content {
        Content::Html(body, charset) => {
            if body.len() > MOST_HTML as u64 {
                return Err(TOO_LARGE);
            }
            page.charset = charset;
            body.read_all().map_err(|_| UNREADABLE)?.to_vec()
        }
        Content::Visual(visual) => match &visual.html {
            Ok(html) => {
                page.scripts = true;
                page.data = Some(visual.data.clone());
                page.charset = Some("utf-8".to_owned());
                html.clone().into_bytes()
            }
            Err(error) => notice(BAD_TEMPLATE, error),
        },
        Content::Nothing => match kind {
            Kind::Preview => notice(NO_HTML, ""),
            Kind::Visualize => notice(NO_VISUAL, ""),
        },
    };
    if !fits(&page, &html) {
        return Err(TOO_LARGE);
    }
    Ok(Box::new((page, html)))
}

/// A page of the app itself, with the words of `detail` as they are.
fn notice(text: &str, detail: &str) -> Vec<u8> {
    let escape = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    format!(
        "<!doctype html><meta charset=utf-8><meta name=color-scheme content=\"light dark\">\
         <body style=\"font:14px system-ui;margin:24px\"><p>{}</p><pre>{}</pre>",
        escape(text),
        escape(detail)
    )
    .into_bytes()
}
