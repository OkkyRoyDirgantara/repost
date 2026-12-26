//! The Cookies dialog: every cookie of the workspace by domain, to add, change and delete.
//!
//! The jar of the engine is the truth while the app runs. The dialog holds only the names:
//! a value is read from the jar when its cookie is opened.
//!
//! Its second page lists the domains whose cookies scripts may use (FR-COK-02).

use std::collections::BTreeMap;
use std::time::Instant;

use api_core::error::AppError;
use api_engine::cookies::{Cookie, CookieKey, CookieOutcome, CookieUrl};
use api_store::StoreEvent;
use api_ui_kit::focus::Move;
use api_ui_kit::layout::{Center, Element, Fill, Padding, boxed, column, filled, row, scroll};
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::tokens::{metric, radius, size};
use api_ui_kit::widget::button::{icon_button, link, primary, secondary};
use api_ui_kit::widget::dialog::dialog;
use api_ui_kit::widget::empty::empty_note;
use api_ui_kit::widget::field::text_field;
use api_ui_kit::widget::label::{icon, label, paragraph};
use api_ui_kit::widget::pressable::{Look, pressable};
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::{font, icon as icons};
use iced::Task;
use iced::advanced::widget::Id;

use crate::effect::{Effect, Step};
use crate::private::Hidden;
use crate::sending;
use crate::store::{self, Bridge};

pub const DOMAIN: &str = "cookies-domain";
pub const ADD_DOMAIN: &str = "cookies-add-domain";
pub const LIST: &str = "cookies-list";
pub const LINE: &str = "cookies-line";
pub const SAVE: &str = "cookies-save";
pub const CANCEL: &str = "cookies-cancel";
pub const DONE: &str = "cookies-done";
/// Opens the page about scripts, and leads back from it.
pub const FOR_SCRIPTS: &str = "cookies-for-scripts";
pub const BACK: &str = "cookies-back";
pub const SCRIPT_DOMAIN: &str = "cookies-script-domain";
pub const ALLOW: &str = "cookies-allow";
const SCRIPT_RULE: &str = "A script can always use the cookies of the host that its request goes \
    to. Domains in this list are open to every script, with all hosts below them.";
const NO_SCRIPT_DOMAINS: &str = "No other domains. Scripts can't use their cookies.";
pub const EMPTY: &str = "No cookies yet. They appear here when a server sets them.";

/// Domains that are drawn at once. The field above the list finds the others.
const MOST_DOMAINS: usize = 100;
/// What a new cookie looks like before anything is typed.
const NEW_COOKIE: &str = "name=value; Path=/";
const HELP: &str = "As in Set-Cookie: name=value; Path=/; Expires=…; Domain=…; Secure; HttpOnly";

#[derive(Debug, Clone)]
pub enum Msg {
    Domain(Hidden<Action>),
    AddDomain,
    RemoveDomain(String),
    /// Opens the line of a new cookie of this domain.
    New(String),
    Edit(CookieKey),
    Remove(CookieKey),
    Line(Hidden<Action>),
    Save,
    /// Puts the line away.
    Cancel,
    /// `Escape`: first the line, then the dialog.
    Escape,
    /// "Done": what was typed in the line is kept.
    Done,
    Close,
    Kept(Result<(), AppError>),
    /// Shows the domains for scripts.
    ForScripts,
    /// Back to the cookies.
    Back,
    ScriptDomain(Hidden<Action>),
    Allow,
    Forbid(String),
    ScriptDomains(Result<Vec<String>, AppError>),
}

/// The page about scripts.
#[derive(Default)]
struct ForScripts {
    typed: Field,
    problem: Option<&'static str>,
    /// `None` until the store has answered.
    domains: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    key: CookieKey,
    /// Its value cannot be read, because secrets are locked. It can only be deleted.
    locked: bool,
}

struct Editing {
    domain: String,
    /// `None` for a new cookie.
    old: Option<CookieKey>,
    line: Field,
    /// The line as it was opened.
    before: String,
    problem: Option<String>,
}

