//! Drives a real window from inside its own process. Not for the real program: this module only
//! exists with the `testkit` feature.
//!
//! Every event is built here and posted to our own `NSApplication`; nothing goes through the
//! window server, so no other app can receive it. The general clipboard is swapped for a private
//! one before iced connects to it, and this module never asks for the real one.

use std::mem;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{ClassType, MainThreadMarker, class, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSApplication, NSEvent, NSEventModifierFlags,
    NSEventType, NSMenu, NSPasteboard, NSPasteboardTypeString, NSWindow, NSWindowButton,
    NSWindowStyleMask,
};
use objc2_core_graphics::{CGEvent, CGEventField, CGEventFlags};
use objc2_foundation::{NSPoint, NSProcessInfo, NSString};

use super::super::TrafficLights;
use super::{on_main, traffic_lights};

/// How often the window buttons were put in their place. It must stand still while nothing
/// happens to the window: AppKit and this app must not move them back and forth.
pub static LIGHT_PLACEMENTS: AtomicUsize = AtomicUsize::new(0);

/// Runs `work` on the main thread and waits for the answer. Never call it from the main thread.
pub fn on_main_wait<T: Send + 'static>(
    work: impl FnOnce(MainThreadMarker) -> T + Send + 'static,
) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    on_main(move || {
        if let Some(mtm) = MainThreadMarker::new() {
            let _ = tx.send(work(mtm));
        }
    });
    rx.recv_timeout(Duration::from_secs(5)).ok()
}

fn first_window(mtm: MainThreadMarker) -> Option<Retained<NSWindow>> {
    let class = AnyClass::get(c"WinitWindow")?;
    NSApplication::sharedApplication(mtm)
        .windows()
        .iter()
        .find(|window| {
            // SAFETY: isKindOfClass: takes a class and returns BOOL.
            unsafe { msg_send![&**window, isKindOfClass: class] }
        })
}

// ---------------------------------------------------------------- keeping out of the user's way

type Activate = extern "C-unwind" fn(&AnyObject, Sel, Bool);
static REAL_ACTIVATE: OnceLock<Activate> = OnceLock::new();
static MAY_ACTIVATE: AtomicBool = AtomicBool::new(false);
/// How often the app asked to become the active one.
pub static ACTIVATIONS: AtomicU32 = AtomicU32::new(0);

extern "C-unwind" fn activate_if_allowed(this: &AnyObject, sel: Sel, flag: Bool) {
    ACTIVATIONS.fetch_add(1, Ordering::SeqCst);
    if MAY_ACTIVATE.load(Ordering::SeqCst)
        && let Some(real) = REAL_ACTIVATE.get()
    {
        real(this, sel, flag);
    }
}

/// Makes "activate me" a counted no-op, so a test window never takes the keyboard from the
/// person at the computer. Call before the event loop starts: winit activates at launch.
pub fn do_not_activate() {
    let Some(method) = NSApplication::class().instance_method(sel!(activateIgnoringOtherApps:))
    else {
        return;
    };
    // SAFETY: the replacement and the stored original have the signature of the method.
    unsafe {
        let real = method.set_implementation(mem::transmute::<Activate, Imp>(activate_if_allowed));
        let _ = REAL_ACTIVATE.set(mem::transmute::<Imp, Activate>(real));
    }
}

/// For a run by hand that wants to see the real activation.
pub fn allow_activation() {
    MAY_ACTIVATE.store(true, Ordering::SeqCst);
}

static PRIVATE_NAME: Mutex<Option<String>> = Mutex::new(None);

fn private_pasteboard() -> Option<Retained<NSPasteboard>> {
    let name = PRIVATE_NAME.lock().ok()?.clone()?;
    Some(NSPasteboard::pasteboardWithName(&NSString::from_str(&name)))
}

extern "C-unwind" fn private_instead_of_general(_class: &AnyClass, _sel: Sel) -> *mut AnyObject {
    match private_pasteboard() {
        Some(pasteboard) => Retained::autorelease_ptr(pasteboard).cast(),
        None => std::ptr::null_mut(),
    }
}

