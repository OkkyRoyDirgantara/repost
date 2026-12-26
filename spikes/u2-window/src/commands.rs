//! Central command registry: one table for menu, palette, tooltips, shortcuts and settings.
//!
//! Nothing in here draws, allocates windows or touches the operating system, so the key mapping
//! can be unit tested (iced_test 0.14 cannot send Cmd or Ctrl).

use iced::keyboard::key::{Named, Physical};
use iced::keyboard::{Key, Modifiers};

/// Everything the user can trigger. The order is the order in the palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandId {
    About,
    Settings,
    Quit,
    NewTab,
    CloseTab,
    ReopenTab,
    Save,
    SaveAs,
    Import,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Find,
    Search,
    Palette,
    Send,
    Beautify,
    ToggleSidebar,
    ToggleConsole,
    FocusUrl,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuGroup {
    App,
    File,
    Edit,
    View,
}

/// Modifiers without left/right and without Caps Lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    pub cmd: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyName {
    Char(char),
    Enter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub mods: Mods,
    pub key: KeyName,
}

#[derive(Debug, Clone, Copy)]
pub struct Command {
    pub id: CommandId,
    /// Stable name for settings and logs. Never change it.
    pub name: &'static str,
    pub title: &'static str,
    pub menu: Option<MenuGroup>,
    /// Starts a new block in the menu.
    pub separator_before: bool,
    pub handler: Handler,
    /// Runs again and again while the key is held. Never for Send or Save.
    pub repeats: bool,
    mac: Option<Shortcut>,
    other: Option<Shortcut>,
}

impl Command {
    pub fn shortcut(&self, os: Os) -> Option<Shortcut> {
        match os {
            Os::Mac => self.mac,
            Os::Other => self.other,
        }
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

const fn chr(mods: Mods, key: char) -> Option<Shortcut> {
    Some(Shortcut {
        mods,
        key: KeyName::Char(key),
    })
}
const fn shift(mods: Mods) -> Mods {
    Mods {
        shift: true,
        ..mods
    }
}
const fn alt(mods: Mods) -> Mods {
    Mods { alt: true, ..mods }
}

const fn cmd(
    id: CommandId,
    name: &'static str,
    title: &'static str,
    menu: Option<MenuGroup>,
    mac: Option<Shortcut>,
    other: Option<Shortcut>,
) -> Command {
    Command {
        id,
        name,
        title,
        menu,
        separator_before: false,
        handler: Handler::Gate,
        repeats: false,
        mac,
        other,
    }
}
const fn sep(mut command: Command) -> Command {
    command.separator_before = true;
    command
}
const fn repeats(mut command: Command) -> Command {
    command.repeats = true;
    command
}
const fn text(mut command: Command) -> Command {
    command.handler = Handler::TextWidget;
    command
}

use CommandId as C;
use MenuGroup::{App, Edit, File, View};

/// The table. Shortcuts follow ui-spec section 11.
#[rustfmt::skip]
pub const COMMANDS: &[Command] = &[
    cmd(C::About,         "app.about",        "About Repost",    Some(App),  None,                       None),
    sep(cmd(C::Settings,  "app.settings",     "Settings…",       Some(App),  chr(CMD, ','),              chr(CTRL, ','))),
    sep(cmd(C::Quit,      "app.quit",         "Quit Repost",     Some(App),  chr(CMD, 'q'),              chr(CTRL, 'q'))),
    cmd(C::NewTab,        "tab.new",          "New Tab",         Some(File), chr(CMD, 't'),              chr(CTRL, 't')),
    cmd(C::ReopenTab,     "tab.reopen",       "Reopen Closed Tab", Some(File), chr(shift(CMD), 't'),     chr(shift(CTRL), 't')),
    cmd(C::Import,        "file.import",      "Import…",         Some(File), None,                       None),
    sep(cmd(C::Save,      "request.save",     "Save",            Some(File), chr(CMD, 's'),              chr(CTRL, 's'))),
    cmd(C::SaveAs,        "request.save_as",  "Save As…",        Some(File), chr(shift(CMD), 's'),       chr(shift(CTRL), 's')),
    sep(cmd(C::Send,      "request.send",     "Send",            Some(File),
        Some(Shortcut { mods: CMD, key: KeyName::Enter }), Some(Shortcut { mods: CTRL, key: KeyName::Enter }))),
    sep(cmd(C::CloseTab,  "tab.close",        "Close Tab",       Some(File), chr(CMD, 'w'),              chr(CTRL, 'w'))),
    repeats(cmd(C::Undo,  "edit.undo",        "Undo",            Some(Edit), chr(CMD, 'z'),              chr(CTRL, 'z'))),
    repeats(cmd(C::Redo,  "edit.redo",        "Redo",            Some(Edit), chr(shift(CMD), 'z'),       chr(CTRL, 'y'))),
    sep(text(cmd(C::Cut,  "edit.cut",         "Cut",             Some(Edit), chr(CMD, 'x'),              chr(CTRL, 'x')))),
    text(cmd(C::Copy,     "edit.copy",        "Copy",            Some(Edit), chr(CMD, 'c'),              chr(CTRL, 'c'))),
    repeats(text(cmd(C::Paste, "edit.paste",  "Paste",           Some(Edit), chr(CMD, 'v'),              chr(CTRL, 'v')))),
    text(cmd(C::SelectAll,"edit.select_all",  "Select All",      Some(Edit), chr(CMD, 'a'),              chr(CTRL, 'a'))),
    sep(cmd(C::Find,      "edit.find",        "Find",            Some(Edit), chr(CMD, 'f'),              chr(CTRL, 'f'))),
    cmd(C::Beautify,      "edit.beautify",    "Beautify",        Some(Edit), chr(alt(CMD), 'b'),         chr(alt(shift(NONE)), 'f')),
    cmd(C::Search,        "view.search",      "Search…",         Some(View), chr(CMD, 'k'),              chr(CTRL, 'k')),
    cmd(C::Palette,       "view.palette",     "Command Palette…", Some(View), chr(shift(CMD), 'p'),      chr(shift(CTRL), 'p')),
    cmd(C::FocusUrl,      "view.focus_url",   "Go to URL",       Some(View), chr(CMD, 'l'),              chr(CTRL, 'l')),
    sep(cmd(C::ToggleSidebar, "view.sidebar", "Toggle Sidebar",  Some(View), chr(CMD, '\\'),             chr(CTRL, '\\'))),
    cmd(C::ToggleConsole, "view.console",     "Toggle Console",  Some(View), chr(alt(CMD), 'c'),         chr(shift(CTRL), 'y')),
];

pub fn command(id: CommandId) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.id == id)
}

