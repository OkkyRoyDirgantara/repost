//! The shortcuts that the user chose (FR-APP-07), on top of those in the command table.
//!
//! They are one setting, an object with an entry for every command that has other keys than
//! the table gives it: `{"view.search": "cmd+shift+k", "tab.new": null}`. `null` stands for no
//! shortcut. A name that this build does not know stays in the setting and does nothing.
//!
//! Every part of the window asks [`Command::shortcut`], and that asks here. The map in use
//! belongs to the thread, because the window has one and so has every test.

use std::cell::RefCell;
use std::collections::HashMap;

use api_core::json::{Object, Value};
use iced::keyboard::key::{Named, Physical};
use iced::keyboard::{Key, Modifiers};

use crate::commands::{self, COMMANDS, Command, CommandId, Handler, KeyName, Mods, Os, Shortcut};
use crate::menu::SystemItem;

/// What the user changed. `None` for a command without a shortcut.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Keymap {
    changed: HashMap<CommandId, Option<Shortcut>>,
}

thread_local! {
    static IN_USE: RefCell<Keymap> = RefCell::new(Keymap::default());
}

/// From now on these are the shortcuts of this window.
pub fn set(map: Keymap) {
    IN_USE.with(|used| *used.borrow_mut() = map);
}

pub fn in_use() -> Keymap {
    IN_USE.with(|used| used.borrow().clone())
}

/// The keys of a command of the table, as the user has them.
pub fn shortcut(command: &Command, os: Os) -> Option<Shortcut> {
    if os != Os::CURRENT {
        return command.default_shortcut(os);
    }
    IN_USE.with(|used| used.borrow().shortcut(command, os))
}

/// Why keys cannot be the shortcut of a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The key types a letter, or it is one that the text fields need.
    Types,
    /// Not a letter, a digit, a sign, `Enter`, `Tab` or a function key.
    Unknown,
    /// `Ctrl` with `Alt` is how some keyboards type a sign.
    AltGr,
    Taken(CommandId),
    /// The system does something else with these keys.
    System,
}

impl Refusal {
    pub fn message(self, keys: Option<Shortcut>, os: Os) -> String {
        let keys = keys.map(|keys| keys.label(os)).unwrap_or_default();
        match (self, os) {
            (Self::Types, Os::Mac) => "Hold ⌘ or ⌃ with the key, or use F1 to F12".to_owned(),
            (Self::Types, Os::Other) => "Hold Ctrl with the key, or use F1 to F12".to_owned(),
            (Self::Unknown, _) => "This key can't be part of a shortcut".to_owned(),
            (Self::AltGr, _) => {
                format!("{keys} types a letter or a sign on some keyboards")
            }
            (Self::Taken(id), _) => {
                let title = commands::command(id).title();
                format!(
                    "{keys} is already used by \"{}\"",
                    title.trim_end_matches('…')
                )
            }
            (Self::System, _) => format!("{keys} belongs to the system"),
        }
    }
}

/// Whether the keys can be a shortcut at all, whatever else uses them.
fn allowed(keys: Shortcut, os: Os) -> Result<(), Refusal> {
    let Shortcut { mods, key } = keys;
    if !mods.cmd && !mods.ctrl && !matches!(key, KeyName::F(_)) {
        return Err(Refusal::Types);
    }
    if os == Os::Other && mods.ctrl && mods.alt {
        return Err(Refusal::AltGr);
    }
    let of_system = |item: &SystemItem| item.shortcut() == Some(keys);
    if os == Os::Mac && SystemItem::ALL.iter().any(of_system) {
        return Err(Refusal::System);
    }
    Ok(())
}

/// Cut, Copy, Paste and Select All belong to the text fields, which know only these keys.
pub fn is_fixed(command: &Command) -> bool {
    command.handler == Handler::TextWidget
}

impl Keymap {
    pub fn shortcut(&self, command: &Command, os: Os) -> Option<Shortcut> {
        match self.changed.get(&command.id) {
            Some(keys) => *keys,
            None => command.default_shortcut(os),
        }
    }