/// From now on `NSPasteboard.generalPasteboard` means a private pasteboard, but only in this
/// process. iced and `platform::write_clipboard` run their real code against it. Call before the
/// event loop starts.
pub fn use_private_pasteboard(name: &str) {
    if let Ok(mut slot) = PRIVATE_NAME.lock() {
        *slot = Some(name.to_owned());
    }
    type New = extern "C-unwind" fn(&AnyClass, Sel) -> *mut AnyObject;
    if let Some(method) = NSPasteboard::class().class_method(sel!(generalPasteboard)) {
        // SAFETY: same signature as +generalPasteboard; the result is autoreleased like there.
        unsafe {
            method.set_implementation(mem::transmute::<New, Imp>(private_instead_of_general))
        };
    }
}

/// Whether the swap above is in place. Check before anything writes "the clipboard".
pub fn private_pasteboard_active() -> bool {
    PRIVATE_NAME.lock().is_ok_and(|name| name.is_some())
}

/// How often the private pasteboard changed. Clearing and writing each count.
pub fn private_change_count() -> isize {
    private_pasteboard().map_or(-1, |pasteboard| pasteboard.changeCount())
}

pub fn private_text() -> Option<String> {
    // SAFETY: reading an AppKit string constant.
    let kind = unsafe { NSPasteboardTypeString };
    private_pasteboard()?
        .stringForType(kind)
        .map(|text| text.to_string())
}

/// Frees the private pasteboard in the pasteboard server. Call when the test is over.
pub fn release_private_pasteboard() {
    if let Some(pasteboard) = private_pasteboard() {
        // SAFETY: -[NSPasteboard releaseGlobally] takes no arguments and returns nothing.
        unsafe {
            let _: () = msg_send![&*pasteboard, releaseGlobally];
        }
    }
}

// ---------------------------------------------------------------- keys

#[derive(Debug, Clone, Copy)]
pub struct Stroke {
    pub chars: &'static str,
    pub bare: &'static str,
    pub code: u16,
    pub cmd: bool,
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    /// Set by the system for the F keys.
    pub function: bool,
}

pub const fn plain(chars: &'static str, code: u16) -> Stroke {
    Stroke {
        chars,
        bare: chars,
        code,
        cmd: false,
        shift: false,
        alt: false,
        ctrl: false,
        function: false,
    }
}

/// Key codes of a US keyboard, as AppKit numbers them, with the text the key gives alone,
/// with Shift and with Option.
const US_KEYS: &[(char, u16, &str, &str, &str)] = &[
    ('a', 0, "a", "A", "å"),
    ('s', 1, "s", "S", "ß"),
    ('d', 2, "d", "D", "∂"),
    ('f', 3, "f", "F", "ƒ"),
    ('h', 4, "h", "H", "˙"),
    ('g', 5, "g", "G", "©"),
    ('z', 6, "z", "Z", "Ω"),
    ('x', 7, "x", "X", "≈"),
    ('c', 8, "c", "C", "ç"),
    ('v', 9, "v", "V", "√"),
    ('b', 11, "b", "B", "∫"),
    ('q', 12, "q", "Q", "œ"),
    ('w', 13, "w", "W", "∑"),
    ('r', 15, "r", "R", "®"),
    ('y', 16, "y", "Y", "¥"),
    ('t', 17, "t", "T", "†"),
    ('1', 18, "1", "!", "¡"),
    ('o', 31, "o", "O", "ø"),
    ('p', 35, "p", "P", "π"),
    ('l', 37, "l", "L", "¬"),
    ('j', 38, "j", "J", "∆"),
    ('k', 40, "k", "K", "˚"),
    ('\\', 42, "\\", "|", "«"),
    (',', 43, ",", "<", "≤"),
    ('n', 45, "n", "N", "˜"),
    ('m', 46, "m", "M", "µ"),
];

/// The key press for a shortcut of the command table, as a US keyboard sends it. `None` for
/// a key this table does not know.
pub fn stroke_for(shortcut: crate::commands::Shortcut) -> Option<Stroke> {
    use crate::commands::KeyName;
    let mods = shortcut.mods;
    let (chars, bare, code, function) = match shortcut.key {
        KeyName::Char(key) => {
            let (_, code, alone, shifted, option) =
                US_KEYS.iter().copied().find(|(c, ..)| *c == key)?;
            // With Option the key gives another sign. Cmd and Ctrl leave the letter alone, and
            // "ignoring modifiers" still honours Shift.
            let chars = if mods.alt { option } else { alone };
            (chars, if mods.shift { shifted } else { alone }, code, false)
        }
        KeyName::Enter => ("\r", "\r", 36, false),
        // Shift+Tab is reported as "back tab".
        KeyName::Tab if mods.shift => ("\u{19}", "\u{19}", 48, false),
        KeyName::Tab => ("\t", "\t", 48, false),
        KeyName::F(6) => ("\u{f709}", "\u{f709}", 97, true),
        KeyName::F(_) => return None,
    };
    Some(Stroke {
        chars,
        bare,
        code,
        cmd: mods.cmd,
        shift: mods.shift,
        alt: mods.alt,
        ctrl: mods.ctrl,
        function,
    })
}