#[derive(Default)]
pub struct State {
    pub open: bool,
    domain: Field,
    problem: Option<&'static str>,
    entries: BTreeMap<String, Vec<Entry>>,
    /// Domains that were typed here or belong to the request, also without a cookie.
    added: Vec<String>,
    editing: Option<Editing>,
    for_scripts: Option<ForScripts>,
}

fn chip_id(key: &CookieKey) -> String {
    format!("cookies-{}-{}-{}", key.domain, key.path, key.name)
}

pub fn new_id(domain: &str) -> String {
    format!("cookies-new-{domain}")
}

pub fn remove_domain_id(domain: &str) -> String {
    format!("cookies-remove-{domain}")
}

pub fn forbid_id(domain: &str) -> String {
    format!("cookies-forbid-{domain}")
}

pub fn remove_id(domain: &str, path: &str, name: &str) -> String {
    format!("cookies-remove-{domain}-{path}-{name}")
}

/// The host in what was typed, which may also be a whole address.
fn host_in(text: &str) -> Option<String> {
    let text = text.trim();
    let rest = text.split_once("://").map_or(text, |(_, rest)| rest);
    let rest = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let rest = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    let host = match rest.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) && !host.contains(':') => {
            host
        }
        // The brackets of an IPv6 address hold colons of their own.
        Some((host, _)) if host.ends_with(']') => host,
        _ => rest,
    };
    let fits = |c: char| !c.is_whitespace() && !matches!(c, '{' | '}' | ';' | ',' | '=' | '"');
    let host = host
        .chars()
        .all(fits)
        .then(|| CookieUrl::new("https", host, "/"))?;
    (!host.host().is_empty()).then(|| host.host().to_owned())
}

impl State {
    /// Opens the dialog. `address` is the one of the request on the screen.
    pub fn open(
        &mut self,
        address: Option<&str>,
        sending: &mut sending::State,
        store: &Bridge,
    ) -> Task<Msg> {
        *self = Self {
            open: true,
            added: address.and_then(host_in).into_iter().collect(),
            ..Self::default()
        };
        sending.jar().remove_expired(api_store::now_ms());
        self.keep(sending, store)
    }

    pub fn on_event(&mut self, event: &StoreEvent, sending: &sending::State) {
        let changed = matches!(
            event,
            StoreEvent::CookiesChanged { .. } | StoreEvent::SecretsChanged(_)
        );
        if self.open && changed {
            self.read(sending);
        }
    }

    /// Takes the names from the jar.
    pub fn read(&mut self, sending: &sending::State) {
        let now = api_store::now_ms();
        self.entries.clear();
        let mut add = |cookie: &Cookie, locked| {
            if !cookie.is_expired(now) {
                let entries = self.entries.entry(cookie.key.domain.clone()).or_default();
                entries.push(Entry {
                    key: cookie.key.clone(),
                    locked,
                });
            }
        };
        sending.jar().iter().for_each(|cookie| add(cookie, false));
        sending
            .locked_cookies()
            .for_each(|cookie| add(cookie, true));
        for entries in self.entries.values_mut() {
            entries.sort_by(|a, b| (&a.key.name, &a.key.path).cmp(&(&b.key.name, &b.key.path)));
        }
    }

    /// Stores what changed in the jar and shows it.
    fn keep(&mut self, sending: &mut sending::State, store: &Bridge) -> Task<Msg> {
        self.read(sending);
        sending
            .keep_cookies(store)
            .map_or_else(Task::none, |kept| store::ask(kept, Msg::Kept))
    }

    /// The domains that fit what is typed, those of the request first.
    fn domains(&self) -> Vec<&str> {
        let needle = self.domain.value().trim().to_lowercase();
        // A whole address finds its host.
        let host = host_in(&needle);
        let needle = host.as_deref().unwrap_or(&needle);
        let added = self.added.iter().map(String::as_str);
        let stored = self.entries.keys().map(String::as_str);
        let stored = stored.filter(|domain| self.added.iter().all(|other| other != domain));
        added
            .chain(stored)
            .filter(|domain| domain.contains(needle))
            .collect()
    }