    /// Reads the setting. What cannot be used there is left out: keys that type, keys that an
    /// entry before has, commands that this build does not know.
    pub fn read(setting: &Object, os: Os) -> Self {
        let mut map = Self::default();
        for command in COMMANDS.iter().filter(|command| !is_fixed(command)) {
            let keys = match setting.get(command.name) {
                Some(Value::Null) => None,
                Some(value) => match value.as_str().and_then(parse) {
                    Some(keys) if keys_can_be(keys, command, os) && !map.has_chosen(keys) => {
                        Some(keys)
                    }
                    _ => continue,
                },
                None => continue,
            };
            map.changed.insert(command.id, keys);
        }
        // A newer build may give a command the keys that the user gave to another one. The
        // choice of the user counts.
        for command in &COMMANDS {
            if !map.changed.contains_key(&command.id)
                && let Some(keys) = command.default_shortcut(os)
                && map.has_chosen(keys)
            {
                map.changed.insert(command.id, None);
            }
        }
        map
    }

    fn has_chosen(&self, keys: Shortcut) -> bool {
        self.changed.values().any(|chosen| *chosen == Some(keys))
    }

    /// The setting for this map. Entries of `before` that this build does not know stay.
    pub fn write(&self, before: &Object) -> Object {
        let mut setting = before.clone();
        setting.retain(|name, _| commands::by_name(&name.to_string_lossy()).is_none());
        for command in &COMMANDS {
            if let Some(keys) = self.changed.get(&command.id) {
                let keys = keys.map_or(Value::Null, |keys| Value::string(print(keys)));
                setting.set(command.name, keys);
            }
        }
        setting
    }

    /// Whether the command has other keys than the table gives it.
    pub fn is_changed(&self, id: CommandId) -> bool {
        self.changed.contains_key(&id)
    }

    pub fn is_empty(&self) -> bool {
        self.changed.is_empty()
    }

    /// Gives a command these keys, or none. Keys that another command has are refused.
    pub fn give(&mut self, id: CommandId, keys: Option<Shortcut>, os: Os) -> Result<(), Refusal> {
        let command = commands::command(id);
        if let Some(keys) = keys {
            // The keys of the table are always fine for their own command.
            if command.default_shortcut(os) != Some(keys) {
                allowed(keys, os)?;
            }
            let other = COMMANDS
                .iter()
                .find(|other| other.id != id && self.shortcut(other, os) == Some(keys));
            if let Some(other) = other {
                return Err(Refusal::Taken(other.id));
            }
        }
        if command.default_shortcut(os) == keys {
            self.changed.remove(&id);
        } else {
            self.changed.insert(id, keys);
        }
        Ok(())
    }

    /// Gives a command the keys of the table again.
    pub fn reset(&mut self, id: CommandId, os: Os) -> Result<(), Refusal> {
        self.give(id, commands::command(id).default_shortcut(os), os)
    }
}

fn keys_can_be(keys: Shortcut, command: &Command, os: Os) -> bool {
    let fixed = COMMANDS
        .iter()
        .filter(|command| is_fixed(command))
        .any(|fixed| fixed.default_shortcut(os) == Some(keys));
    !fixed && (allowed(keys, os).is_ok() || command.default_shortcut(os) == Some(keys))
}

/// `cmd+shift+k`, the form in the setting.
fn print(keys: Shortcut) -> String {
    let Shortcut { mods, key } = keys;
    let names = [
        (mods.cmd, "cmd"),
        (mods.ctrl, "ctrl"),
        (mods.alt, "alt"),
        (mods.shift, "shift"),
    ];
    let mut text = String::new();
    for (_, name) in names.into_iter().filter(|(held, _)| *held) {
        text.push_str(name);
        text.push('+');
    }
    match key {
        KeyName::Char(c) => text.push(c),
        KeyName::Enter => text.push_str("enter"),
        KeyName::Tab => text.push_str("tab"),
        KeyName::F(number) => text.push_str(&format!("f{number}")),
    }
    text
}

fn parse(text: &str) -> Option<Shortcut> {
    let mut mods = Mods::default();
    let mut rest = text;
    // The key itself may be `+`.
    while let Some((name, after)) = rest.split_once('+').filter(|(name, _)| !name.is_empty()) {
        let held = match name {
            "cmd" => &mut mods.cmd,
            "ctrl" => &mut mods.ctrl,
            "alt" => &mut mods.alt,
            "shift" => &mut mods.shift,
            _ => return None,
        };
        *held = true;
        rest = after;
    }
    let mut chars = rest.chars();
    let key = match (rest, chars.next(), chars.next()) {
        ("enter", ..) => KeyName::Enter,
        ("tab", ..) => KeyName::Tab,
        (_, Some(only), None) if is_key(only) => KeyName::Char(only),
        (_, Some('f'), Some(_)) => {
            let number = rest.strip_prefix('f')?.parse().ok()?;
            (1..=12).contains(&number).then_some(KeyName::F(number))?
        }
        _ => return None,
    };
    Some(Shortcut { mods, key })
}