pub const fn cmd(chars: &'static str, code: u16) -> Stroke {
    Stroke {
        cmd: true,
        ..plain(chars, code)
    }
}
pub const fn cmd_shift(chars: &'static str, code: u16) -> Stroke {
    Stroke {
        shift: true,
        ..cmd(chars, code)
    }
}
pub const fn cmd_alt(chars: &'static str, code: u16) -> Stroke {
    Stroke {
        alt: true,
        ..cmd(chars, code)
    }
}

fn flags(stroke: Stroke) -> NSEventModifierFlags {
    let mut flags = NSEventModifierFlags::empty();
    // The low bits are the "left key" bits that real events carry.
    if stroke.cmd {
        flags |= NSEventModifierFlags::Command | NSEventModifierFlags(0x08);
    }
    if stroke.shift {
        flags |= NSEventModifierFlags::Shift | NSEventModifierFlags(0x02);
    }
    if stroke.alt {
        flags |= NSEventModifierFlags::Option | NSEventModifierFlags(0x20);
    }
    if stroke.ctrl {
        flags |= NSEventModifierFlags::Control | NSEventModifierFlags(0x01);
    }
    flags
}

fn key_event(
    window: &NSWindow,
    kind: NSEventType,
    flags: NSEventModifierFlags,
    chars: &str,
    bare: &str,
    code: u16,
    repeat: bool,
) -> Option<Retained<NSEvent>> {
    NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        kind,
        NSPoint::new(0.0, 0.0),
        flags,
        NSProcessInfo::processInfo().systemUptime(),
        window.windowNumber(),
        None,
        &NSString::from_str(chars),
        &NSString::from_str(bare),
        repeat,
        code,
    )
}

/// The key event as the system builds it for this key and the keyboard layout in use. It is made
/// in memory and handed to our own application only; it is never posted to the system.
///
/// AppKit matches the shortcuts of the menu bar against data inside the event that an event
/// put together from strings does not have: such an event with Shift finds no menu item, or
/// the item without Shift.
fn system_key_event(
    window: &NSWindow,
    kind: NSEventType,
    flags: NSEventModifierFlags,
    code: u16,
    repeat: bool,
) -> Option<Retained<NSEvent>> {
    /// The number of the window the event is for. The system headers give this field no name.
    const TARGET_WINDOW: CGEventField = CGEventField(51);
    let event = CGEvent::new_keyboard_event(None, code, kind == NSEventType::KeyDown)?;
    // Without this the event would carry the keys that are really held right now.
    CGEvent::set_flags(Some(&event), CGEventFlags(flags.0 as u64));
    if repeat {
        CGEvent::set_integer_value_field(Some(&event), CGEventField::KeyboardEventAutorepeat, 1);
    }
    CGEvent::set_integer_value_field(
        Some(&event),
        TARGET_WINDOW,
        i64::try_from(window.windowNumber()).ok()?,
    );
    NSEvent::eventWithCGEvent(&event).filter(|made| made.windowNumber() == window.windowNumber())
}

/// Whether the keyboard layout in use has this key where a US keyboard has it. If not, the
/// stroke is sent as an event put together from strings, which the menu bar may not recognise.
pub fn layout_has(stroke: Stroke) -> bool {
    on_main_wait(move |mtm| {
        let window = first_window(mtm)?;
        let event = system_key_event(
            &window,
            NSEventType::KeyDown,
            key_flags(stroke),
            stroke.code,
            false,
        )?;
        Some(same_key(&event, stroke))
    })
    .flatten()
    .unwrap_or(false)
}

