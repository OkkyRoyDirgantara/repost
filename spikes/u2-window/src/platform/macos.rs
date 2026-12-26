//! AppKit glue. The only place with `unsafe` in the main program.
//!
//! Rules kept in this file:
//! - Every function that touches AppKit gets a `MainThreadMarker` first, or hops to the main thread.
//! - Nothing calls `terminate:` or `replyToApplicationShouldTerminate:` directly from iced's
//!   `update`: winit panics when an event arrives while its handler is still running.
//! - winit's delegate object is never replaced (winit panics). Methods are only *added* to its class.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::CStr;
use std::mem;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use block2::RcBlock;
use muda::accelerator::{Key as MenuKey, KeyAccelerator, Modifiers as MenuMods, NamedKey};
use muda::{IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationTerminateReply, NSEvent, NSEventType, NSPasteboard,
    NSPasteboardTypeString, NSView, NSWindow, NSWindowButton,
    NSWindowDidChangeBackingPropertiesNotification, NSWindowDidExitFullScreenNotification,
    NSWindowDidResizeNotification, NSWindowStyleMask, NSWindowWillEnterFullScreenNotification,
    NSWindowWillExitFullScreenNotification,
};
use objc2_core_foundation::{CFRunLoop, kCFRunLoopCommonModes};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSPoint, NSString, NSUserDefaults, ns_string,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::{PlatformError, TrafficLights};
use crate::commands::{self, COMMANDS, CommandId, KeyName, MenuGroup, Os, Shortcut};

/// A window by number. It can cross threads, and a closed window is simply not found any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeWindow(isize);

impl NativeWindow {
    pub fn from_handle(handle: &(impl HasWindowHandle + ?Sized)) -> Option<Self> {
        MainThreadMarker::new()?;
        let RawWindowHandle::AppKit(raw) = handle.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: the handle borrows the window, so its view is alive here, and we are on the
        // main thread.
        let view: &NSView = unsafe { raw.ns_view.cast().as_ref() };
        Some(Self(view.window()?.windowNumber()))
    }

    fn find(self, mtm: MainThreadMarker) -> Option<objc2::rc::Retained<NSWindow>> {
        NSApplication::sharedApplication(mtm).windowWithWindowNumber(self.0)
    }
}

/// Runs `work` on the main thread, after the current event has been handled.
///
/// This uses the run loop and not the main dispatch queue. While macOS waits for the answer to a
/// quit, it turns the run loop from inside another call. If that call came from the dispatch
/// queue, the queue is blocked, and the answer would never be delivered.
pub fn on_main(work: impl FnOnce() + Send + 'static) {
    let Some(main) = CFRunLoop::main() else {
        return;
    };
    let work = Cell::new(Some(work));
    let block = RcBlock::new(move || {
        if let Some(work) = work.take() {
            work();
        }
    });
    // SAFETY: the mode is a CFString constant. The block is sent once and run once on the main
    // thread, and what it owns is `Send`.
    unsafe {
        main.perform_block(
            kCFRunLoopCommonModes.map(|mode| mode.as_ref()),
            Some(&block),
        )
    };
    main.wake_up();
}

// ---------------------------------------------------------------- adding methods to winit classes

/// Adds a method to a class that already exists. Fails if the class itself already has it, so a
/// future winit that implements the method is noticed instead of silently overridden.
///
/// # Safety
/// `imp` must have exactly the signature described by `types`.
unsafe fn add_method(
    class: &'static AnyClass,
    selector: Sel,
    imp: Imp,
    types: &'static CStr,
) -> bool {
    let class = std::ptr::from_ref(class).cast_mut();
    // SAFETY: the class is registered and never freed; the caller vouches for `imp` and `types`.
    unsafe { objc2::ffi::class_addMethod(class, selector, imp, types.as_ptr()) }.as_bool()
}

// ---------------------------------------------------------------- quit

type QuitHandler = Box<dyn Fn() + Send + Sync>;
static QUIT_HANDLER: OnceLock<QuitHandler> = OnceLock::new();
static QUIT_PENDING: AtomicBool = AtomicBool::new(false);

extern "C-unwind" fn should_terminate(
    _this: &AnyObject,
    _sel: Sel,
    _app: *mut AnyObject,
) -> NSApplicationTerminateReply {
    let Some(handler) = QUIT_HANDLER.get() else {
        return NSApplicationTerminateReply::TerminateNow;
    };
    // A second request while the first is still open must not run the handler twice.
    if !QUIT_PENDING.swap(true, Ordering::SeqCst) {
        handler();
    }
    NSApplicationTerminateReply::TerminateLater
}

