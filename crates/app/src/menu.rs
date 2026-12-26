//! The macOS menu bar, built from the command registry.
//!
//! [`bar`] describes the menus without touching the system, so their content is tested on every
//! platform. [`install`] turns the description into the native menu, and [`sync`] keeps the
//! items enabled or disabled as the registry says.
//!
//! Every item that runs a command is our own and only reports the command. The items that act
//! on the application or the window itself (Services, Hide, Show All, Full Screen, Minimize,
//! Zoom, Bring All to Front) are the ready-made ones of the system.
//!
//! macOS handles a shortcut that is in the menu before iced sees the key, so such a command
//! runs once, from the menu. An item that is disabled still takes its shortcut, and nothing is
//! typed.

use std::borrow::Cow;

use api_core::app::APP_NAME;

use crate::commands::{COMMANDS, CommandId, Facts, KeyName, MenuGroup, Mods, Shortcut};
use crate::platform::PlatformError;

/// The invisible character keeps AppKit from recognising the menu and adding Writing Tools,
/// AutoFill, Dictation and Emoji. They act on native text views; winit 0.30 also drops text that
/// arrives without a key press.
pub const EDIT_TITLE: &str = "Edit\u{200b}";

/// A ready-made item of the system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemItem {
    Services,
    Hide,
    HideOthers,
    ShowAll,
    FullScreen,
    Minimize,
    Zoom,
    BringAllToFront,
}

impl SystemItem {
    pub const ALL: [Self; 8] = [
        Self::Services,
        Self::Hide,
        Self::HideOthers,
        Self::ShowAll,
        Self::FullScreen,
        Self::Minimize,
        Self::Zoom,
        Self::BringAllToFront,
    ];