fn same_key(event: &NSEvent, stroke: Stroke) -> bool {
    event
        .characters()
        .is_some_and(|c| c.to_string() == stroke.chars)
        && event
            .charactersIgnoringModifiers()
            .is_some_and(|c| c.to_string() == stroke.bare)
}

/// The flags on the key event itself. An F key carries the function flag there; it is no
/// modifier that is pressed before.
fn key_flags(stroke: Stroke) -> NSEventModifierFlags {
    if stroke.function {
        flags(stroke) | NSEventModifierFlags::Function
    } else {
        flags(stroke)
    }
}

/// The events a real key press makes: modifier down, key down, `held` repeats, key up, modifier up.
fn stroke_events(window: &NSWindow, stroke: Stroke, held: usize) -> Vec<Retained<NSEvent>> {
    let f = flags(stroke);
    let none = NSEventModifierFlags::empty();
    let on_key = key_flags(stroke);
    let key = |kind, repeat| {
        // On another keyboard layout the key code means another key: then the strings decide.
        if let Some(event) = system_key_event(window, kind, on_key, stroke.code, repeat)
            .filter(|event| same_key(event, stroke))
        {
            return Some(event);
        }
        key_event(
            window,
            kind,
            on_key,
            stroke.chars,
            stroke.bare,
            stroke.code,
            repeat,
        )
    };
    let modifier = |flags| key_event(window, NSEventType::FlagsChanged, flags, "", "", 55, false);
    let mut events = Vec::new();
    if !f.is_empty() {
        events.extend(modifier(f));
    }
    events.extend(key(NSEventType::KeyDown, false));
    events.extend((0..held).filter_map(|_| key(NSEventType::KeyDown, true)));
    events.extend(key(NSEventType::KeyUp, false));
    if !f.is_empty() {
        events.extend(modifier(none));
    }
    events
}

/// One key held long enough for `held` automatic repeats.
pub fn hold_key(stroke: Stroke, held: usize) {
    on_main_wait(move |mtm| {
        let app = NSApplication::sharedApplication(mtm);
        let Some(window) = first_window(mtm) else {
            return;
        };
        for event in stroke_events(&window, stroke, held) {
            app.postEvent_atStart(&event, false);
        }
    });
}

/// Puts the strokes in our own event queue, all at once, as fast typing would.
pub fn post_keys(strokes: &[Stroke]) {
    let strokes = strokes.to_vec();
    on_main_wait(move |mtm| {
        let app = NSApplication::sharedApplication(mtm);
        let Some(window) = first_window(mtm) else {
            return;
        };
        for stroke in strokes {
            for event in stroke_events(&window, stroke, 0) {
                app.postEvent_atStart(&event, false);
            }
        }
    });
}

/// Handles the strokes and calls `terminate:` right after, without giving the run loop a turn.
/// iced has then received the keys but not yet processed them: the worst case for a draft.
pub fn type_then_terminate(strokes: &[Stroke], still_queued: &[Stroke]) {
    let (strokes, still_queued) = (strokes.to_vec(), still_queued.to_vec());
    on_main(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let Some(window) = first_window(mtm) else {
            return;
        };
        for stroke in strokes {
            for event in stroke_events(&window, stroke, 0) {
                app.sendEvent(&event);
            }
        }
        for stroke in still_queued {
            for event in stroke_events(&window, stroke, 0) {
                app.postEvent_atStart(&event, false);
            }
        }
        app.terminate(None);
    });
}

/// Runs `before` and calls `terminate:` right after, in the same turn of the run loop: what
/// `before` sent to the app is waiting, not handled, when macOS asks whether the app may end.
pub fn terminate_after(before: impl FnOnce() + Send + 'static) {
    on_main(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        before();
        NSApplication::sharedApplication(mtm).terminate(None);
    });
}

/// Handles the strokes and presses the red button right after, in the same turn of the run
/// loop. A real click on the button also comes after the keys before it.
pub fn type_then_close(strokes: &[Stroke]) {
    let strokes = strokes.to_vec();
    on_main(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let Some(window) = first_window(mtm) else {
            return;
        };
        for stroke in strokes {
            for event in stroke_events(&window, stroke, 0) {
                app.sendEvent(&event);
            }
        }
        window.performClose(None);
    });
}