/// Catches every way macOS ends the app: Dock, logout, shutdown, and `terminate:` in general.
///
/// winit's delegate has no `applicationShouldTerminate:`, so AppKit would end the process without
/// a word. `handler` must lead to exactly one [`answer_quit`].
/// Call once, after the event loop exists (iced: in the `boot` closure).
pub fn install_quit_hook(handler: impl Fn() + Send + Sync + 'static) -> Result<(), PlatformError> {
    let mtm = MainThreadMarker::new().ok_or(PlatformError::NotMainThread)?;
    let class = AnyClass::get(c"WinitApplicationDelegate")
        .ok_or(PlatformError::WinitChanged("WinitApplicationDelegate"))?;
    let _ = QUIT_HANDLER.set(Box::new(handler));

    type Hook =
        extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> NSApplicationTerminateReply;
    // SAFETY: function pointers have the same size; the runtime calls it with the signature given
    // in the type string: NSUInteger result, self, selector, one object.
    let added = unsafe {
        let imp = mem::transmute::<Hook, Imp>(should_terminate);
        add_method(class, sel!(applicationShouldTerminate:), imp, c"Q@:@")
    };
    if !added {
        return Err(PlatformError::WinitChanged(
            "a free applicationShouldTerminate:",
        ));
    }
    // AppKit may remember which methods a delegate has, so hand it the same delegate again.
    let app = NSApplication::sharedApplication(mtm);
    if let Some(delegate) = app.delegate() {
        app.setDelegate(Some(&delegate));
    }
    Ok(())
}

/// Finishes a quit that was started by the hook. `false` keeps the app running.
///
/// With `true` the process ends inside this call's main thread block: `run()` does not return and
/// destructors do not run, so everything must be on disk before.
pub fn answer_quit(allow: bool) {
    on_main(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        if QUIT_PENDING.swap(false, Ordering::SeqCst) {
            NSApplication::sharedApplication(mtm).replyToApplicationShouldTerminate(allow);
        }
    });
}

// ---------------------------------------------------------------- menu

/// The invisible character keeps AppKit from recognising the menu and adding Writing Tools,
/// AutoFill, Dictation and Emoji. They act on native text views; winit 0.30 also drops text that
/// arrives without a key press.
const EDIT_TITLE: &str = "Edit\u{200b}";

struct MenuBar {
    _menu: Menu,
    items: HashMap<CommandId, MenuItem>,
}

thread_local! {
    static MENU: RefCell<Option<MenuBar>> = const { RefCell::new(None) };
}

fn accelerator(shortcut: Shortcut) -> KeyAccelerator {
    let mut mods = MenuMods::empty();
    mods.set(MenuMods::META, shortcut.mods.cmd);
    mods.set(MenuMods::CONTROL, shortcut.mods.ctrl);
    mods.set(MenuMods::ALT, shortcut.mods.alt);
    mods.set(MenuMods::SHIFT, shortcut.mods.shift);
    let key = match shortcut.key {
        KeyName::Char(c) => MenuKey::Character(c.to_string()),
        KeyName::Enter => MenuKey::Named(NamedKey::Enter),
    };
    KeyAccelerator::new(mods, key)
}

/// Replaces winit's default menu. Call after the first window has opened: winit builds its own
/// menu when the app finishes launching.
///
/// `on_command` runs on the main thread, inside AppKit's event handling. It should only send a
/// message.
pub fn install_menu(
    on_command: impl Fn(CommandId) + Send + Sync + 'static,
) -> Result<(), PlatformError> {
    MainThreadMarker::new().ok_or(PlatformError::NotMainThread)?;
    let mut items = HashMap::new();
    let mut build = |title: &str, group: MenuGroup| -> muda::Result<Submenu> {
        let submenu = Submenu::new(title, true);
        for command in COMMANDS
            .iter()
            .filter(|command| command.menu == Some(group))
        {
            if command.separator_before {
                submenu.append(&PredefinedMenuItem::separator())?;
            }
            if command.id == CommandId::Quit {
                // Hide and Services act on the application itself, never on a text field, so the
                // ready-made items are right for them.
                let extra: [&dyn IsMenuItem; 6] = [
                    &PredefinedMenuItem::services(None),
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::hide(Some("Hide Repost")),
                    &PredefinedMenuItem::hide_others(None),
                    &PredefinedMenuItem::show_all(None),
                    &PredefinedMenuItem::separator(),
                ];
                submenu.append_items(&extra)?;
            }
            let item = MenuItem::with_id(command.name, command.title, true, None);
            item.set_key_accelerator(command.shortcut(Os::Mac).map(accelerator))?;
            submenu.append(&item)?;
            items.insert(command.id, item);
        }
        Ok(submenu)
    };
    let mut menu_bar = || -> muda::Result<(Menu, Submenu)> {
        let app = build("Repost", MenuGroup::App)?;
        let file = build("File", MenuGroup::File)?;
        let edit = build(EDIT_TITLE, MenuGroup::Edit)?;
        let view = build("View", MenuGroup::View)?;
        view.append_items(&[
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::fullscreen(None),
        ])?;
        let window = Submenu::with_items(
            "Window",
            true,
            &[
                &PredefinedMenuItem::minimize(None),
                &PredefinedMenuItem::zoom(None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::bring_all_to_front(None),
            ],
        )?;
        Ok((
            Menu::with_items(&[&app, &file, &edit, &view, &window])?,
            window,
        ))
    };
    let (menu, window) = menu_bar().map_err(|_| PlatformError::Menu)?;

    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        if let Some(command) = commands::by_name(event.id().as_ref())
            && (command.repeats || !key_is_held())
        {
            on_command(command.id);
        }
    })));
    menu.init_for_nsapp();
    window.set_as_windows_menu_for_nsapp();
    MENU.with(|slot| *slot.borrow_mut() = Some(MenuBar { _menu: menu, items }));
    Ok(())
}