/// A key as [`commands::shortcut_of`] names it: nothing in upper case, no blank.
fn is_key(c: char) -> bool {
    c.is_ascii_graphic() && !c.is_ascii_uppercase()
}

/// What a key press means while the keys of a command are being chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Cancel,
    /// The command gets no shortcut.
    Remove,
    Keys(Shortcut),
    /// A key that cannot be used.
    Unknown,
}

/// `None` for a key that only goes with others, such as Shift.
pub fn press(key: &Key, physical: Physical, modifiers: Modifiers) -> Option<Press> {
    if modifiers.is_empty() {
        match key {
            Key::Named(Named::Escape) => return Some(Press::Cancel),
            Key::Named(Named::Backspace | Named::Delete) => return Some(Press::Remove),
            _ => {}
        }
    }
    if let Key::Named(
        Named::Shift
        | Named::Control
        | Named::Alt
        | Named::AltGraph
        | Named::Super
        | Named::Meta
        | Named::Hyper
        | Named::Fn
        | Named::FnLock
        | Named::CapsLock
        | Named::NumLock,
    ) = key
    {
        return None;
    }
    let keys = commands::shortcut_of(key, physical, modifiers);
    // A letter of another alphabet that has no Latin one on its key cannot be stored.
    let keys = keys.filter(|keys| !matches!(keys.key, KeyName::Char(c) if !is_key(c)));
    Some(keys.map_or(Press::Unknown, Press::Keys))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use iced::keyboard::key::Code;

    const CMD: Mods = Mods {
        cmd: true,
        ctrl: false,
        alt: false,
        shift: false,
    };
    const CTRL: Mods = Mods {
        cmd: false,
        ctrl: true,
        alt: false,
        shift: false,
    };

    fn chr(mods: Mods, key: char) -> Shortcut {
        Shortcut {
            mods,
            key: KeyName::Char(key),
        }
    }

    fn setting(text: &str) -> Object {
        let value = api_core::json::parse(text).unwrap();
        value.as_object().unwrap().clone()
    }

    fn keys_of(map: &Keymap, id: CommandId) -> Option<String> {
        let keys = map.shortcut(&commands::command(id), Os::Mac);
        keys.map(|keys| keys.label(Os::Mac))
    }

    #[test]
    fn every_shortcut_of_the_table_can_be_written_and_read() {
        for os in [Os::Mac, Os::Other] {
            for command in &COMMANDS {
                if let Some(keys) = command.default_shortcut(os) {
                    assert_eq!(parse(&print(keys)), Some(keys), "{}", print(keys));
                }
            }
        }
        let plus = chr(CMD, '+');
        assert_eq!(print(plus), "cmd++");
        assert_eq!(parse("cmd++"), Some(plus));
        assert_eq!(
            parse("f12").map(|keys| keys.key),
            Some(KeyName::F(12)),
            "without modifiers"
        );
        assert_eq!(
            parse("cmd+f").map(|keys| keys.key),
            Some(KeyName::Char('f'))
        );
        for wrong in [
            "", "cmd+", "cmd", "win+k", "cmd+K", "f13", "f0", "cmd+kk", "cmd+ü",
        ] {
            assert_eq!(parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_command_gets_other_keys_and_its_own_again() {
        let mut map = Keymap::default();
        let keys = chr(Mods { shift: true, ..CMD }, 'k');
        map.give(CommandId::Search, Some(keys), Os::Mac).unwrap();
        assert_eq!(keys_of(&map, CommandId::Search).as_deref(), Some("⇧⌘K"));
        // The keys that it had are free.
        map.give(CommandId::NewTab, Some(chr(CMD, 'k')), Os::Mac)
            .unwrap();
        assert_eq!(
            map.reset(CommandId::Search, Os::Mac),
            Err(Refusal::Taken(CommandId::NewTab))
        );
        assert_eq!(keys_of(&map, CommandId::Search).as_deref(), Some("⇧⌘K"));
        map.give(CommandId::NewTab, None, Os::Mac).unwrap();
        assert_eq!(keys_of(&map, CommandId::NewTab), None);
        map.reset(CommandId::Search, Os::Mac).unwrap();
        map.reset(CommandId::NewTab, Os::Mac).unwrap();
        assert!(map.is_empty());
    }

    #[test]
    fn keys_that_are_taken_or_that_type_are_refused() {
        let mut map = Keymap::default();
        let mut give = |mods, key, os| map.give(CommandId::Search, Some(chr(mods, key)), os);
        let none = Mods::default();
        let taken = Err(Refusal::Taken(CommandId::Save));
        assert_eq!(give(CMD, 's', Os::Mac), taken);
        assert_eq!(
            give(CMD, 'c', Os::Mac),
            Err(Refusal::Taken(CommandId::Copy))
        );
        assert_eq!(give(CMD, 'h', Os::Mac), Err(Refusal::System));
        assert_eq!(give(none, 'k', Os::Mac), Err(Refusal::Types));
        let alt = Mods { alt: true, ..none };
        assert_eq!(give(alt, 'k', Os::Mac), Err(Refusal::Types));
        let alt_gr = Mods { alt: true, ..CTRL };
        assert_eq!(give(alt_gr, 'q', Os::Other), Err(Refusal::AltGr));
        assert_eq!(give(alt_gr, 'q', Os::Mac), Ok(()));
        // The one shortcut of the table that breaks the rule can be given back.
        let mut map = Keymap::default();
        map.give(CommandId::Beautify, None, Os::Other).unwrap();
        map.reset(CommandId::Beautify, Os::Other).unwrap();
        assert!(map.is_empty());
        assert_eq!(
            Refusal::Taken(CommandId::Search).message(Some(chr(CMD, 'k')), Os::Mac),
            "⌘K is already used by \"Search\""
        );
    }

    #[test]
    fn the_setting_is_read_with_care() {
        let text = r#"{
            "view.search": "cmd+shift+k", "tab.new": null, "tab.close": "cmd+shift+k",
            "request.save": "s", "edit.copy": "cmd+e", "view.palette": "cmd+c",
            "app.settings": 7, "later.command": "cmd+9"
        }"#;
        let before = setting(text);
        let map = Keymap::read(&before, Os::Mac);
        // Two commands want the same keys: the first in the table has them.
        assert_eq!(keys_of(&map, CommandId::CloseTab).as_deref(), Some("⇧⌘K"));
        assert_eq!(keys_of(&map, CommandId::Search).as_deref(), Some("⌘K"));
        assert_eq!(keys_of(&map, CommandId::NewTab), None);
        // Nothing that types, no other keys for Copy, nothing that takes them away.
        assert_eq!(keys_of(&map, CommandId::Save).as_deref(), Some("⌘S"));
        assert_eq!(keys_of(&map, CommandId::Copy).as_deref(), Some("⌘C"));
        assert_eq!(keys_of(&map, CommandId::Palette).as_deref(), Some("⇧⌘P"));
        assert_eq!(keys_of(&map, CommandId::Settings).as_deref(), Some("⌘,"));

        let after = map.write(&before);
        assert_eq!(
            api_core::json::to_string(&Value::Object(after.clone())),
            r#"{"later.command":"cmd+9","tab.new":null,"tab.close":"cmd+shift+k"}"#
        );
        assert_eq!(Keymap::read(&after, Os::Mac), map);
    }

    #[test]
    fn a_default_gives_way_to_the_choice_of_the_user() {
        let map = Keymap::read(&setting(r#"{"tab.new": "cmd+k"}"#), Os::Mac);
        assert_eq!(keys_of(&map, CommandId::NewTab).as_deref(), Some("⌘K"));
        assert_eq!(keys_of(&map, CommandId::Search), None);
    }

    #[test]
    fn a_key_press_is_understood() {
        let named =
            |named, modifiers| press(&Key::Named(named), Physical::Code(Code::F1), modifiers);
        let none = Modifiers::empty();
        assert_eq!(named(Named::Escape, none), Some(Press::Cancel));
        assert_eq!(named(Named::Escape, Modifiers::LOGO), Some(Press::Unknown));
        assert_eq!(named(Named::Backspace, none), Some(Press::Remove));
        assert_eq!(named(Named::Shift, Modifiers::SHIFT), None);
        assert_eq!(named(Named::ArrowUp, Modifiers::LOGO), Some(Press::Unknown));
        let letter = Key::Character("K".into());
        assert_eq!(
            press(&letter, Physical::Code(Code::KeyK), Modifiers::LOGO),
            Some(Press::Keys(chr(CMD, 'k')))
        );
    }
}