/// Handles the strokes, then sends this process the quit event of the Dock (or of a logout).
pub fn type_then_quit_event(strokes: &[Stroke], logout: bool) {
    let strokes = strokes.to_vec();
    on_main(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let Some(window) = first_window(mtm) else {
            return;
        };
        for stroke in strokes {
            for event in stroke_events(&window, stroke, 0) {
                app.sendEvent(&event);
            }
        }
        send_quit_event(logout);
    });
}

/// The Apple event that the Dock and the login window use, addressed to this very process.
fn send_quit_event(logout: bool) {
    const fn code(s: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*s)
    }
    // SAFETY: documented NSAppleEventDescriptor calls with valid arguments. The target is the
    // descriptor of the current process, so the event cannot reach another application.
    unsafe {
        let class = class!(NSAppleEventDescriptor);
        let me: Retained<AnyObject> = msg_send![class, currentProcessDescriptor];
        let event: Retained<AnyObject> = msg_send![
            class, appleEventWithEventClass: code(b"aevt"), eventID: code(b"quit"),
            targetDescriptor: &*me, returnID: -1i16, transactionID: 0i32
        ];
        if logout {
            let why: Retained<AnyObject> = msg_send![class, descriptorWithEnumCode: code(b"rlgo")];
            let _: () =
                msg_send![&*event, setAttributeDescriptor: &*why, forKeyword: code(b"why?")];
        }
        let no_error: *mut *mut AnyObject = std::ptr::null_mut();
        // 1 = no reply wanted.
        let _: Option<Retained<AnyObject>> =
            msg_send![&*event, sendEventWithOptions: 1usize, timeout: 5.0f64, error: no_error];
    }
}

// ---------------------------------------------------------------- mouse

/// `x`, `y` in points from the top left of the window.
pub fn post_click(x: f64, y: f64, clicks: isize) {
    for click in 1..=clicks {
        post_mouse(x, y, click, NSEventType::LeftMouseDown);
        std::thread::sleep(Duration::from_millis(60));
        post_mouse(x, y, click, NSEventType::LeftMouseUp);
        std::thread::sleep(Duration::from_millis(60));
    }
}

/// Press and release in one go, as tap to click may do.
pub fn post_tap(x: f64, y: f64) {
    on_main(move || {
        post_mouse_here(x, y, 1, NSEventType::LeftMouseDown);
        post_mouse_here(x, y, 1, NSEventType::LeftMouseUp);
    });
}

fn post_mouse(x: f64, y: f64, click: isize, kind: NSEventType) {
    on_main_wait(move |_| post_mouse_here(x, y, click, kind));
}

fn post_mouse_here(x: f64, y: f64, click: isize, kind: NSEventType) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let Some(window) = first_window(mtm) else {
        return;
    };
    let point = NSPoint::new(x, window.frame().size.height - y);
    let pressure = if kind == NSEventType::LeftMouseDown {
        1.0
    } else {
        0.0
    };
    let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        point,
        NSEventModifierFlags::empty(),
        NSProcessInfo::processInfo().systemUptime(),
        window.windowNumber(),
        None,
        0,
        click,
        pressure,
    );
    if let Some(event) = event {
        app.postEvent_atStart(&event, false);
    }
}

/// Resizes in steps and reads the button position inside the same main thread turn, before
/// anything else can run. Returns the largest distance from `center`.
pub fn worst_offset_while_resizing(center: f64) -> f64 {
    on_main_wait(move |mtm| {
        let window = first_window(mtm)?;
        let start = window.frame();
        let mut worst: f64 = 0.0;
        for step in 1..=20 {
            let mut frame = start;
            frame.size.width += f64::from(step) * 7.0;
            frame.size.height += f64::from(step) * 5.0;
            window.setFrame_display(frame, true);
            let lights = traffic_lights(&window)?;
            worst = worst.max((lights.center_y - center).abs());
        }
        window.setFrame_display(start, true);
        Some(worst)
    })
    .flatten()
    .unwrap_or(f64::NAN)
}

pub static DRAGS: AtomicU32 = AtomicU32::new(0);
pub static ZOOMS: AtomicU32 = AtomicU32::new(0);
pub static LAST_DRAG_EVENT: AtomicUsize = AtomicUsize::new(0);