/// Whether the event that chose the menu item is an automatic key repeat. AppKit runs the item
/// again for each of them, which would send a request several times.
fn key_is_held() -> bool {
    MainThreadMarker::new()
        .and_then(|mtm| NSApplication::sharedApplication(mtm).currentEvent())
        .is_some_and(|event| event.r#type() == NSEventType::KeyDown && event.isARepeat())
}

pub fn set_command_enabled(id: CommandId, enabled: bool) {
    MENU.with(|slot| {
        if let Some(item) = slot.borrow().as_ref().and_then(|menu| menu.items.get(&id)) {
            item.set_enabled(enabled);
        }
    });
}

// ---------------------------------------------------------------- header as title bar

extern "C-unwind" fn no(_this: &AnyObject, _sel: Sel) -> Bool {
    Bool::NO
}

/// Makes AppKit leave the content under the hidden title bar alone. winit's view is not opaque, so
/// AppKit treats its top 32 points as background to drag the window by. Measured: in a window that
/// is not active, iced gets no mouse events there at all, so buttons in the header are dead.
/// Dragging from the empty header works through [`drag_window`].
/// Call after the first window has opened: winit registers its view class only then.
pub fn let_header_own_the_mouse() -> Result<(), PlatformError> {
    MainThreadMarker::new().ok_or(PlatformError::NotMainThread)?;
    let class = AnyClass::get(c"WinitView").ok_or(PlatformError::WinitChanged("WinitView"))?;
    type Hook = extern "C-unwind" fn(&AnyObject, Sel) -> Bool;
    // SAFETY: BOOL result, self, selector, no arguments. BOOL is `B` on Apple Silicon and a signed
    // char (`c`) on Intel; the encoding is taken from the type to fit both.
    let added = unsafe {
        let imp = mem::transmute::<Hook, Imp>(no);
        let types = if cfg!(target_arch = "aarch64") {
            c"B@:"
        } else {
            c"c@:"
        };
        add_method(class, sel!(mouseDownCanMoveWindow), imp, types)
    };
    if added {
        Ok(())
    } else {
        Err(PlatformError::WinitChanged("a free mouseDownCanMoveWindow"))
    }
}

/// Does what the user chose under System Settings for a double click on a title bar.
pub fn title_bar_double_click(window: NativeWindow) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(window) = window.find(mtm) else {
        return;
    };
    if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
        return;
    }
    let choice = NSUserDefaults::standardUserDefaults()
        .stringForKey(ns_string!("AppleActionOnDoubleClick"))
        .map(|choice| choice.to_string());
    match choice.as_deref() {
        Some("None") => {}
        Some("Minimize") => window.performMiniaturize(None),
        // "Maximize" is "Zoom" in System Settings. "Fill" has no public call, zoom is the closest.
        _ => window.performZoom(None),
    }
}

/// Starts moving the window with the mouse. Use this instead of `iced::window::drag`: iced acts at
/// the end of the turn, and after a quick tap the current event is then already the release.
/// AppKit expects the press.
pub fn drag_window(window: NativeWindow) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(window) = window.find(mtm) else {
        return;
    };
    if let Some(event) = NSApplication::sharedApplication(mtm).currentEvent()
        && matches!(
            event.r#type(),
            NSEventType::LeftMouseDown | NSEventType::LeftMouseDragged
        )
    {
        window.performWindowDragWithEvent(&event);
    }
}

/// How fast a double click must be, as set in System Settings.
pub fn double_click_interval() -> Duration {
    Duration::try_from_secs_f64(NSEvent::doubleClickInterval())
        .unwrap_or(Duration::from_millis(500))
}