    /// The shortcut macOS gives the item. No command may take it: both items would sit in
    /// the same menu bar, and the system runs only the first one it finds.
    pub const fn shortcut(self) -> Option<Shortcut> {
        const CMD: Mods = Mods {
            cmd: true,
            ctrl: false,
            alt: false,
            shift: false,
        };
        let (mods, key) = match self {
            Self::Hide => (CMD, 'h'),
            Self::HideOthers => (Mods { alt: true, ..CMD }, 'h'),
            Self::Minimize => (CMD, 'm'),
            Self::FullScreen => (Mods { ctrl: true, ..CMD }, 'f'),
            Self::Services | Self::ShowAll | Self::Zoom | Self::BringAllToFront => return None,
        };
        Some(Shortcut {
            mods,
            key: KeyName::Char(key),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    Separator,
    Command(CommandId),
    System(SystemItem),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuSpec {
    pub group: MenuGroup,
    pub title: Cow<'static, str>,
    pub entries: Vec<Entry>,
}

/// The menu bar from left to right: the application menu, File, Edit, View, Window.
pub fn bar() -> Vec<MenuSpec> {
    [
        MenuGroup::App,
        MenuGroup::File,
        MenuGroup::Edit,
        MenuGroup::View,
        MenuGroup::Window,
    ]
    .into_iter()
    .map(menu)
    .collect()
}

fn menu(group: MenuGroup) -> MenuSpec {
    use Entry::{Separator, System};

    let mut entries = Vec::new();
    if group == MenuGroup::Window {
        entries.extend([System(SystemItem::Minimize), System(SystemItem::Zoom)]);
    }
    for command in COMMANDS
        .iter()
        .filter(|command| command.menu == Some(group))
    {
        if command.separator_before && !entries.is_empty() {
            entries.push(Separator);
        }
        if command.id == CommandId::Quit {
            // Hide and Services act on the application itself, never on a text field, so the
            // ready-made items are right for them.
            entries.extend([
                System(SystemItem::Services),
                Separator,
                System(SystemItem::Hide),
                System(SystemItem::HideOthers),
                System(SystemItem::ShowAll),
                Separator,
            ]);
        }
        entries.push(Entry::Command(command.id));
    }
    match group {
        MenuGroup::View => entries.extend([Separator, System(SystemItem::FullScreen)]),
        MenuGroup::Window => entries.extend([Separator, System(SystemItem::BringAllToFront)]),
        MenuGroup::App | MenuGroup::File | MenuGroup::Edit => {}
    }
    MenuSpec {
        group,
        title: match group {
            MenuGroup::App => Cow::Borrowed(APP_NAME),
            MenuGroup::File => Cow::Borrowed("File"),
            MenuGroup::Edit => Cow::Borrowed(EDIT_TITLE),
            MenuGroup::View => Cow::Borrowed("View"),
            MenuGroup::Window => Cow::Borrowed("Window"),
        },
        entries,
    }
}

/// Replaces winit's default menu with ours. Call after the first window has opened: winit builds
/// its own menu when the app finishes launching.
///
/// `facts` decides which items start enabled. `on_command` runs on the main thread, inside
/// AppKit's event handling, when an item is chosen or its shortcut is pressed. It should only
/// send a message; the command then runs with [`crate::commands::run_later`]. A held key calls
/// it again only for commands that repeat.
///
/// On Windows and Linux there is no native menu and this reports `Unsupported`.
pub fn install(
    facts: Facts,
    on_command: impl Fn(CommandId) + Send + Sync + 'static,
) -> Result<(), PlatformError> {
    native::install(facts, on_command)
}

/// Enables and disables the items as the registry says for `facts`, and names what Undo would
/// take back; without `undo` the item has its title from the registry. Call it whenever one of
/// them may have changed; it does nothing when they are the same as last time, or without a
/// menu. Main thread only.
///
/// The items follow the shortcuts of the user too. While `recording`, no item has one: macOS
/// would run the command, and the keys would never reach the window.
pub fn sync(facts: Facts, undo: Option<&str>, recording: bool) {
    native::sync(facts, undo, recording);
}

#[cfg(not(target_os = "macos"))]
mod native {
    use super::{CommandId, Facts, PlatformError};

    pub fn install(
        _: Facts,
        _: impl Fn(CommandId) + Send + Sync + 'static,
    ) -> Result<(), PlatformError> {
        Err(PlatformError::Unsupported)
    }

    pub fn sync(_: Facts, _: Option<&str>, _: bool) {}
}

#[cfg(target_os = "macos")]
mod native {
    use std::cell::RefCell;
    use std::sync::Arc;

    use muda::accelerator::{Key, KeyAccelerator, Modifiers, NamedKey};
    use muda::{IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

    use super::{APP_NAME, CommandId, Entry, Facts, MenuGroup, PlatformError, SystemItem, bar};
    use crate::commands::{self, KeyName, Os, Shortcut};
    use crate::platform;

    struct Installed {
        _menu: Menu,
        items: Vec<Item>,
        facts: Facts,
        undo: Option<String>,
    }

    struct Item {
        id: CommandId,
        item: MenuItem,
        /// The shortcut that the item has now.
        keys: Option<Shortcut>,
    }

    thread_local! {
        // muda's items belong to the main thread.
        static MENU: RefCell<Option<Installed>> = const { RefCell::new(None) };
    }

    fn accelerator(shortcut: Shortcut) -> Option<KeyAccelerator> {
        let mut mods = Modifiers::empty();
        mods.set(Modifiers::META, shortcut.mods.cmd);
        mods.set(Modifiers::CONTROL, shortcut.mods.ctrl);
        mods.set(Modifiers::ALT, shortcut.mods.alt);
        mods.set(Modifiers::SHIFT, shortcut.mods.shift);
        let key = match shortcut.key {
            KeyName::Char(c) => Key::Character(c.to_string()),
            KeyName::Enter => Key::Named(NamedKey::Enter),
            KeyName::Tab => Key::Named(NamedKey::Tab),
            KeyName::F(number) => Key::Named(function_key(number)?),
        };
        Some(KeyAccelerator::new(mods, key))
    }

    fn function_key(number: u8) -> Option<NamedKey> {
        Some(match number {
            1 => NamedKey::F1,
            2 => NamedKey::F2,
            3 => NamedKey::F3,
            4 => NamedKey::F4,
            5 => NamedKey::F5,
            6 => NamedKey::F6,
            7 => NamedKey::F7,
            8 => NamedKey::F8,
            9 => NamedKey::F9,
            10 => NamedKey::F10,
            11 => NamedKey::F11,
            12 => NamedKey::F12,
            _ => return None,
        })
    }

    fn system(item: SystemItem) -> PredefinedMenuItem {
        match item {
            SystemItem::Services => PredefinedMenuItem::services(None),
            SystemItem::Hide => PredefinedMenuItem::hide(Some(&format!("Hide {APP_NAME}"))),
            SystemItem::HideOthers => PredefinedMenuItem::hide_others(None),
            SystemItem::ShowAll => PredefinedMenuItem::show_all(None),
            SystemItem::FullScreen => PredefinedMenuItem::fullscreen(None),
            SystemItem::Minimize => PredefinedMenuItem::minimize(None),
            SystemItem::Zoom => PredefinedMenuItem::zoom(None),
            SystemItem::BringAllToFront => PredefinedMenuItem::bring_all_to_front(None),
        }
    }

    struct Built {
        menu: Menu,
        /// The Window menu, which AppKit fills with the open windows.
        window: Option<Submenu>,
        items: Vec<Item>,
    }

    fn build(facts: Facts) -> muda::Result<Built> {
        let mut items = Vec::new();
        let mut window = None;
        let menu = Menu::new();
        for spec in bar() {
            let submenu = Submenu::new(spec.title.as_ref(), true);
            for entry in &spec.entries {
                match *entry {
                    Entry::Separator => submenu.append(&PredefinedMenuItem::separator())?,
                    Entry::System(item) => submenu.append(&system(item))?,
                    Entry::Command(id) => {
                        let command = commands::command(id);
                        let item = MenuItem::with_id(
                            command.name,
                            command.title(),
                            command.is_enabled(facts),
                            None,
                        );
                        let keys = command.shortcut(Os::Mac);
                        item.set_key_accelerator(keys.and_then(accelerator))?;
                        submenu.append(&item)?;
                        items.push(Item { id, item, keys });
                    }
                }
            }
            menu.append(&submenu as &dyn IsMenuItem)?;
            if spec.group == MenuGroup::Window {
                window = Some(submenu);
            }
        }
        Ok(Built {
            menu,
            window,
            items,
        })
    }

    pub fn install(
        facts: Facts,
        on_command: impl Fn(CommandId) + Send + Sync + 'static,
    ) -> Result<(), PlatformError> {
        if !platform::is_main_thread() {
            return Err(PlatformError::NotMainThread);
        }
        let Built {
            menu,
            window,
            items,
        } = build(facts).map_err(|_| PlatformError::Menu)?;

        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            // AppKit runs an item again for every automatic repeat of a held key.
            if let Some(command) = commands::by_name(event.id().as_ref())
                && (command.repeats || !platform::current_event_is_key_repeat())
            {
                on_command(command.id);
            }
        })));
        menu.init_for_nsapp();
        // AppKit lists the open windows in this menu.
        if let Some(window) = window {
            window.set_as_windows_menu_for_nsapp();
        }
        MENU.with(|slot| {
            *slot.borrow_mut() = Some(Installed {
                _menu: menu,
                items,
                facts,
                undo: None,
            });
        });
        Ok(())
    }

    pub fn sync(facts: Facts, undo: Option<&str>, recording: bool) {
        MENU.with(|slot| {
            let mut slot = slot.borrow_mut();
            let Some(installed) = slot.as_mut() else {
                return;
            };
            for Item { id, item, keys } in &mut installed.items {
                let wanted = commands::command(*id).shortcut(Os::Mac);
                let wanted = wanted.filter(|_| !recording);
                if *keys == wanted {
                    continue;
                }
                let new = wanted.and_then(accelerator);
                let done = if new.is_some() {
                    item.set_key_accelerator(new).is_ok()
                } else {
                    let own = commands::command(*id).title();
                    let title = installed.undo.as_deref().filter(|_| *id == CommandId::Undo);
                    platform::clear_menu_shortcut(title.unwrap_or(own.as_ref()))
                };
                // An item that does not take its keys is tried again the next time.
                if done {
                    *keys = wanted;
                }
            }
            if installed.undo.as_deref() != undo {
                installed.undo = undo.map(str::to_owned);
                let item = installed
                    .items
                    .iter()
                    .find(|item| item.id == CommandId::Undo);
                if let Some(Item { item, .. }) = item {
                    let title = undo.map_or_else(
                        || commands::command(CommandId::Undo).title().into_owned(),
                        // muda takes a single & for the mark of an access key and drops it.
                        |undo| undo.replace('&', "&&"),
                    );
                    item.set_text(title);
                }
            }
            if installed.facts == facts {
                return;
            }
            for Item { id, item, .. } in &installed.items {
                let command = commands::command(*id);
                let enabled = command.is_enabled(facts);
                if enabled != command.is_enabled(installed.facts) {
                    item.set_enabled(enabled);
                }
            }
            installed.facts = facts;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands;

    fn commands_of(spec: &MenuSpec) -> Vec<CommandId> {
        spec.entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Command(id) => Some(*id),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn five_menus_with_the_application_first() {
        let bar = bar();
        let titles: Vec<&str> = bar.iter().map(|menu| menu.title.as_ref()).collect();
        assert_eq!(titles, [APP_NAME, "File", EDIT_TITLE, "View", "Window"]);
        assert!(EDIT_TITLE.starts_with("Edit") && EDIT_TITLE != "Edit");
    }

    #[test]
    fn every_command_with_a_menu_is_shown_once_and_in_table_order() {
        let shown: Vec<CommandId> = bar().iter().flat_map(commands_of).collect();
        let wanted: Vec<CommandId> = bar()
            .iter()
            .flat_map(|menu| {
                COMMANDS
                    .iter()
                    .filter(|command| command.menu == Some(menu.group))
                    .map(|command| command.id)
            })
            .collect();
        assert_eq!(shown, wanted);
        for id in CommandId::ALL {
            let times = shown.iter().filter(|shown| *shown == id).count();
            let expected = usize::from(commands::command(*id).menu.is_some());
            assert_eq!(times, expected, "{id:?}");
        }
    }

    #[test]
    fn every_shortcut_is_in_the_menu_so_macos_handles_it_before_iced() {
        for command in &COMMANDS {
            if command.shortcut(commands::Os::Mac).is_some() {
                assert!(command.menu.is_some(), "{:?}", command.id);
            }
        }
    }

    #[test]
    fn the_application_menu_has_about_settings_and_quit_around_the_system_items() {
        use Entry::{Command, Separator, System};
        let bar = bar();
        assert_eq!(
            bar[0].entries,
            [
                Command(CommandId::About),
                Separator,
                Command(CommandId::Settings),
                Separator,
                System(SystemItem::Services),
                Separator,
                System(SystemItem::Hide),
                System(SystemItem::HideOthers),
                System(SystemItem::ShowAll),
                Separator,
                Command(CommandId::Quit),
            ]
        );
        // The names in the menu come from the one constant.
        assert_eq!(
            commands::command(CommandId::Quit).title(),
            format!("Quit {APP_NAME}")
        );
    }

    #[test]
    fn edit_holds_our_own_items_only() {
        let bar = bar();
        let edit = &bar[2];
        assert_eq!(edit.group, MenuGroup::Edit);
        assert!(
            edit.entries
                .iter()
                .all(|entry| !matches!(entry, Entry::System(_))),
            "a system Copy or Paste would act on a native text view, and there is none"
        );
        let ids = commands_of(edit);
        for id in [
            CommandId::Undo,
            CommandId::Redo,
            CommandId::Cut,
            CommandId::Copy,
            CommandId::Paste,
            CommandId::SelectAll,
        ] {
            assert!(ids.contains(&id), "{id:?}");
        }
    }

    #[test]
    fn view_and_window_end_with_the_system_items() {
        use Entry::{Command, Separator, System};
        let bar = bar();
        let view = &bar[3].entries;
        assert_eq!(
            view[view.len() - 2..],
            [Separator, System(SystemItem::FullScreen)]
        );
        assert_eq!(
            bar[4].entries,
            [
                System(SystemItem::Minimize),
                System(SystemItem::Zoom),
                Separator,
                Command(CommandId::NextTab),
                Command(CommandId::PreviousTab),
                Separator,
                System(SystemItem::BringAllToFront),
            ]
        );
    }

    #[test]
    fn separators_only_stand_between_items() {
        for menu in bar() {
            assert_ne!(
                menu.entries.first(),
                Some(&Entry::Separator),
                "{}",
                menu.title
            );
            assert_ne!(
                menu.entries.last(),
                Some(&Entry::Separator),
                "{}",
                menu.title
            );
            for pair in menu.entries.windows(2) {
                assert_ne!(pair, [Entry::Separator, Entry::Separator], "{}", menu.title);
            }
        }
    }

    #[test]
    fn no_command_takes_the_shortcut_of_a_system_item() {
        let taken: Vec<(SystemItem, Shortcut)> = SystemItem::ALL
            .into_iter()
            .filter_map(|item| item.shortcut().map(|shortcut| (item, shortcut)))
            .collect();
        // Hide, Hide Others, Minimize and Full Screen have one.
        assert_eq!(taken.len(), 4);
        for command in &COMMANDS {
            for (item, shortcut) in &taken {
                assert_ne!(
                    command.shortcut(commands::Os::Mac),
                    Some(*shortcut),
                    "{:?} and {item:?} both want {}",
                    command.id,
                    shortcut.label(commands::Os::Mac)
                );
            }
        }
        // Every system item of the bar is in the list that is checked here.
        for menu in bar() {
            for entry in &menu.entries {
                if let Entry::System(item) = entry {
                    assert!(SystemItem::ALL.contains(item), "{item:?}");
                }
            }
        }
        assert_eq!(
            SystemItem::FullScreen
                .shortcut()
                .map(|s| s.label(commands::Os::Mac)),
            Some("⌃⌘F".to_owned())
        );
    }

    #[test]
    fn without_a_menu_nothing_breaks() {
        // Test threads are not the main thread, and other systems have no native menu.
        let result = install(Facts::NONE, |_| {});
        let expected = if cfg!(target_os = "macos") {
            PlatformError::NotMainThread
        } else {
            PlatformError::Unsupported
        };
        assert_eq!(result, Err(expected));
        sync(Facts::TAB, None, false);
        sync(Facts::TAB, Some("Undo Delete"), true);
    }
}