extern "C-unwind" fn count_drag(_this: &AnyObject, _sel: Sel, event: &NSEvent) {
    DRAGS.fetch_add(1, Ordering::SeqCst);
    LAST_DRAG_EVENT.store(event.r#type().0, Ordering::SeqCst);
}
extern "C-unwind" fn count_zoom(this: &NSWindow, _sel: Sel, sender: *mut AnyObject) {
    ZOOMS.fetch_add(1, Ordering::SeqCst);
    // SAFETY: forwards to the inherited method with the same argument.
    unsafe {
        let _: () = msg_send![super(this, NSWindow::class()), zoom: sender];
    }
}

/// Counts `zoom:` (and still does it) and counts window drags (without doing them: a drag with a
/// made-up event would tie the window to the user's real mouse). Call after the first window
/// has opened.
pub fn count_window_calls() {
    let Some(class) = AnyClass::get(c"WinitWindow") else {
        return;
    };
    let class = std::ptr::from_ref(class).cast_mut();
    type Drag = extern "C-unwind" fn(&AnyObject, Sel, &NSEvent);
    type Zoom = extern "C-unwind" fn(&NSWindow, Sel, *mut AnyObject);
    // SAFETY: both have the signature in the type string: void result and one object. The class
    // is registered and never freed.
    unsafe {
        objc2::ffi::class_addMethod(
            class,
            sel!(performWindowDragWithEvent:),
            mem::transmute::<Drag, Imp>(count_drag),
            c"v@:@".as_ptr(),
        );
        objc2::ffi::class_addMethod(
            class,
            sel!(zoom:),
            mem::transmute::<Zoom, Imp>(count_zoom),
            c"v@:@".as_ptr(),
        );
    }
}

// ---------------------------------------------------------------- window, theme, menu

#[derive(Debug, Clone, Default)]
pub struct WindowInfo {
    pub size: (f64, f64),
    pub zoomed: bool,
    pub full_screen: bool,
    pub minimised: bool,
    pub visible: bool,
    pub key: bool,
    pub app_active: bool,
    pub lights: Option<TrafficLights>,
    pub title_bar_height: f64,
    pub own_appearance: bool,
}

pub fn window_info() -> WindowInfo {
    on_main_wait(|mtm| {
        let window = first_window(mtm)?;
        let size = window.frame().size;
        let title_bar = window
            .standardWindowButton(NSWindowButton::CloseButton)
            // SAFETY: a plain view hierarchy read on the main thread.
            .and_then(|button| unsafe { button.superview() })
            .map_or(0.0, |view| view.frame().size.height);
        Some(WindowInfo {
            size: (size.width, size.height),
            zoomed: window.isZoomed(),
            full_screen: window.styleMask().contains(NSWindowStyleMask::FullScreen),
            minimised: window.isMiniaturized(),
            visible: window.isVisible(),
            key: window.isKeyWindow(),
            app_active: NSApplication::sharedApplication(mtm).isActive(),
            lights: traffic_lights(&window),
            title_bar_height: title_bar,
            own_appearance: window.appearance().is_some(),
        })
    })
    .flatten()
    .unwrap_or_default()
}

/// Switches the Space, so only for a run by hand.
pub fn toggle_full_screen() {
    on_main_wait(|mtm| first_window(mtm).map(|window| window.toggleFullScreen(None)));
}

pub fn minimise() {
    on_main_wait(|mtm| first_window(mtm).map(|window| window.miniaturize(None)));
}

/// Tells the window's observers that full screen starts or has ended, without switching the
/// Space. The window itself stays as it is; only our own reaction to the notice is tested.
pub fn post_full_screen_notice(entering: bool) {
    on_main_wait(move |mtm| {
        let window = first_window(mtm)?;
        // SAFETY: reading AppKit string constants.
        let name = unsafe {
            if entering {
                objc2_app_kit::NSWindowWillEnterFullScreenNotification
            } else {
                objc2_app_kit::NSWindowDidExitFullScreenNotification
            }
        };
        // SAFETY: a notification with the window as its object, posted on the main thread, as
        // AppKit itself does.
        unsafe {
            objc2_foundation::NSNotificationCenter::defaultCenter()
                .postNotificationName_object(name, Some(&*window));
        }
        Some(())
    });
}

/// Changes the appearance of this app only. `None` follows the system again.
pub fn set_app_appearance(name: Option<&'static str>) {
    on_main_wait(move |mtm| {
        let appearance =
            name.and_then(|name| NSAppearance::appearanceNamed(&NSString::from_str(name)));
        NSApplication::sharedApplication(mtm).setAppearance(appearance.as_deref());
    });
}

/// One item of a menu of the menu bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuLine {
    /// Title of the menu it is in.
    pub menu: String,
    /// Title of the item, or `---` for a separator.
    pub title: String,
    /// Shortcut as the menu shows it, such as `⇧⌘S`. Empty without one.
    pub shortcut: String,
    pub enabled: bool,
    /// `false` for an item that is hidden or only appears while a modifier key is held.
    pub shown: bool,
}