/// Centres close, minimise and zoom in a header that is taller than the system title bar, and
/// keeps them there.
///
/// AppKit puts the buttons back on every resize. The observers run inside the same resize step, so
/// the buttons never show up in the old place. `on_full_screen` tells when the header has to make
/// room for them (`false`) or can use their space (`true`). Call once per window.
pub fn keep_traffic_lights_centered(
    window: NativeWindow,
    header_height: f64,
    left: f64,
    on_full_screen: impl Fn(bool) + 'static,
) -> Result<(), PlatformError> {
    let mtm = MainThreadMarker::new().ok_or(PlatformError::NotMainThread)?;
    let target = window.find(mtm).ok_or(PlatformError::Unsupported)?;
    let on_full_screen = Rc::new(on_full_screen);
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: reading AppKit string constants.
    let names = unsafe {
        [
            (NSWindowDidResizeNotification, None),
            (NSWindowDidChangeBackingPropertiesNotification, None),
            (NSWindowWillEnterFullScreenNotification, Some(true)),
            (NSWindowWillExitFullScreenNotification, Some(false)),
            (NSWindowDidExitFullScreenNotification, Some(false)),
        ]
    };
    for (name, full_screen) in names {
        let on_full_screen = on_full_screen.clone();
        let block = RcBlock::new(move |_: NonNull<NSNotification>| {
            if let Some(on) = full_screen {
                on_full_screen(on);
            }
            place_traffic_lights(window, header_height, left);
        });
        // SAFETY: AppKit posts these on the main thread, and without a queue the block runs right
        // there, so the non-`Send` captures never leave it. The observer lives as long as the app.
        unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(name),
                Some(&*target),
                None,
                &block,
            );
        }
    }
    place_traffic_lights(window, header_height, left);
    Ok(())
}

fn place_traffic_lights(window: NativeWindow, header_height: f64, left: f64) -> Option<()> {
    let window = window.find(MainThreadMarker::new()?)?;
    if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
        return None;
    }
    let buttons = [
        window.standardWindowButton(NSWindowButton::CloseButton)?,
        window.standardWindowButton(NSWindowButton::MiniaturizeButton)?,
        window.standardWindowButton(NSWindowButton::ZoomButton)?,
    ];
    // SAFETY: plain view hierarchy reads on the main thread.
    let container = unsafe { buttons[0].superview()?.superview() }?;

    let mut frame = container.frame();
    let top = window.frame().size.height - header_height;
    if frame.size.height != header_height || frame.origin.y != top {
        frame.size.height = header_height;
        frame.origin.y = top;
        container.setFrame(frame);
    }
    let step = buttons[1].frame().origin.x - buttons[0].frame().origin.x;
    for (index, button) in buttons.iter().enumerate() {
        let y = (header_height - button.frame().size.height) / 2.0;
        button.setFrameOrigin(NSPoint::new(left + step * index as f64, y));
    }
    Some(())
}

/// Where the standard window buttons are now.
pub(crate) fn traffic_lights(window: &NSWindow) -> Option<TrafficLights> {
    let close = window.standardWindowButton(NSWindowButton::CloseButton)?;
    let zoom = window.standardWindowButton(NSWindowButton::ZoomButton)?;
    let first = close.convertRect_toView(close.bounds(), None);
    let last = zoom.convertRect_toView(zoom.bounds(), None);
    Some(TrafficLights {
        left: first.origin.x,
        right: last.origin.x + last.size.width,
        center_y: window.frame().size.height - (first.origin.y + first.size.height / 2.0),
    })
}

// ---------------------------------------------------------------- activation

/// Brings the window to the front, also when it is in the Dock or the app is hidden.
pub fn bring_to_front(window: NativeWindow) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    app.unhide(None);
    if let Some(window) = window.find(mtm) {
        if window.isMiniaturized() {
            window.deminiaturize(None);
        }
        window.makeKeyAndOrderFront(None);
        window.orderFrontRegardless();
    }
    #[allow(deprecated)] // `activate` alone is only a request and is ignored from the background.
    app.activateIgnoringOtherApps(true);
}

// ---------------------------------------------------------------- clipboard

/// Writes plain text to the general clipboard without going through iced.
/// Only needed if iced's own path turns out to damage text.
pub fn write_clipboard(text: &str) -> Result<(), PlatformError> {
    MainThreadMarker::new().ok_or(PlatformError::NotMainThread)?;
    write_text(&NSPasteboard::generalPasteboard(), text);
    Ok(())
}

pub(crate) fn write_text(pasteboard: &NSPasteboard, text: &str) -> bool {
    pasteboard.clearContents();
    // SAFETY: reading an AppKit string constant.
    let kind = unsafe { NSPasteboardTypeString };
    pasteboard.setString_forType(&NSString::from_str(text), kind)
}