    fn edit(&mut self, domain: String, old: Option<CookieKey>, line: String) -> Step<Msg> {
        let mut field = Field::new(line.clone());
        // The first key replaces the example of a new cookie, or only the value of one
        // that is there.
        let now = Instant::now();
        let end = line.find(';').unwrap_or(line.len());
        match line[..end].find('=').filter(|_| old.is_some()) {
            Some(at) => {
                field.perform(&Action::Click(at + 1), now);
                field.perform(&Action::DragTo(end), now);
            }
            None => {
                field.perform(&Action::SelectAll, now);
            }
        }
        self.editing = Some(Editing {
            domain,
            old,
            line: field,
            before: line,
            problem: None,
        });
        Step::effect(Effect::Focus(Move::To(Id::from(LINE))))
    }

    /// Puts the line away. The keyboard goes back to the button that opened it.
    fn cancel(&mut self) -> Step<Msg> {
        let Some(editing) = self.editing.take() else {
            return Step::none();
        };
        let to = match &editing.old {
            Some(key) => chip_id(key),
            None => new_id(&editing.domain),
        };
        Step::effect(Effect::Focus(Move::To(Id::from(to))))
    }

    /// Puts the line into the jar. Leaves it open with a reason if it can't be a cookie.
    fn save(&mut self, sending: &mut sending::State, store: &Bridge) -> Step<Msg> {
        let Some(editing) = &mut self.editing else {
            return Step::none();
        };
        let now = api_store::now_ms();
        let line = editing.line.value();
        // First on a copy: a date in the past would delete the cookie.
        let mut trial = sending.jar().clone();
        let outcome = trial.edit(&editing.domain, line, editing.old.as_ref(), now);
        let problem = match outcome {
            Ok(CookieOutcome::Stored(_)) => None,
            Ok(CookieOutcome::Removed(_)) => {
                Some("This date is in the past. To delete the cookie, use its × button.".to_owned())
            }
            Err(error) => Some(error.to_string()),
        };
        if problem.is_some() {
            editing.problem = problem;
            return Step::effect(Effect::Focus(Move::To(Id::from(LINE))));
        }
        let done = sending
            .jar()
            .edit(&editing.domain, line, editing.old.as_ref(), now);
        if let Ok(CookieOutcome::Stored(key)) = done {
            // The button of the cookie has the keyboard now, also under its new name.
            editing.old = Some(key);
        }
        let back = self.cancel();
        back.and(self.keep(sending, store))
    }
}

