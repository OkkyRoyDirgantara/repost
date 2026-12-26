//! Central command registry: one table for the menu, the palette, tooltips, shortcuts and the
//! Shortcuts screen (ui-spec section 11).
//!
//! Nothing in here draws or touches the operating system, so every rule can be unit tested
//! (iced_test 0.14 cannot press Cmd or Ctrl).
//!
//! How a command travels:
//! 1. A menu item, the palette or [`gate`] names a [`CommandId`].
//! 2. The app does not run it at once but with [`run_later`].
//! 3. One step later the app checks [`Command::is_enabled`] and runs it.

use std::borrow::Cow;
use std::ops::BitOr;

use api_core::app::APP_NAME;
use iced::Task;
use iced::keyboard::key::{Named, Physical};
use iced::keyboard::{Key, Modifiers};

/// The system whose shortcuts apply. Passed in, so that every table can be tested on one machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Mac,
    Other,
}

impl Os {
    pub const CURRENT: Self = if cfg!(target_os = "macos") {
        Self::Mac
    } else {
        Self::Other
    };
}

/// Who reacts to the shortcut when there is no native menu item for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handler {
    /// The key gate takes the key before any text field sees it.
    Gate,
    /// The focused text widget already knows this key; the gate lets it through.
    TextWidget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuGroup {
    App,
    File,
    Edit,
    View,
    Window,
}

/// The milestone that brings the feature behind a command (roadmap section 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Milestone {
    M1,
    M2,
    M3,
    M4,
    M5,
    M6,
    /// Planned for after M6.
    #[allow(dead_code, reason = "the next plan needs it again")]
    Later,
}

/// The newest milestone whose features exist. Commands of later milestones are in the table but
/// report disabled. Raise this when a milestone is done; for a single command that is ready
/// earlier, lower its `since`.
pub const BUILT: Milestone = Milestone::M6;

/// Facts about the state of the app that decide which commands are enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Facts(u16);

impl Facts {
    pub const NONE: Self = Self(0);
    /// At least one tab is open.
    pub const TAB: Self = Self(1);
    /// The active tab is a request.
    pub const REQUEST: Self = Self(1 << 1);
    /// The active tab can be saved.
    pub const SAVABLE: Self = Self(1 << 2);
    /// A tab was closed and can be opened again.
    pub const CLOSED_TAB: Self = Self(1 << 3);
    /// A text field or an editor has the keyboard focus.
    pub const TEXT: Self = Self(1 << 4);
    /// The focus is in an editor or a response that Find can search.
    pub const SEARCHABLE: Self = Self(1 << 5);
    /// The focus is in a code editor whose content can be beautified.
    pub const EDITOR: Self = Self(1 << 6);
    /// The active request has a response.
    pub const RESPONSE: Self = Self(1 << 7);
    /// Something was deleted and can still be restored.
    pub const DELETED: Self = Self(1 << 8);
    /// A dialog is open and takes all input.
    pub const DIALOG: Self = Self(1 << 9);
    /// The newest thing the user did to the tree is a deletion, and Undo would take it back.
    pub const DELETION: Self = Self(1 << 10);

    #[must_use]
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    /// Whether every fact of `other` holds.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether at least one fact of `other` holds.
    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub fn set(&mut self, fact: Self, on: bool) {
        *self = if on {
            self.with(fact)
        } else {
            self.without(fact)
        };
    }
}

impl BitOr for Facts {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        self.with(other)
    }
}

/// Where a command is enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct When {
    /// All of these must hold.
    pub needs: Facts,
    /// At least one of these must hold, unless there is none in it.
    pub any: Facts,
    /// None of these may hold.
    pub blocked_by: Facts,
}

impl When {
    pub const ALWAYS: Self = Self {
        needs: Facts::NONE,
        any: Facts::NONE,
        blocked_by: Facts::NONE,
    };

    pub const fn holds(self, facts: Facts) -> bool {
        facts.contains(self.needs)
            && (self.any.0 == 0 || facts.intersects(self.any))
            && !facts.intersects(self.blocked_by)
    }

    /// Whether some state of the app enables both. Facts are taken as independent, so this may
    /// say `true` for two conditions that can never meet, but never `false` for two that can.
    pub const fn overlaps(self, other: Self) -> bool {
        !self.needs.intersects(other.blocked_by) && !other.needs.intersects(self.blocked_by)
    }
}