pub fn by_name(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.name == name)
}

/// Maps iced modifiers to ours. `None` when the key is none of our business.
pub fn mods(modifiers: Modifiers) -> Mods {
    Mods {
        cmd: modifiers.logo(),
        ctrl: modifiers.control(),
        alt: modifiers.alt(),
        shift: modifiers.shift(),
    }
}

/// The pure key mapping: which command does this key press mean, if any?
///
/// `key` is the key without modifiers, as iced reports it. For layouts without Latin letters the
/// physical key decides, the same rule iced uses for copy and paste.
pub fn resolve(os: Os, key: &Key, physical: Physical, modifiers: Modifiers) -> Option<CommandId> {
    let pressed = mods(modifiers);
    let name = match key {
        Key::Named(Named::Enter) => KeyName::Enter,
        Key::Named(_) | Key::Unidentified => return None,
        Key::Character(_) => KeyName::Char(key.to_latin(physical)?.to_ascii_lowercase()),
    };
    COMMANDS
        .iter()
        .find(|command| {
            command.shortcut(os)
                == Some(Shortcut {
                    mods: pressed,
                    key: name,
                })
        })
        .map(|command| command.id)
}

/// What the key gate does with a key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict<T> {
    /// Not ours: the focused field gets the key.
    Pass,
    /// Ours, but nothing happens: a held key must not send a request twice, nor type a letter.
    Swallow,
    Run(T),
}

/// The gate's decision for one key press.
pub fn gate(
    os: Os,
    key: &Key,
    physical: Physical,
    modifiers: Modifiers,
    repeat: bool,
) -> Verdict<CommandId> {
    match resolve(os, key, physical, modifiers).and_then(command) {
        Some(command) if command.handler == Handler::Gate => {
            if repeat && !command.repeats {
                Verdict::Swallow
            } else {
                Verdict::Run(command.id)
            }
        }
        _ => Verdict::Pass,
    }
}