pub fn update(
    state: &mut State,
    msg: Msg,
    sending: &mut sending::State,
    store: &Bridge,
    now: Instant,
) -> Step<Msg> {
    match msg {
        Msg::Domain(action) => {
            state.domain.perform(&action, now);
            state.problem = None;
            Step::none()
        }
        Msg::AddDomain => {
            let Some(host) = host_in(state.domain.value()) else {
                state.problem = Some("Type a domain, such as example.com");
                return Step::effect(Effect::Focus(Move::To(Id::from(DOMAIN))));
            };
            state.domain = Field::default();
            state.added.retain(|other| *other != host);
            state.added.insert(0, host.clone());
            state.edit(host, None, NEW_COOKIE.to_owned())
        }
        Msg::RemoveDomain(domain) => {
            state.added.retain(|other| *other != domain);
            state.editing.take_if(|editing| editing.domain == domain);
            sending.jar().remove_domain(&domain);
            let locked = state.entries.get(&domain).into_iter().flatten();
            for entry in locked.filter(|entry| entry.locked) {
                sending.forget_locked(&entry.key);
            }
            Step::task(state.keep(sending, store)).with(Effect::Focus(Move::To(Id::from(DOMAIN))))
        }
        Msg::New(domain) => state.edit(domain, None, NEW_COOKIE.to_owned()),
        Msg::Edit(key) => {
            let line = sending.jar().get(&key).map(Cookie::to_set_cookie);
            match line {
                Some(line) => state.edit(key.domain.clone(), Some(key), line),
                // Deleted by a response in the meantime.
                None => {
                    state.read(sending);
                    Step::none()
                }
            }
        }
        Msg::Remove(key) => {
            state
                .editing
                .take_if(|editing| editing.old.as_ref() == Some(&key));
            // The domain stays on the screen after its last cookie.
            if !state.added.contains(&key.domain) {
                state.added.push(key.domain.clone());
            }
            sending.jar().remove(&key);
            sending.forget_locked(&key);
            Step::task(state.keep(sending, store))
                .with(Effect::Focus(Move::To(Id::from(new_id(&key.domain)))))
        }
        Msg::Line(action) => {
            if let Some(editing) = &mut state.editing {
                editing.line.perform(&action, now);
                editing.problem = None;
            }
            Step::none()
        }
        Msg::Save => state.save(sending, store),
        Msg::Cancel => state.cancel(),
        Msg::Escape if state.editing.is_some() => state.cancel(),
        Msg::ForScripts => {
            state.for_scripts = Some(ForScripts::default());
            let asked = store.handle().cookie_script_domains(store.workspace());
            Step::task(store::ask(asked, Msg::ScriptDomains))
                .with(Effect::Focus(Move::To(Id::from(SCRIPT_DOMAIN))))
        }
        Msg::Back => leave_scripts(state),
        Msg::Escape if state.for_scripts.is_some() => leave_scripts(state),
        Msg::ScriptDomain(action) => {
            if let Some(page) = &mut state.for_scripts {
                page.typed.perform(&action, now);
                page.problem = None;
            }
            Step::none()
        }
        Msg::Allow => {
            let Some(page) = &mut state.for_scripts else {
                return Step::none();
            };
            let focus = Effect::Focus(Move::To(Id::from(SCRIPT_DOMAIN)));
            let Some(host) = host_in(page.typed.value()) else {
                page.problem = Some("Type a domain, such as example.com");
                return Step::effect(focus);
            };
            page.typed = Field::default();
            let handle = store.handle();
            let asked = handle.add_cookie_script_domain(store.workspace(), &host);
            Step::task(store::ask(asked, Msg::ScriptDomains)).with(focus)
        }
        Msg::Forbid(domain) => {
            let handle = store.handle();
            let asked = handle.remove_cookie_script_domain(store.workspace(), domain);
            Step::task(store::ask(asked, Msg::ScriptDomains))
                .with(Effect::Focus(Move::To(Id::from(SCRIPT_DOMAIN))))
        }
        Msg::ScriptDomains(Ok(domains)) => {
            if let Some(page) = &mut state.for_scripts {
                page.domains = Some(domains);
            }
            Step::none()
        }
        Msg::ScriptDomains(Err(error)) => Step::effect(Effect::Failed(error)),
        Msg::Done => {
            let typed = |editing: &Editing| editing.line.value() != editing.before;
            let mut step = Step::none();
            if state.editing.as_ref().is_some_and(typed) {
                step = state.save(sending, store);
                if state.editing.is_some() {
                    return step;
                }
                step.effects.clear();
            }
            state.open = false;
            step
        }
        Msg::Escape | Msg::Close => {
            *state = State::default();
            Step::none()
        }
        Msg::Kept(Ok(())) => Step::none(),
        Msg::Kept(Err(error)) => Step::effect(Effect::Failed(error)),
    }
}

fn leave_scripts(state: &mut State) -> Step<Msg> {
    state.for_scripts = None;
    Step::effect(Effect::Focus(Move::To(Id::from(FOR_SCRIPTS))))
}