/// Every item of every menu of the menu bar, as AppKit has it now.
pub fn menu_lines() -> Vec<MenuLine> {
    fn walk(menu: &NSMenu, top: bool, out: &mut Vec<MenuLine>) {
        for item in menu.itemArray().iter() {
            // The menus of the bar are walked. A menu inside a menu, such as Services, is one
            // line: what it holds belongs to the system.
            if top {
                if let Some(sub) = item.submenu() {
                    walk(&sub, false, out);
                }
                continue;
            }
            let key = item.keyEquivalent().to_string();
            let mut shortcut = String::new();
            if !key.is_empty() {
                let mask = item.keyEquivalentModifierMask();
                for (flag, sign) in [
                    (NSEventModifierFlags::Function, "fn "),
                    (NSEventModifierFlags::Control, "⌃"),
                    (NSEventModifierFlags::Option, "⌥"),
                    (NSEventModifierFlags::Shift, "⇧"),
                    (NSEventModifierFlags::Command, "⌘"),
                ] {
                    if mask.contains(flag) {
                        shortcut.push_str(sign);
                    }
                }
                shortcut.push_str(&match key.as_str() {
                    "\r" => "↩".to_owned(),
                    "\t" => "⇥".to_owned(),
                    "\u{f709}" => "F6".to_owned(),
                    other => other.to_uppercase(),
                });
            }
            out.push(MenuLine {
                menu: menu.title().to_string(),
                title: if item.isSeparatorItem() {
                    "---".to_owned()
                } else {
                    item.title().to_string()
                },
                shortcut,
                enabled: item.isEnabled(),
                shown: !item.isHidden() && !item.isAlternate(),
            });
        }
    }
    on_main_wait(|mtm| {
        let mut out = Vec::new();
        if let Some(menu) = NSApplication::sharedApplication(mtm).mainMenu() {
            // Let AppKit add its own items, as it does when a menu is opened.
            menu.update();
            walk(&menu, true, &mut out);
        }
        out
    })
    .unwrap_or_default()
}

/// What choosing the item with the mouse does. `false` if there is no such item.
pub fn choose_menu_item(menu_title: &str, item_title: &str) -> bool {
    let (menu_title, item_title) = (menu_title.to_owned(), item_title.to_owned());
    on_main_wait(move |mtm| {
        let menu = NSApplication::sharedApplication(mtm).mainMenu()?;
        let sub = menu.itemArray().iter().find_map(|item| {
            item.submenu()
                .filter(|sub| sub.title().to_string() == menu_title)
        })?;
        let index = sub.indexOfItemWithTitle(&NSString::from_str(&item_title));
        (index >= 0).then(|| sub.performActionForItemAtIndex(index))
    })
    .flatten()
    .is_some()
}

/// Class names of our open file panels.
pub fn panels() -> Vec<String> {
    on_main_wait(|mtm| {
        NSApplication::sharedApplication(mtm)
            .windows()
            .iter()
            .filter(|window| window.isVisible())
            .map(|window| window.class().name().to_string_lossy().into_owned())
            .filter(|name| name.contains("Panel"))
            .collect()
    })
    .unwrap_or_default()
}

pub fn cancel_panels() {
    on_main(|| {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        for window in NSApplication::sharedApplication(mtm).windows().iter() {
            if window.class().name().to_string_lossy().contains("Panel") {
                // SAFETY: NSSavePanel and NSOpenPanel answer to cancel:, and the call is only
                // made if the object says so.
                unsafe {
                    if msg_send![&*window, respondsToSelector: sel!(cancel:)] {
                        let _: () = msg_send![&*window, cancel: std::ptr::null_mut::<AnyObject>()];
                    }
                }
            }
        }
    });
}