/// Text for menus drawn by us, tooltips and the Shortcuts screen.
pub fn label(os: Os, shortcut: Shortcut) -> String {
    let Shortcut { mods, key } = shortcut;
    let mut parts: Vec<String> = Vec::new();
    let names: [(bool, &str, &str); 4] = [
        (mods.ctrl, "⌃", "Ctrl"),
        (mods.alt, "⌥", "Alt"),
        (mods.shift, "⇧", "Shift"),
        (mods.cmd, "⌘", "Win"),
    ];
    for (on, mac, other) in names {
        if on {
            parts.push(if os == Os::Mac { mac } else { other }.to_owned());
        }
    }
    parts.push(match (key, os) {
        (KeyName::Char(c), _) => c.to_ascii_uppercase().to_string(),
        (KeyName::Enter, Os::Mac) => "↩".to_owned(),
        (KeyName::Enter, Os::Other) => "Enter".to_owned(),
    });
    parts.join(if os == Os::Mac { "" } else { "+" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::key::Code;

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }
    fn mac(key: Key, code: Code, modifiers: Modifiers) -> Option<CommandId> {
        resolve(Os::Mac, &key, Physical::Code(code), modifiers)
    }

    #[test]
    fn names_and_ids_are_unique() {
        for (i, a) in COMMANDS.iter().enumerate() {
            for b in &COMMANDS[i + 1..] {
                assert_ne!(a.id, b.id);
                assert_ne!(a.name, b.name);
            }
            assert_eq!(by_name(a.name).map(|c| c.id), Some(a.id));
        }
    }

    #[test]
    fn no_two_commands_share_a_shortcut() {
        for os in [Os::Mac, Os::Other] {
            for (i, a) in COMMANDS.iter().enumerate() {
                for b in &COMMANDS[i + 1..] {
                    if let (Some(x), Some(y)) = (a.shortcut(os), b.shortcut(os)) {
                        assert_ne!(x, y, "{:?} and {:?} on {os:?}", a.id, b.id);
                    }
                }
            }
        }
    }

    #[test]
    fn every_shortcut_needs_a_modifier_that_never_types() {
        for os in [Os::Mac, Os::Other] {
            for command in COMMANDS {
                if let Some(s) = command.shortcut(os) {
                    // Shift+Alt+F on Windows and Linux is the one exception, taken from Postman.
                    let ok = s.mods.cmd || s.mods.ctrl || command.id == CommandId::Beautify;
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
        let other = |m| resolve(Os::Other, &ch("k"), Physical::Code(Code::KeyK), m);
        assert_eq!(other(Modifiers::CTRL), Some(CommandId::Search));
        assert_eq!(other(Modifiers::LOGO), None);
    }

    #[test]
    fn alt_gr_text_is_not_a_shortcut_on_windows() {
        // AltGr arrives as Ctrl+Alt. It must stay text on layouts such as German or Polish.
        for command in COMMANDS {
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
            mac(Key::Named(Named::Tab), Code::Tab, Modifiers::LOGO),
            None
        );
        assert_eq!(mac(ch(""), Code::KeyK, Modifiers::LOGO), None);
    }

    #[test]
    fn the_gate_leaves_clipboard_keys_to_the_text_widget() {
        let ask = |c: &str, code| {
            gate(
                Os::Mac,
                &ch(c),
                Physical::Code(code),
                Modifiers::LOGO,
                false,
            )
        };
        for (c, code) in [
            ("c", Code::KeyC),
            ("x", Code::KeyX),
            ("v", Code::KeyV),
            ("a", Code::KeyA),
        ] {
            assert!(mac(ch(c), code, Modifiers::LOGO).is_some());
            assert_eq!(ask(c, code), Verdict::Pass);
        }
        // iced 0.14 text widgets have no undo, so the gate must take it.
        assert_eq!(ask("z", Code::KeyZ), Verdict::Run(CommandId::Undo));
    }

    #[test]
    fn a_held_key_repeats_only_where_it_makes_sense() {
        let held =
            |key: Key, code| gate(Os::Mac, &key, Physical::Code(code), Modifiers::LOGO, true);
        assert_eq!(
            held(Key::Named(Named::Enter), Code::Enter),
            Verdict::Swallow
        );
        assert_eq!(held(ch("s"), Code::KeyS), Verdict::Swallow);
        assert_eq!(held(ch("z"), Code::KeyZ), Verdict::Run(CommandId::Undo));
        assert_eq!(held(ch("j"), Code::KeyJ), Verdict::Pass);
    }

    #[test]
    fn labels() {
        let label_of = |id, os| {
            command(id)
                .and_then(|c| c.shortcut(os))
                .map(|s| label(os, s))
        };
        assert_eq!(label_of(CommandId::SaveAs, Os::Mac).as_deref(), Some("⇧⌘S"));
        assert_eq!(label_of(CommandId::Send, Os::Mac).as_deref(), Some("⌘↩"));
        assert_eq!(
            label_of(CommandId::SaveAs, Os::Other).as_deref(),
            Some("Ctrl+Shift+S")
        );
        assert_eq!(label_of(CommandId::About, Os::Mac), None);
    }
}