fn scripts_view(page: &ForScripts) -> Element<'_, Msg> {
    let name = text_field("cookies-script-domain", page.typed.edit())
        .id(SCRIPT_DOMAIN)
        .placeholder("Type a domain name")
        .on_action(|action| Msg::ScriptDomain(Hidden(action)))
        .on_submit(Msg::Allow);
    let add = secondary("Add domain").id(ALLOW).on_press(Msg::Allow);
    let mut top = column![
        paragraph(SCRIPT_RULE, |t| t.text_muted),
        row![name, add].spacing(8).align_y(Center)
    ]
    .spacing(12);
    if let Some(problem) = page.problem {
        top = top.push(problem_line(problem));
    }
    let list: Element<'_, Msg> = match page.domains.as_deref() {
        None => column![].into(),
        Some([]) => empty_note(NO_SCRIPT_DOMAINS, []),
        Some(domains) => {
            let rows = domains.iter().map(|domain| {
                let remove = icon_button(icons::X, 14.0, false)
                    .id(forbid_id(domain))
                    .on_press(Msg::Forbid(domain.clone()));
                row![
                    boxed(label(domain.as_str())).width(Fill).clip(true),
                    tooltip(remove, "Remove from this list")
                ]
                .height(metric::TABLE_ROW)
                .align_y(Center)
                .into()
            });
            scroll(
                "cookies-script-domains",
                boxed(column(rows)).padding(Padding::ZERO.right(14)),
            )
            .into()
        }
    };
    let list = boxed(list).width(Fill).height(260);
    dialog("Domains for scripts", Msg::Close)
        .width(640.0)
        .body(column![top, list].spacing(16))
        .button(secondary("Back").id(BACK).on_press(Msg::Back))
        .button(secondary("Done").id(DONE).on_press(Msg::Done))
        .into()
}

/// The dialog, while it is open.
pub fn view(state: &State) -> Option<Element<'_, Msg>> {
    if !state.open {
        return None;
    }
    if let Some(page) = &state.for_scripts {
        return Some(scripts_view(page));
    }
    let name = text_field("cookies-domain", state.domain.edit())
        .id(DOMAIN)
        .placeholder("Type a domain name")
        .on_action(|action| Msg::Domain(Hidden(action)))
        .on_submit(Msg::AddDomain);
    let add = secondary("Add domain")
        .id(ADD_DOMAIN)
        .on_press(Msg::AddDomain);
    let mut top = column![row![name, add].spacing(8).align_y(Center)].spacing(6);
    if let Some(problem) = state.problem {
        top = top.push(problem_line(problem));
    }
    let domains = state.domains();
    let list: Element<'_, Msg> = if domains.is_empty() {
        if state.domain.value().trim().is_empty() {
            empty_note(EMPTY, [])
        } else {
            empty_note("No cookies for this domain. Add it to make one.", [])
        }
    } else {
        let more = domains.len().saturating_sub(MOST_DOMAINS);
        let shown = domains
            .into_iter()
            .take(MOST_DOMAINS)
            .map(|domain| group(state, domain));
        let mut all = column(shown).spacing(16).width(Fill);
        if more > 0 {
            let more = format!("{more} more domains. Type a name above to find one.");
            all = all.push(label(more).size(size::SMALL).muted());
        }
        scroll(LIST, boxed(all).padding(Padding::ZERO.right(14))).into()
    };
    Some(
        dialog("Cookies", Msg::Close)
            .width(640.0)
            .body(
                column![
                    top,
                    boxed(list).width(Fill).height(340),
                    link("Domains for scripts")
                        .id(FOR_SCRIPTS)
                        .on_press(Msg::ForScripts)
                ]
                .spacing(12),
            )
            .button(secondary("Done").id(DONE).on_press(Msg::Done))
            .into(),
    )
}

fn problem_line<'a>(problem: &'a str) -> Element<'a, Msg> {
    label(problem).size(size::SMALL).color(|t| t.danger).into()
}