/// Modifiers without left/right and without Caps Lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Mods {
    pub cmd: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl From<Modifiers> for Mods {
    fn from(modifiers: Modifiers) -> Self {
        Self {
            cmd: modifiers.logo(),
            ctrl: modifiers.control(),
            alt: modifiers.alt(),
            shift: modifiers.shift(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyName {
    /// A Latin letter in lower case, a digit or a sign.
    Char(char),
    Enter,
    Tab,
    /// F1 to F12.
    F(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Shortcut {
    pub mods: Mods,
    pub key: KeyName,
}

impl Shortcut {
    /// Text for menus drawn by us, tooltips and the Shortcuts screen: `⇧⌘S` or `Ctrl+Shift+S`.
    pub fn label(self, os: Os) -> String {
        let Self { mods, key } = self;
        // macOS lists modifiers as its own menus do. The other order follows ui-spec section 11.
        let names: [(bool, &str); 4] = match os {
            Os::Mac => [
                (mods.ctrl, "⌃"),
                (mods.alt, "⌥"),
                (mods.shift, "⇧"),
                (mods.cmd, "⌘"),
            ],
            Os::Other => [
                (mods.ctrl, "Ctrl"),
                (mods.shift, "Shift"),
                (mods.alt, "Alt"),
                (mods.cmd, "Win"),
            ],
        };
        let mut parts: Vec<String> = names
            .into_iter()
            .filter(|(held, _)| *held)
            .map(|(_, name)| name.to_owned())
            .collect();
        parts.push(match (key, os) {
            (KeyName::Char(c), _) => c.to_ascii_uppercase().to_string(),
            (KeyName::F(number), _) => format!("F{number}"),
            (KeyName::Enter, Os::Mac) => "↩".to_owned(),
            (KeyName::Enter, Os::Other) => "Enter".to_owned(),
            (KeyName::Tab, Os::Mac) => "⇥".to_owned(),
            (KeyName::Tab, Os::Other) => "Tab".to_owned(),
        });
        parts.join(if os == Os::Mac { "" } else { "+" })
    }
}

/// The application name is never written out in a title (decision K-01).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Title {
    Plain(&'static str),
    /// The word, then the name of the application, as in "Quit" and the name.
    WithApp(&'static str),
}

#[derive(Debug, Clone, Copy)]
pub struct Command {
    pub id: CommandId,
    /// Stable name for the setting `ui.shortcuts` and logs. Never change it.
    pub name: &'static str,
    title: Title,
    /// The macOS menu that shows the command. `None`: palette and shortcut only.
    pub menu: Option<MenuGroup>,
    /// Starts a new block in the menu.
    pub separator_before: bool,
    pub handler: Handler,
    /// Runs again and again while the key is held. Only Undo, Redo and Paste do.
    pub repeats: bool,
    pub when: When,
    pub since: Milestone,
    mac: Option<Shortcut>,
    other: Option<Shortcut>,
}

impl Command {
    pub fn title(&self) -> Cow<'static, str> {
        match self.title {
            Title::Plain(title) => Cow::Borrowed(title),
            Title::WithApp(word) => Cow::Owned(format!("{word} {APP_NAME}")),
        }
    }

    /// The keys that run the command: those the user chose, or those of the table.
    pub fn shortcut(&self, os: Os) -> Option<Shortcut> {
        crate::keymap::shortcut(self, os)
    }

    /// The keys that the table gives it.
    pub const fn default_shortcut(&self, os: Os) -> Option<Shortcut> {
        match os {
            Os::Mac => self.mac,
            Os::Other => self.other,
        }
    }

    pub fn shortcut_label(&self, os: Os) -> Option<String> {
        self.shortcut(os).map(|shortcut| shortcut.label(os))
    }

    /// Text for a tooltip: `Search (⌘K)`, or the title alone without a shortcut.
    pub fn tooltip(&self, os: Os) -> String {
        let title = self.title();
        let title = title.trim_end_matches('…');
        match self.shortcut_label(os) {
            Some(label) => format!("{title} ({label})"),
            None => title.to_owned(),
        }
    }

    /// Whether the feature behind the command exists in this build.
    pub const fn is_built(&self) -> bool {
        self.since as u8 <= BUILT as u8
    }

    /// The one question menu, palette, gate and the app itself ask before running a command.
    pub const fn is_enabled(&self, facts: Facts) -> bool {
        self.is_built() && self.when.holds(facts)
    }

    // The rest builds the table below.

    const fn new(name: &'static str, title: Title, menu: Option<MenuGroup>) -> Self {
        Self {
            // The table macro puts the real id in.
            id: CommandId::About,
            name,
            title,
            menu,
            separator_before: false,
            handler: Handler::Gate,
            repeats: false,
            when: When {
                blocked_by: Facts::DIALOG,
                ..When::ALWAYS
            },
            since: Milestone::M1,
            mac: None,
            other: None,
        }
    }

    const fn keys(mut self, mac: Shortcut, other: Shortcut) -> Self {
        self.mac = Some(mac);
        self.other = Some(other);
        self
    }

    const fn sep(mut self) -> Self {
        self.separator_before = true;
        self
    }

    const fn repeats(mut self) -> Self {
        self.repeats = true;
        self
    }

    const fn text(mut self) -> Self {
        self.handler = Handler::TextWidget;
        self
    }

    const fn needs(mut self, facts: Facts) -> Self {
        self.when.needs = facts;
        self
    }

    const fn needs_one_of(mut self, facts: Facts) -> Self {
        self.when.any = facts;
        self
    }

    /// Also works while a dialog is open.
    const fn in_dialogs(mut self) -> Self {
        self.when.blocked_by = Facts::NONE;
        self
    }

    const fn since(mut self, milestone: Milestone) -> Self {
        self.since = milestone;
        self
    }
}

const NONE: Mods = Mods {
    cmd: false,
    ctrl: false,
    alt: false,
    shift: false,
};
const CMD: Mods = Mods { cmd: true, ..NONE };
const CTRL: Mods = Mods { ctrl: true, ..NONE };

const fn shift(mods: Mods) -> Mods {
    Mods {
        shift: true,
        ..mods
    }
}
const fn alt(mods: Mods) -> Mods {
    Mods { alt: true, ..mods }
}
const fn chr(mods: Mods, key: char) -> Shortcut {
    Shortcut {
        mods,
        key: KeyName::Char(key),
    }
}
const fn key(mods: Mods, key: KeyName) -> Shortcut {
    Shortcut { mods, key }
}
const fn plain(name: &'static str, title: &'static str, menu: Option<MenuGroup>) -> Command {
    Command::new(name, Title::Plain(title), menu)
}
const fn with_app(name: &'static str, word: &'static str, menu: Option<MenuGroup>) -> Command {
    Command::new(name, Title::WithApp(word), menu)
}

/// One list makes the ids and the table, so no id can be without a row.
macro_rules! registry {
    ($($(#[$doc:meta])* $id:ident => $row:expr,)*) => {
        /// Everything the user can trigger. The order is the order in the palette and the menus.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum CommandId {
            $($(#[$doc])* $id,)*
        }

        impl CommandId {
            pub const ALL: &'static [Self] = &[$(Self::$id,)*];

            const fn row(self) -> Command {
                match self {
                    $(Self::$id => Command { id: Self::$id, ..$row },)*
                }
            }
        }
    };
}

use Facts as F;
use KeyName::{Enter, Tab};
use MenuGroup::{App, Edit, File, View, Window};
use Milestone::{M2, M3, M4, M6};

// Shortcuts follow ui-spec section 11. The milestones follow roadmap section 3.
registry! {
    About         => with_app("app.about", "About", Some(App)).since(M6),
    Settings      => plain("app.settings", "Settings…", Some(App)).keys(chr(CMD, ','), chr(CTRL, ',')).sep(),
    Quit          => with_app("app.quit", "Quit", Some(App)).keys(chr(CMD, 'q'), chr(CTRL, 'q')).sep().in_dialogs(),

    /// A new tab holds a new request.
    NewTab        => plain("tab.new", "New Tab", Some(File)).keys(chr(CMD, 't'), chr(CTRL, 't')),
    NewCollection => plain("collection.new", "New Collection", Some(File)),
    NewEnvironment => plain("environment.new", "New Environment", Some(File)).since(M3),
    ReopenTab     => plain("tab.reopen", "Reopen Closed Tab", Some(File)).keys(chr(shift(CMD), 't'), chr(shift(CTRL), 't')).needs(F::CLOSED_TAB),
    Import        => plain("file.import", "Import…", Some(File)).since(M4),
    Export        => plain("file.export", "Export…", Some(File)).since(M4),
    Save          => plain("request.save", "Save", Some(File)).keys(chr(CMD, 's'), chr(CTRL, 's')).needs(F::SAVABLE).sep(),
    SaveAs        => plain("request.save_as", "Save As…", Some(File)).keys(chr(shift(CMD), 's'), chr(shift(CTRL), 's')).needs(F::REQUEST),
    SaveAsExample => plain("response.save_as_example", "Save as Example", Some(File)).needs(F::RESPONSE).since(M3),
    Send          => plain("request.send", "Send", Some(File)).keys(key(CMD, Enter), key(CTRL, Enter)).needs(F::REQUEST).since(M2).sep(),
    CloseTab      => plain("tab.close", "Close Tab", Some(File)).keys(chr(CMD, 'w'), chr(CTRL, 'w')).needs(F::TAB).sep(),

    /// Undo and Redo go to the owner of the focused field, which keeps the history. While no
    /// text field has the focus, Undo takes the last deletion back.
    Undo          => plain("edit.undo", "Undo", Some(Edit)).keys(chr(CMD, 'z'), chr(CTRL, 'z')).needs_one_of(F::TEXT.with(F::DELETION)).in_dialogs().repeats(),
    Redo          => plain("edit.redo", "Redo", Some(Edit)).keys(chr(shift(CMD), 'z'), chr(CTRL, 'y')).needs(F::TEXT).in_dialogs().repeats(),
    Cut           => plain("edit.cut", "Cut", Some(Edit)).keys(chr(CMD, 'x'), chr(CTRL, 'x')).needs(F::TEXT).in_dialogs().text().sep(),
    Copy          => plain("edit.copy", "Copy", Some(Edit)).keys(chr(CMD, 'c'), chr(CTRL, 'c')).needs(F::TEXT).in_dialogs().text(),
    Paste         => plain("edit.paste", "Paste", Some(Edit)).keys(chr(CMD, 'v'), chr(CTRL, 'v')).needs(F::TEXT).in_dialogs().text().repeats(),
    SelectAll     => plain("edit.select_all", "Select All", Some(Edit)).keys(chr(CMD, 'a'), chr(CTRL, 'a')).needs(F::TEXT).in_dialogs().text(),
    /// Searches the response or the editor that has the focus.
    Find          => plain("edit.find", "Find", Some(Edit)).keys(chr(CMD, 'f'), chr(CTRL, 'f')).needs(F::SEARCHABLE).since(M2).sep(),
    Beautify      => plain("edit.beautify", "Beautify", Some(Edit)).keys(chr(alt(CMD), 'b'), chr(alt(shift(NONE)), 'f')).needs(F::EDITOR).since(M2),
    RestoreLastDeleted => plain("edit.restore_last_deleted", "Restore Last Deleted", Some(Edit)).needs(F::DELETED).since(M3).sep(),

    Search        => plain("view.search", "Search…", Some(View)).keys(chr(CMD, 'k'), chr(CTRL, 'k')),
    Palette       => plain("view.palette", "Command Palette…", Some(View)).keys(chr(shift(CMD), 'p'), chr(shift(CTRL), 'p')),
    /// The list of open and recently closed tabs.
    SearchTabs    => plain("view.search_tabs", "Search Tabs…", Some(View)).keys(chr(shift(CMD), 'a'), chr(shift(CTRL), 'a')),
    FocusUrl      => plain("view.focus_url", "Go to URL", Some(View)).keys(chr(CMD, 'l'), chr(CTRL, 'l')).needs(F::REQUEST),
    ToggleSidebar => plain("view.sidebar", "Toggle Sidebar", Some(View)).keys(chr(CMD, '\\'), chr(CTRL, '\\')).sep(),
    ToggleRight   => plain("view.right_panel", "Toggle Right Panel", Some(View)),
    ToggleConsole => plain("view.console", "Toggle Console", Some(View)).keys(chr(alt(CMD), 'c'), chr(shift(CTRL), 'y')).since(M2),
    /// The three Show commands open the sidebar if needed and move the focus to its list.
    ShowItems     => plain("view.show_items", "Show Items", Some(View)).sep(),
    ShowEnvironments => plain("view.show_environments", "Show Environments", Some(View)).since(M3),
    ShowHistory   => plain("view.show_history", "Show History", Some(View)).since(M2),
    /// The variables that every request can use.
    Globals       => plain("view.globals", "Globals", Some(View)).since(M3),
    /// Only in the footer, on a request and in the command palette.
    Cookies       => plain("tools.cookies", "Cookies…", None).since(M2),
    ResponseBottom => plain("view.response_bottom", "Response Position: Bottom", Some(View)).needs(F::REQUEST).since(M2).sep(),
    ResponseRight => plain("view.response_right", "Response Position: Right", Some(View)).needs(F::REQUEST).since(M2),
    /// F6 walks through the areas of the window, also from inside an editor.
    NextArea      => plain("view.next_area", "Next Area", Some(View)).keys(key(NONE, KeyName::F(6)), key(NONE, KeyName::F(6))).sep(),
    PreviousArea  => plain("view.previous_area", "Previous Area", Some(View)).keys(key(shift(NONE), KeyName::F(6)), key(shift(NONE), KeyName::F(6))),

    NextTab       => plain("tab.next", "Next Tab", Some(Window)).keys(key(CTRL, Tab), key(CTRL, Tab)).needs(F::TAB).sep(),
    PreviousTab   => plain("tab.previous", "Previous Tab", Some(Window)).keys(key(shift(CTRL), Tab), key(shift(CTRL), Tab)).needs(F::TAB),
}

const COUNT: usize = CommandId::ALL.len();

/// The table, in the order of [`CommandId::ALL`].
pub static COMMANDS: [Command; COUNT] = {
    let mut table = [CommandId::About.row(); COUNT];
    let mut index = 0;
    while index < COUNT {
        table[index] = CommandId::ALL[index].row();
        index += 1;
    }
    table
};

pub const fn command(id: CommandId) -> Command {
    id.row()
}

pub fn by_name(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.name == name)
}

/// The shortcut a key press stands for, whether a command uses it or not.
///
/// `key` is the key without modifiers, as iced reports it. For layouts without Latin letters the
/// physical key decides, the same rule iced uses for copy and paste.
pub fn shortcut_of(key: &Key, physical: Physical, modifiers: Modifiers) -> Option<Shortcut> {
    let key = match key {
        Key::Named(Named::Enter) => KeyName::Enter,
        Key::Named(Named::Tab) => KeyName::Tab,
        Key::Named(named) => KeyName::F(function_key(*named)?),
        Key::Character(_) => KeyName::Char(key.to_latin(physical)?.to_ascii_lowercase()),
        Key::Unidentified => return None,
    };
    Some(Shortcut {
        mods: modifiers.into(),
        key,
    })
}

fn function_key(named: Named) -> Option<u8> {
    Some(match named {
        Named::F1 => 1,
        Named::F2 => 2,
        Named::F3 => 3,
        Named::F4 => 4,
        Named::F5 => 5,
        Named::F6 => 6,
        Named::F7 => 7,
        Named::F8 => 8,
        Named::F9 => 9,
        Named::F10 => 10,
        Named::F11 => 11,
        Named::F12 => 12,
        _ => return None,
    })
}

/// The pure key mapping: which command does this key press mean, if any?
///
/// The command may be disabled. If several commands share the shortcut in different contexts,
/// the one that is enabled now wins.
pub fn resolve(
    os: Os,
    facts: Facts,
    key: &Key,
    physical: Physical,
    modifiers: Modifiers,
) -> Option<&'static Command> {
    let pressed = shortcut_of(key, physical, modifiers)?;
    let mut matching = COMMANDS
        .iter()
        .filter(|command| command.shortcut(os) == Some(pressed));
    let first = matching.next()?;
    if first.is_enabled(facts) {
        return Some(first);
    }
    Some(
        matching
            .find(|command| command.is_enabled(facts))
            .unwrap_or(first),
    )
}

/// What the key gate does with a key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict<T> {
    /// Not ours: the focused field gets the key.
    Pass,
    /// Nothing happens: a held key must not send a request twice, the shortcut of a disabled
    /// command must not type a letter, and neither must a Cmd key that is no command at all.
    Swallow,
    Run(T),
}

impl<T> Verdict<T> {
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Verdict<U> {
        match self {
            Self::Pass => Verdict::Pass,
            Self::Swallow => Verdict::Swallow,
            Self::Run(value) => Verdict::Run(f(value)),
        }
    }
}

/// The gate's decision for one key press.
pub fn gate(
    os: Os,
    facts: Facts,
    key: &Key,
    physical: Physical,
    modifiers: Modifiers,
    repeat: bool,
) -> Verdict<CommandId> {
    match resolve(os, facts, key, physical, modifiers) {
        None if types_by_accident(key, modifiers) => Verdict::Swallow,
        None => Verdict::Pass,
        Some(command) if command.handler == Handler::TextWidget => Verdict::Pass,
        Some(command) if !command.is_enabled(facts) || (repeat && !command.repeats) => {
            Verdict::Swallow
        }
        Some(command) => Verdict::Run(command.id),
    }
}

/// Whether a key that is no command would still put a letter into the focused field.
///
/// iced 0.14 types the letter of every key pressed with Cmd held: "k" for Cmd+K, and just the
/// same "n" for Cmd+N, "1" for Cmd+1 or a space for Cmd+Space, which no command uses. Nothing
/// is ever typed with Cmd (or the Windows key) held, so the gate swallows such a key. Keys that
/// type nothing, such as the arrows and Backspace, pass: with Cmd they move and delete by line.
/// Ctrl is not in this rule: with Ctrl the system reports a control character, which the text
/// widgets ignore, and AltGr arrives as Ctrl+Alt and must type.
fn types_by_accident(key: &Key, modifiers: Modifiers) -> bool {
    modifiers.logo() && matches!(key, Key::Character(_) | Key::Named(Named::Space))
}

/// Runs a command one step later: `update` gets `run(id)` as its next message.
///
/// iced hands key presses to the widgets *after* messages from outside (the native menu) that
/// arrived in the same turn. Run at once, Save would miss a letter typed just before Cmd+S.
/// Commands from the gate and the palette take the same path, so there is only one.
pub fn run_later<Message>(id: CommandId, run: impl FnOnce(CommandId) -> Message) -> Task<Message>
where
    Message: Send + 'static,
{
    Task::done(run(id))
}

/// Two commands that would answer to the same key press in some state of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conflict {
    pub os: Os,
    pub shortcut: Shortcut,
    pub first: CommandId,
    pub second: CommandId,
}

/// Checks a table: no two commands may share a shortcut in the same context.
pub fn conflicts(commands: &[Command]) -> Vec<Conflict> {
    let mut found = Vec::new();
    for os in [Os::Mac, Os::Other] {
        for (index, first) in commands.iter().enumerate() {
            let Some(shortcut) = first.default_shortcut(os) else {
                continue;
            };
            for second in commands.iter().skip(index + 1) {
                if second.default_shortcut(os) == Some(shortcut) && first.when.overlaps(second.when)
                {
                    found.push(Conflict {
                        os,
                        shortcut,
                        first: first.id,
                        second: second.id,
                    });
                }
            }
        }
    }
    found
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use iced::keyboard::key::Code;

    /// A request tab with the focus in its URL field.
    const EDITING: Facts = Facts::TAB
        .with(Facts::REQUEST)
        .with(Facts::SAVABLE)
        .with(Facts::TEXT);

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }
    fn mac(key: Key, code: Code, modifiers: Modifiers) -> Option<CommandId> {
        resolve(Os::Mac, EDITING, &key, Physical::Code(code), modifiers).map(|command| command.id)
    }
    fn ask(facts: Facts, c: &str, code: Code, repeat: bool) -> Verdict<CommandId> {
        gate(
            Os::Mac,
            facts,
            &ch(c),
            Physical::Code(code),
            Modifiers::LOGO,
            repeat,
        )
    }

    #[test]
    fn the_table_has_one_row_per_id_in_the_same_order() {
        assert_eq!(COMMANDS.len(), CommandId::ALL.len());
        for (row, id) in COMMANDS.iter().zip(CommandId::ALL) {
            assert_eq!(row.id, *id);
            assert_eq!(command(*id).name, row.name);
        }
    }

    #[test]
    fn names_are_unique_and_lead_back_to_the_command() {
        for (i, a) in COMMANDS.iter().enumerate() {
            for b in &COMMANDS[i + 1..] {
                assert_ne!(a.name, b.name);
            }
            assert_eq!(by_name(a.name).map(|c| c.id), Some(a.id));
            assert!(!a.title().is_empty());
        }
        assert!(by_name("no.such.command").is_none());
    }

    #[test]
    fn no_two_commands_share_a_shortcut_in_the_same_context() {
        assert_eq!(conflicts(&COMMANDS), []);
    }

    #[test]
    fn a_shared_shortcut_is_a_conflict_only_where_both_commands_are_enabled() {
        let shortcut = chr(CMD, 'e');
        let in_dialog = plain("a", "A", None)
            .keys(shortcut, shortcut)
            .needs(Facts::DIALOG)
            .in_dialogs();
        let outside = plain("b", "B", None).keys(shortcut, shortcut);
        let anywhere = plain("c", "C", None).keys(shortcut, shortcut).in_dialogs();
        // `outside` is blocked by dialogs, `in_dialog` needs one: they never meet.
        assert_eq!(conflicts(&[in_dialog, outside]), []);
        let both = conflicts(&[in_dialog, anywhere]);
        assert_eq!(both.len(), 2, "once per system: {both:?}");
        assert_eq!(both[0].shortcut, shortcut);
        assert_eq!(conflicts(&[outside, anywhere]).len(), 2);
        // Different keys never clash.
        let other_key = plain("d", "D", None)
            .keys(chr(CMD, 'r'), chr(CTRL, 'r'))
            .in_dialogs();
        assert_eq!(conflicts(&[anywhere, other_key]), []);
    }

    #[test]
    fn every_shortcut_needs_a_key_that_never_types() {
        for os in [Os::Mac, Os::Other] {
            for command in &COMMANDS {
                if let Some(s) = command.shortcut(os) {
                    // Shift+Alt+F on Windows and Linux is the one exception, taken from Postman.
                    let ok = s.mods.cmd
                        || s.mods.ctrl
                        || matches!(s.key, KeyName::F(_))
                        || command.id == CommandId::Beautify;
                    assert!(ok, "{:?} would swallow normal typing", command.id);
                }
            }
        }
    }

    #[test]
    fn required_shortcuts_on_mac() {
        let c = Modifiers::LOGO;
        assert_eq!(mac(ch("k"), Code::KeyK, c), Some(CommandId::Search));
        assert_eq!(mac(ch("s"), Code::KeyS, c), Some(CommandId::Save));
        assert_eq!(mac(ch("f"), Code::KeyF, c), Some(CommandId::Find));
        assert_eq!(mac(ch("t"), Code::KeyT, c), Some(CommandId::NewTab));
        assert_eq!(mac(ch("w"), Code::KeyW, c), Some(CommandId::CloseTab));
        assert_eq!(mac(ch("l"), Code::KeyL, c), Some(CommandId::FocusUrl));
        assert_eq!(mac(ch(","), Code::Comma, c), Some(CommandId::Settings));
        assert_eq!(
            mac(ch("\\"), Code::Backslash, c),
            Some(CommandId::ToggleSidebar)
        );
        assert_eq!(
            mac(Key::Named(Named::Enter), Code::Enter, c),
            Some(CommandId::Send)
        );
        assert_eq!(
            mac(ch("s"), Code::KeyS, c | Modifiers::SHIFT),
            Some(CommandId::SaveAs)
        );
        // Some layouts report the shifted letter in upper case.
        assert_eq!(
            mac(ch("S"), Code::KeyS, c | Modifiers::SHIFT),
            Some(CommandId::SaveAs)
        );
        assert_eq!(
            mac(ch("a"), Code::KeyA, c | Modifiers::SHIFT),
            Some(CommandId::SearchTabs)
        );
        assert_eq!(
            mac(ch("c"), Code::KeyC, c | Modifiers::ALT),
            Some(CommandId::ToggleConsole)
        );
    }

    #[test]
    fn keys_without_a_letter() {
        let none = Modifiers::empty();
        assert_eq!(
            mac(Key::Named(Named::F6), Code::F6, none),
            Some(CommandId::NextArea)
        );
        assert_eq!(
            mac(Key::Named(Named::F6), Code::F6, Modifiers::SHIFT),
            Some(CommandId::PreviousArea)
        );
        assert_eq!(mac(Key::Named(Named::F5), Code::F5, none), None);
        // Control, not Command, also on macOS.
        assert_eq!(
            mac(Key::Named(Named::Tab), Code::Tab, Modifiers::CTRL),
            Some(CommandId::NextTab)
        );
        assert_eq!(
            mac(
                Key::Named(Named::Tab),
                Code::Tab,
                Modifiers::CTRL | Modifiers::SHIFT
            ),
            Some(CommandId::PreviousTab)
        );
        // A plain Tab moves the focus and is none of our business.
        assert_eq!(mac(Key::Named(Named::Tab), Code::Tab, none), None);
        assert_eq!(
            mac(Key::Named(Named::Tab), Code::Tab, Modifiers::LOGO),
            None
        );
    }

    #[test]
    fn modifiers_must_match_exactly() {
        assert_eq!(mac(ch("k"), Code::KeyK, Modifiers::empty()), None);
        assert_eq!(mac(ch("k"), Code::KeyK, Modifiers::SHIFT), None);
        assert_eq!(mac(ch("k"), Code::KeyK, Modifiers::CTRL), None);
        assert_eq!(
            mac(ch("k"), Code::KeyK, Modifiers::LOGO | Modifiers::ALT),
            None
        );
        assert_eq!(
            mac(Key::Named(Named::Enter), Code::Enter, Modifiers::empty()),
            None
        );
        assert_eq!(
            mac(Key::Named(Named::Enter), Code::Enter, Modifiers::SHIFT),
            None
        );
    }

    #[test]
    fn control_is_used_elsewhere_and_command_is_not() {
        let other = |m| {
            resolve(Os::Other, EDITING, &ch("k"), Physical::Code(Code::KeyK), m)
                .map(|command| command.id)
        };
        assert_eq!(other(Modifiers::CTRL), Some(CommandId::Search));
        assert_eq!(other(Modifiers::LOGO), None);
        let redo = resolve(
            Os::Other,
            EDITING,
            &ch("y"),
            Physical::Code(Code::KeyY),
            Modifiers::CTRL,
        );
        assert_eq!(redo.map(|command| command.id), Some(CommandId::Redo));
    }

    #[test]
    fn alt_gr_text_is_not_a_shortcut_on_windows() {
        // AltGr arrives as Ctrl+Alt. It must stay text on layouts such as German or Polish.
        for command in &COMMANDS {
            if let Some(s) = command.shortcut(Os::Other) {
                assert!(
                    !(s.mods.ctrl && s.mods.alt),
                    "{:?} collides with AltGr",
                    command.id
                );
            }
        }
    }

    #[test]
    fn non_latin_layout_uses_the_physical_key() {
        // Cyrillic "л" sits on the K key, "с" on the C key.
        assert_eq!(
            mac(ch("л"), Code::KeyK, Modifiers::LOGO),
            Some(CommandId::Search)
        );
        assert_eq!(
            mac(ch("с"), Code::KeyC, Modifiers::LOGO),
            Some(CommandId::Copy)
        );
    }

    #[test]
    fn latin_layout_uses_the_letter_not_the_position() {
        // Dvorak: the letter K is on the physical V key.
        assert_eq!(
            mac(ch("k"), Code::KeyV, Modifiers::LOGO),
            Some(CommandId::Search)
        );
    }

    #[test]
    fn dead_and_unknown_keys_are_ignored() {
        assert_eq!(mac(Key::Unidentified, Code::KeyK, Modifiers::LOGO), None);
        assert_eq!(
            mac(Key::Named(Named::Escape), Code::Escape, Modifiers::LOGO),
            None
        );
        assert_eq!(mac(ch(""), Code::KeyK, Modifiers::LOGO), None);
    }

    #[test]
    fn the_gate_leaves_clipboard_keys_to_the_text_widget() {
        for (c, code) in [
            ("c", Code::KeyC),
            ("x", Code::KeyX),
            ("v", Code::KeyV),
            ("a", Code::KeyA),
        ] {
            assert!(mac(ch(c), code, Modifiers::LOGO).is_some());
            assert_eq!(ask(EDITING, c, code, false), Verdict::Pass);
            // Also without a focused field: nobody takes the key, and nothing is typed.
            assert_eq!(ask(Facts::NONE, c, code, false), Verdict::Pass);
        }
        // iced 0.14 text widgets have no undo, so the gate must take it.
        assert_eq!(
            ask(EDITING, "z", Code::KeyZ, false),
            Verdict::Run(CommandId::Undo)
        );
    }

    #[test]
    fn only_undo_redo_and_paste_repeat() {
        let repeating: Vec<CommandId> = COMMANDS
            .iter()
            .filter(|command| command.repeats)
            .map(|command| command.id)
            .collect();
        assert_eq!(
            repeating,
            [CommandId::Undo, CommandId::Redo, CommandId::Paste]
        );
    }

    #[test]
    fn a_held_key_runs_a_command_once() {
        assert_eq!(ask(EDITING, "s", Code::KeyS, true), Verdict::Swallow);
        assert_eq!(ask(EDITING, "k", Code::KeyK, true), Verdict::Swallow);
        assert_eq!(
            ask(EDITING, "z", Code::KeyZ, true),
            Verdict::Run(CommandId::Undo)
        );
        // Cmd+J is no command, and it must not type "j" either, held or not.
        assert_eq!(ask(EDITING, "j", Code::KeyJ, true), Verdict::Swallow);
        let enter = |repeat| {
            gate(
                Os::Mac,
                EDITING,
                &Key::Named(Named::Enter),
                Physical::Code(Code::Enter),
                Modifiers::LOGO,
                repeat,
            )
        };
        // Send is never passed on to the editor, held or not, built or not.
        assert_ne!(enter(false), Verdict::Pass);
        assert_eq!(enter(true), Verdict::Swallow);
    }

    #[test]
    fn a_disabled_command_runs_nothing_and_types_nothing() {
        // Save needs a tab that can be saved.
        assert_eq!(
            ask(EDITING, "s", Code::KeyS, false),
            Verdict::Run(CommandId::Save)
        );
        assert_eq!(ask(Facts::TEXT, "s", Code::KeyS, false), Verdict::Swallow);
        // A dialog blocks the commands of the window behind it, but not text editing and Quit.
        let dialog = EDITING | Facts::DIALOG;
        assert_eq!(ask(dialog, "s", Code::KeyS, false), Verdict::Swallow);
        assert_eq!(ask(dialog, "k", Code::KeyK, false), Verdict::Swallow);
        assert_eq!(
            ask(dialog, "z", Code::KeyZ, false),
            Verdict::Run(CommandId::Undo)
        );
        assert_eq!(
            ask(dialog, "q", Code::KeyQ, false),
            Verdict::Run(CommandId::Quit)
        );
        assert!(command(CommandId::Paste).is_enabled(dialog));
        // Undo without a focused field and without a deletion has nothing to undo. Redo is for
        // text alone.
        assert_eq!(ask(Facts::TAB, "z", Code::KeyZ, false), Verdict::Swallow);
        let deleted = Facts::TAB | Facts::DELETION;
        assert_eq!(
            ask(deleted, "z", Code::KeyZ, false),
            Verdict::Run(CommandId::Undo)
        );
        assert!(!command(CommandId::Redo).is_enabled(deleted));
    }

    #[test]
    fn commands_of_later_milestones_exist_but_are_disabled() {
        let everything = Facts(u16::MAX).without(Facts::DIALOG);
        for command in &COMMANDS {
            assert_eq!(command.is_built(), command.since <= BUILT);
            assert_eq!(
                command.is_enabled(everything),
                command.since <= BUILT,
                "{:?}",
                command.id
            );
        }
        // The shortcut of a command that cannot run now is taken all the same, so
        // Cmd+Option+B types nothing.
        let no_editor = everything.without(Facts::EDITOR);
        assert!(!command(CommandId::Beautify).is_enabled(no_editor));
        let verdict = gate(
            Os::Mac,
            no_editor,
            &ch("b"),
            Physical::Code(Code::KeyB),
            Modifiers::LOGO | Modifiers::ALT,
            false,
        );
        assert_eq!(verdict, Verdict::Swallow);
        // What M1 promises is there (roadmap section 3).
        for id in [
            CommandId::Settings,
            CommandId::Quit,
            CommandId::NewTab,
            CommandId::CloseTab,
            CommandId::ReopenTab,
            CommandId::Save,
            CommandId::SaveAs,
            CommandId::Undo,
            CommandId::Paste,
            CommandId::Search,
            CommandId::Palette,
            CommandId::ToggleSidebar,
            CommandId::ToggleRight,
            CommandId::NextArea,
            CommandId::ShowItems,
        ] {
            assert!(command(id).is_built(), "{id:?}");
        }
    }

    #[test]
    fn facts_combine() {
        let mut facts = Facts::TAB | Facts::TEXT;
        assert!(facts.contains(Facts::TAB));
        assert!(!facts.contains(Facts::TAB | Facts::REQUEST));
        assert!(facts.intersects(Facts::TAB | Facts::REQUEST));
        facts.set(Facts::REQUEST, true);
        facts.set(Facts::TEXT, false);
        assert_eq!(facts, Facts::TAB | Facts::REQUEST);
        assert!(When::ALWAYS.holds(Facts::NONE));
        let one_of = When {
            any: Facts::TEXT | Facts::DELETION,
            ..When::ALWAYS
        };
        assert!(!one_of.holds(Facts::TAB));
        assert!(one_of.holds(Facts::TEXT) && one_of.holds(Facts::TAB | Facts::DELETION));
        assert!(Facts::default().contains(Facts::NONE));
    }

    #[test]
    fn labels() {
        let label_of = |id, os| command(id).shortcut_label(os);
        assert_eq!(label_of(CommandId::SaveAs, Os::Mac).as_deref(), Some("⇧⌘S"));
        assert_eq!(label_of(CommandId::Send, Os::Mac).as_deref(), Some("⌘↩"));
        assert_eq!(
            label_of(CommandId::ToggleConsole, Os::Mac).as_deref(),
            Some("⌥⌘C")
        );
        assert_eq!(label_of(CommandId::NextTab, Os::Mac).as_deref(), Some("⌃⇥"));
        assert_eq!(
            label_of(CommandId::PreviousArea, Os::Mac).as_deref(),
            Some("⇧F6")
        );
        assert_eq!(
            label_of(CommandId::ToggleSidebar, Os::Mac).as_deref(),
            Some("⌘\\")
        );
        assert_eq!(
            label_of(CommandId::SaveAs, Os::Other).as_deref(),
            Some("Ctrl+Shift+S")
        );
        assert_eq!(
            label_of(CommandId::Send, Os::Other).as_deref(),
            Some("Ctrl+Enter")
        );
        // Written as in ui-spec section 11.
        assert_eq!(
            label_of(CommandId::Beautify, Os::Other).as_deref(),
            Some("Shift+Alt+F")
        );
        assert_eq!(
            label_of(CommandId::PreviousTab, Os::Other).as_deref(),
            Some("Ctrl+Shift+Tab")
        );
        assert_eq!(
            label_of(CommandId::NextArea, Os::Other).as_deref(),
            Some("F6")
        );
        assert_eq!(label_of(CommandId::About, Os::Mac), None);
    }

    #[test]
    fn titles_and_tooltips() {
        assert_eq!(command(CommandId::Quit).title(), format!("Quit {APP_NAME}"));
        assert_eq!(
            command(CommandId::About).title(),
            format!("About {APP_NAME}")
        );
        assert_eq!(command(CommandId::Search).title(), "Search…");
        assert_eq!(command(CommandId::Search).tooltip(Os::Mac), "Search (⌘K)");
        assert_eq!(
            command(CommandId::Search).tooltip(Os::Other),
            "Search (Ctrl+K)"
        );
        assert_eq!(command(CommandId::ShowItems).tooltip(Os::Mac), "Show Items");
    }

    /// The key press that a shortcut stands for, as iced reports it.
    fn press_of(shortcut: Shortcut) -> (Key, Physical, Modifiers) {
        let key = match shortcut.key {
            KeyName::Char(c) => Key::Character(c.to_string().into()),
            KeyName::Enter => Key::Named(Named::Enter),
            KeyName::Tab => Key::Named(Named::Tab),
            KeyName::F(6) => Key::Named(Named::F6),
            KeyName::F(other) => panic!("no key for F{other} in this test"),
        };
        let mut modifiers = Modifiers::empty();
        modifiers.set(Modifiers::LOGO, shortcut.mods.cmd);
        modifiers.set(Modifiers::CTRL, shortcut.mods.ctrl);
        modifiers.set(Modifiers::ALT, shortcut.mods.alt);
        modifiers.set(Modifiers::SHIFT, shortcut.mods.shift);
        let unknown = Physical::Unidentified(iced::keyboard::key::NativeCode::Unidentified);
        (key, unknown, modifiers)
    }

    /// ui-spec section 11, row by row, for both systems.
    #[test]
    fn the_shortcut_table_of_the_ui_spec_row_by_row() {
        use CommandId as C;
        let rows = [
            (C::Send, "⌘↩", "Ctrl+Enter"),
            (C::Save, "⌘S", "Ctrl+S"),
            (C::SaveAs, "⇧⌘S", "Ctrl+Shift+S"),
            (C::NewTab, "⌘T", "Ctrl+T"),
            (C::CloseTab, "⌘W", "Ctrl+W"),
            (C::ReopenTab, "⇧⌘T", "Ctrl+Shift+T"),
            (C::Undo, "⌘Z", "Ctrl+Z"),
            (C::Redo, "⇧⌘Z", "Ctrl+Y"),
            (C::SearchTabs, "⇧⌘A", "Ctrl+Shift+A"),
            (C::Search, "⌘K", "Ctrl+K"),
            (C::Palette, "⇧⌘P", "Ctrl+Shift+P"),
            (C::ToggleSidebar, "⌘\\", "Ctrl+\\"),
            (C::ToggleConsole, "⌥⌘C", "Ctrl+Shift+Y"),
            (C::Beautify, "⌥⌘B", "Shift+Alt+F"),
            (C::Find, "⌘F", "Ctrl+F"),
            (C::NextArea, "F6", "F6"),
            (C::PreviousArea, "⇧F6", "Shift+F6"),
            (C::NextTab, "⌃⇥", "Ctrl+Tab"),
            (C::PreviousTab, "⌃⇧⇥", "Ctrl+Shift+Tab"),
            (C::FocusUrl, "⌘L", "Ctrl+L"),
            (C::Settings, "⌘,", "Ctrl+,"),
        ];
        for (id, mac, other) in rows {
            let row = command(id);
            assert_eq!(row.shortcut_label(Os::Mac).as_deref(), Some(mac), "{id:?}");
            assert_eq!(
                row.shortcut_label(Os::Other).as_deref(),
                Some(other),
                "{id:?}"
            );
        }
        // Outside the table only the keys of the system have a shortcut: the clipboard keys
        // and Quit.
        let in_table: Vec<C> = rows.iter().map(|(id, ..)| *id).collect();
        let extra: Vec<C> = COMMANDS
            .iter()
            .filter(|row| row.shortcut(Os::Mac).is_some() || row.shortcut(Os::Other).is_some())
            .map(|row| row.id)
            .filter(|id| !in_table.contains(id))
            .collect();
        assert_eq!(
            extra,
            [C::Quit, C::Cut, C::Copy, C::Paste, C::SelectAll],
            "a shortcut that the ui-spec does not list"
        );
        // "Tersedia tiga perintah tanpa pintasan awal", and the right panel has none either.
        for id in [
            C::ShowItems,
            C::ShowEnvironments,
            C::ShowHistory,
            C::ToggleRight,
        ] {
            assert_eq!(command(id).shortcut(Os::Mac), None, "{id:?}");
            assert_eq!(command(id).shortcut(Os::Other), None, "{id:?}");
        }
    }

    /// The table and the key mapping must agree: pressing what the label shows finds the command.
    #[test]
    fn pressing_the_default_shortcut_finds_its_command_on_both_systems() {
        for os in [Os::Mac, Os::Other] {
            for row in &COMMANDS {
                let Some(shortcut) = row.shortcut(os) else {
                    continue;
                };
                let (key, physical, modifiers) = press_of(shortcut);
                assert_eq!(shortcut_of(&key, physical, modifiers), Some(shortcut));
                for facts in [Facts::NONE, EDITING, EDITING | Facts::DIALOG] {
                    let found = resolve(os, facts, &key, physical, modifiers);
                    assert_eq!(found.map(|c| c.id), Some(row.id), "{os:?} {:?}", row.id);
                }
                // The gate never lets the key of a command through to type, except for the
                // four that the text widget handles itself.
                let verdict = gate(os, Facts(u16::MAX), &key, physical, modifiers, false);
                match row.handler {
                    Handler::TextWidget => assert_eq!(verdict, Verdict::Pass, "{:?}", row.id),
                    Handler::Gate => assert_ne!(verdict, Verdict::Pass, "{:?}", row.id),
                }
            }
        }
    }

    /// FR-APP-06: every command of the palette can be run by keyboard. The palette lists the
    /// whole table, so it is enough that the palette itself opens by keyboard wherever commands
    /// can run at all.
    #[test]
    fn every_command_can_be_reached_by_keyboard_through_the_palette() {
        let palette = command(CommandId::Palette);
        assert!(palette.is_built(), "the palette belongs to M1");
        for os in [Os::Mac, Os::Other] {
            let shortcut = palette.shortcut(os).expect("the palette needs a shortcut");
            let (key, physical, modifiers) = press_of(shortcut);
            // No tab, no focus, nothing saved: the palette still opens.
            for facts in [Facts::NONE, EDITING, Facts(u16::MAX).without(Facts::DIALOG)] {
                assert_eq!(
                    gate(os, facts, &key, physical, modifiers, false),
                    Verdict::Run(CommandId::Palette),
                    "{os:?} {facts:?}"
                );
            }
        }
        for row in &COMMANDS {
            // A row of the palette shows the title; a command without one could not be chosen.
            assert!(!row.title().trim().is_empty(), "{:?}", row.id);
            // No command is hidden from the palette by being impossible: what it needs and
            // what blocks it never contradict each other.
            assert!(
                !row.when.needs.intersects(row.when.blocked_by),
                "{:?}",
                row.id
            );
        }
    }

    #[test]
    fn a_command_key_that_is_no_command_is_swallowed_and_typing_is_not() {
        let ask = |os, c: &str, code, modifiers| {
            gate(os, EDITING, &ch(c), Physical::Code(code), modifiers, false)
        };
        // Cmd+N, Cmd+1 and Cmd+Shift+R are no commands; iced would type "n", "1" and "R".
        for os in [Os::Mac, Os::Other] {
            for (c, code, modifiers) in [
                ("n", Code::KeyN, Modifiers::LOGO),
                ("1", Code::Digit1, Modifiers::LOGO),
                ("r", Code::KeyR, Modifiers::LOGO | Modifiers::SHIFT),
                ("v", Code::KeyV, Modifiers::LOGO | Modifiers::ALT),
                ("й", Code::KeyQ, Modifiers::LOGO | Modifiers::CTRL),
            ] {
                assert_eq!(ask(os, c, code, modifiers), Verdict::Swallow, "{os:?} {c}");
            }
            // Plain typing, capitals, accents with Option and AltGr (Ctrl+Alt) pass.
            for (c, code, modifiers) in [
                ("n", Code::KeyN, Modifiers::empty()),
                ("n", Code::KeyN, Modifiers::SHIFT),
                ("e", Code::KeyE, Modifiers::ALT),
                ("q", Code::KeyQ, Modifiers::CTRL | Modifiers::ALT),
            ] {
                assert_eq!(ask(os, c, code, modifiers), Verdict::Pass, "{os:?} {c}");
            }
        }
        // Keys without a letter keep their meaning in the text widgets: Cmd+Left is "line start".
        let named = |named, modifiers| {
            let code = Physical::Code(Code::ArrowLeft);
            gate(Os::Mac, EDITING, &Key::Named(named), code, modifiers, false)
        };
        for key in [
            Named::ArrowLeft,
            Named::Backspace,
            Named::Delete,
            Named::Home,
        ] {
            assert_eq!(named(key, Modifiers::LOGO), Verdict::Pass, "{key:?}");
        }
        // The space bar has no letter in its name but types one.
        assert_eq!(named(Named::Space, Modifiers::LOGO), Verdict::Swallow);
        assert_eq!(
            named(Named::Space, Modifiers::LOGO | Modifiers::SHIFT),
            Verdict::Swallow
        );
        assert_eq!(named(Named::Space, Modifiers::empty()), Verdict::Pass);
        assert_eq!(named(Named::Space, Modifiers::SHIFT), Verdict::Pass);
    }

    /// Small deterministic generator, so a failure can be repeated.
    struct Dice(u64);

    impl Dice {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, limit: usize) -> usize {
            (self.next() % limit as u64) as usize
        }
        fn pick<T: Copy>(&mut self, from: &[T]) -> T {
            from[self.below(from.len())]
        }
    }

    /// Any key, any modifiers, any state: nothing panics, and the gate keeps its promises.
    /// `API_APP_FUZZ_ROUNDS` runs it longer.
    #[test]
    fn hostile_key_presses_never_panic_and_never_run_what_is_disabled() {
        let rounds: usize = std::env::var("API_APP_FUZZ_ROUNDS")
            .ok()
            .and_then(|rounds| rounds.parse().ok())
            .unwrap_or(200_000);
        let texts = [
            "",
            "a",
            "k",
            "K",
            "s",
            "z",
            "q",
            "v",
            "\\",
            ",",
            "\r",
            "\t",
            "\0",
            "é",
            "ß",
            "ı",
            "İ",
            "л",
            "с",
            "漢",
            "🙂",
            "e\u{301}",
            "ab",
            "\u{200b}",
            "\u{f709}",
            "\u{10ffff}",
            "\u{36f}",
            "\u{370}",
            " ",
            "1",
        ];
        let named = [
            Named::Enter,
            Named::Tab,
            Named::Escape,
            Named::Space,
            Named::F1,
            Named::F6,
            Named::F12,
            Named::F13,
            Named::F35,
            Named::ArrowLeft,
            Named::Backspace,
            Named::Delete,
            Named::Shift,
            Named::Super,
            Named::CapsLock,
        ];
        let codes = [
            Code::KeyA,
            Code::KeyK,
            Code::KeyS,
            Code::KeyV,
            Code::KeyZ,
            Code::Enter,
            Code::Tab,
            Code::F6,
            Code::Backslash,
            Code::Comma,
            Code::Digit1,
            Code::IntlBackslash,
            Code::Fn,
        ];
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
        for round in 0..rounds {
            let key = match dice.below(4) {
                0 => Key::Named(dice.pick(&named)),
                1 => Key::Unidentified,
                _ => Key::Character(dice.pick(&texts).into()),
            };
            let physical = if dice.below(5) == 0 {
                Physical::Unidentified(iced::keyboard::key::NativeCode::MacOS(dice.next() as u16))
            } else {
                Physical::Code(dice.pick(&codes))
            };
            let modifiers = Modifiers::from_bits_truncate(dice.next() as u32);
            let facts = Facts(dice.next() as u16);
            let repeat = dice.below(2) == 0;
            let os = dice.pick(&[Os::Mac, Os::Other]);
            let case =
                format!("round {round}: {os:?} {key:?} {physical:?} {modifiers:?} {facts:?}");

            let pressed = shortcut_of(&key, physical, modifiers);
            let found = resolve(os, facts, &key, physical, modifiers);
            if let Some(shortcut) = pressed {
                assert!(!shortcut.label(os).is_empty(), "{case}");
            }
            match (pressed, found) {
                (None, Some(_)) => panic!("a command without a shortcut, {case}"),
                (Some(shortcut), Some(row)) => {
                    assert_eq!(row.shortcut(os), Some(shortcut), "{case}");
                }
                (_, None) => {}
            }
            match gate(os, facts, &key, physical, modifiers, repeat) {
                Verdict::Run(id) => {
                    let row = command(id);
                    assert_eq!(found.map(|c| c.id), Some(id), "{case}");
                    assert!(row.is_enabled(facts), "ran a disabled command, {case}");
                    assert_eq!(row.handler, Handler::Gate, "{case}");
                    assert!(!repeat || row.repeats, "repeated, {case}");
                }
                Verdict::Swallow => {}
                Verdict::Pass => {
                    // What passes is no command of the gate, and with Cmd held no letter.
                    assert!(
                        found.is_none_or(|row| row.handler == Handler::TextWidget),
                        "{case}"
                    );
                    assert!(
                        found.is_some() || !(modifiers.logo() && matches!(key, Key::Character(_))),
                        "{case}"
                    );
                }
            }
        }
        // Labels of shortcuts that only the user can choose do not panic.
        for key in [
            KeyName::F(0),
            KeyName::F(255),
            KeyName::Char('\0'),
            KeyName::Char('ß'),
            KeyName::Char('\u{10ffff}'),
        ] {
            for os in [Os::Mac, Os::Other] {
                let all = Mods {
                    cmd: true,
                    ctrl: true,
                    alt: true,
                    shift: true,
                };
                assert!(!Shortcut { mods: all, key }.label(os).is_empty());
            }
        }
        for name in [
            "",
            "request.save ",
            "REQUEST.SAVE",
            "\0",
            "request.save\u{200b}",
        ] {
            assert!(by_name(name).is_none(), "{name:?}");
        }
    }

    #[test]
    fn looking_up_a_key_is_cheap() {
        // Every key press goes through the gate: 100,000 of them must not be felt.
        let started = std::time::Instant::now();
        let mut ran = 0;
        for _ in 0..100_000 {
            if ask(EDITING, "s", Code::KeyS, false) == Verdict::Run(CommandId::Save) {
                ran += 1;
            }
            let _ = ask(EDITING, "j", Code::KeyJ, false);
        }
        assert_eq!(ran, 100_000);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "{:?} for 200,000 key presses",
            started.elapsed()
        );
    }

    #[test]
    fn map_keeps_the_kind_of_verdict() {
        assert_eq!(Verdict::Run(2).map(|n| n * 2), Verdict::Run(4));
        assert_eq!(Verdict::<u8>::Pass.map(|n| n * 2), Verdict::Pass);
        assert_eq!(Verdict::<u8>::Swallow.map(|n| n * 2), Verdict::Swallow);
    }
}