fn group<'a>(state: &'a State, domain: &'a str) -> Element<'a, Msg> {
    let entries = state.entries.get(domain).map_or(&[][..], Vec::as_slice);
    let remove = icon_button(icons::X, 14.0, false)
        .id(remove_domain_id(domain))
        .on_press(Msg::RemoveDomain(domain.to_owned()));
    let hint = match entries.len() {
        0 => "Remove from this list".to_owned(),
        1 => format!("Delete the cookie of {domain}"),
        many => format!("Delete all {many} cookies of {domain}"),
    };
    let count =
        (!entries.is_empty()).then(|| label(entries.len().to_string()).size(size::SMALL).muted());
    let head = row![label(domain).font(font::UI_SEMIBOLD)]
        .push(count)
        .push(api_ui_kit::layout::spring())
        .push(tooltip(remove, hint))
        .spacing(8)
        .align_y(Center);
    let chips = entries.iter().map(|entry| chip(state, entry));
    let add = link("Add cookie")
        .id(new_id(domain))
        .on_press(Msg::New(domain.to_owned()));
    let add = boxed(add).height(metric::PILL).align_y(Center);
    let chips = row(chips).push(add).spacing(8).wrap().vertical_spacing(8);
    let mut all = column![head, chips].spacing(8);
    if let Some(editing) = state
        .editing
        .as_ref()
        .filter(|editing| editing.domain == domain)
    {
        all = all.push(line_view(editing));
    }
    all.into()
}

fn chip<'a>(state: &State, entry: &'a Entry) -> Element<'a, Msg> {
    let key = &entry.key;
    let is_open = state
        .editing
        .as_ref()
        .is_some_and(|open| open.old.as_ref() == Some(key));
    let name = if key.name.is_empty() {
        "(no name)"
    } else {
        key.name.as_str()
    };
    let lock = entry.locked.then(|| icon(icons::LOCK, 12.0));
    let name = pressable(
        row![]
            .push(lock)
            .push(label(name).size(size::SMALL))
            .spacing(6)
            .align_y(Center),
    )
    .id(chip_id(key))
    .height(metric::PILL)
    .padding([0, 8])
    .radius(radius::CHIP)
    .on_press_maybe((!entry.locked).then(|| Msg::Edit(key.clone())))
    .look(move |t, s| Look {
        background: (is_open || s.hovered).then_some(t.selection),
        edge: None,
        text: Some(t.text),
    });
    let hint = if entry.locked {
        "Secrets are locked, so this cookie can't be read. It can be deleted.".to_owned()
    } else {
        format!("Path {}", key.path)
    };
    let remove = icon_button(icons::X, 12.0, false)
        .id(remove_id(&key.domain, &key.path, &key.name))
        .on_press(Msg::Remove(key.clone()));
    let chip = row![tooltip(name, hint), remove].align_y(Center);
    filled(chip, |t| t.surface, radius::CHIP).into()
}

fn line_view(editing: &Editing) -> Element<'_, Msg> {
    let line = text_field("cookies-line", editing.line.edit())
        .id(LINE)
        .font(font::CODE, size::SMALL)
        .on_action(|action| Msg::Line(Hidden(action)))
        .on_submit(Msg::Save);
    let below = match &editing.problem {
        Some(problem) => problem_line(problem),
        None => label(HELP).size(size::SMALL).muted().fill().into(),
    };
    let buttons = row![
        boxed(below).width(Fill),
        secondary("Cancel").id(CANCEL).on_press(Msg::Cancel),
        primary("Save").id(SAVE).on_press(Msg::Save),
    ]
    .spacing(8)
    .align_y(Center);
    column![line, buttons].spacing(8).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_domain_may_be_typed_as_an_address() {
        let host = |text| host_in(text);
        assert_eq!(host(" Shop.Test ").as_deref(), Some("shop.test"));
        assert_eq!(
            host("https://me:pw@shop.test:8443/a?b=c@d").as_deref(),
            Some("shop.test")
        );
        assert_eq!(host("localhost:3000").as_deref(), Some("localhost"));
        assert_eq!(host("http://[::1]:80/").as_deref(), Some("::1"));
        assert_eq!(host("::1").as_deref(), Some("::1"));
        for bad in ["", "  ", "{{base}}/a", "a b", "https://"] {
            assert_eq!(host(bad), None, "{bad}");
        }
    }
}
