//! Drives the spike from inside its own process. Not for the real program.
//!
//! Every event is built here and posted to our own `NSApplication`; nothing goes through the
//! window server, so no other app can receive it. The general clipboard is swapped for a private
//! one before iced connects to it.
#![allow(unsafe_code)]

use std::mem;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{ClassType, MainThreadMarker, class, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSApplication, NSEvent, NSEventModifierFlags,
    NSEventType, NSMenu, NSPasteboard, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSString};

use crate::platform::{self, NativeWindow, TrafficLights};

/// Runs `work` on the main thread and waits for the answer. Never call it from the main thread.
pub fn on_main_wait<T: Send + 'static>(
    work: impl FnOnce(MainThreadMarker) -> T + Send + 'static,
) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    platform::on_main(move || {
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

type Activate = extern "C-unwind" fn(&AnyObject, Sel, objc2::runtime::Bool);
static REAL_ACTIVATE: std::sync::OnceLock<Activate> = std::sync::OnceLock::new();
static MAY_ACTIVATE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C-unwind" fn activate_if_allowed(this: &AnyObject, sel: Sel, flag: objc2::runtime::Bool) {
    if MAY_ACTIVATE.load(Ordering::SeqCst)
        && let Some(real) = REAL_ACTIVATE.get()
    {
        real(this, sel, flag);
    }
}

/// Makes winit's "activate me" at launch a no-op, so a test window does not take the keyboard.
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

pub fn allow_activation() {
    MAY_ACTIVATE.store(true, Ordering::SeqCst);
}

static REAL_PASTEBOARD: AtomicUsize = AtomicUsize::new(0);
static PRIVATE_NAME: Mutex<String> = Mutex::new(String::new());

extern "C-unwind" fn private_pasteboard(_class: &AnyClass, _sel: Sel) -> *mut AnyObject {
    let name = PRIVATE_NAME.lock().map(|n| n.clone()).unwrap_or_default();
    Retained::autorelease_ptr(NSPasteboard::pasteboardWithName(&NSString::from_str(&name))).cast()
}

/// From now on `NSPasteboard.generalPasteboard` means a private pasteboard, but only in this
/// process. iced and `platform::write_clipboard` run their real code against it.
pub fn use_private_pasteboard(name: &str) {
    if let Ok(mut slot) = PRIVATE_NAME.lock() {
        *slot = name.to_owned();
    }
    let real = NSPasteboard::generalPasteboard();
    REAL_PASTEBOARD.store(Retained::into_raw(real) as usize, Ordering::SeqCst);
    type New = extern "C-unwind" fn(&AnyClass, Sel) -> *mut AnyObject;
    if let Some(method) = NSPasteboard::class().class_method(sel!(generalPasteboard)) {
        // SAFETY: same signature as +generalPasteboard; the result is autoreleased like there.
        unsafe { method.set_implementation(mem::transmute::<New, Imp>(private_pasteboard)) };
    }
}

/// Change counters only, never contents: (real general pasteboard, private one).
pub fn change_counts() -> (isize, isize) {
    let real = REAL_PASTEBOARD.load(Ordering::SeqCst) as *const NSPasteboard;
    // SAFETY: the pointer was leaked on purpose in `use_private_pasteboard`.
    let real = unsafe { real.as_ref() }.map_or(-1, |p| p.changeCount());
    (real, NSPasteboard::generalPasteboard().changeCount())
}

pub fn private_text() -> Option<String> {
    let kind = unsafe { objc2_app_kit::NSPasteboardTypeString };
    NSPasteboard::generalPasteboard()
        .stringForType(kind)
        .map(|s| s.to_string())
}

/// All representations on a named pasteboard, as raw bytes.
pub fn dump_pasteboard(name: &str) -> Vec<(String, Vec<u8>)> {
    let pasteboard = NSPasteboard::pasteboardWithName(&NSString::from_str(name));
    let mut out = Vec::new();
    for kind in pasteboard.types().iter().flat_map(|types| types.iter()) {
        let bytes = pasteboard
            .dataForType(&kind)
            .map(|d| d.to_vec())
            .unwrap_or_default();
        out.push((kind.to_string(), bytes));
    }
    out
}

pub fn write_named(name: &str, text: &str, like_iced: bool) {
    let pasteboard = NSPasteboard::pasteboardWithName(&NSString::from_str(name));
    if like_iced {
        // The calls of clipboard_macos 0.1.1: clearContents, then writeObjects([NSString]).
        pasteboard.clearContents();
        let text = objc2::runtime::ProtocolObject::from_retained(NSString::from_str(text));
        pasteboard.writeObjects(&objc2_foundation::NSArray::from_retained_slice(&[text]));
    } else {
        let _ = platform_write(&pasteboard, text);
    }
}

fn platform_write(pasteboard: &NSPasteboard, text: &str) -> bool {
    platform::testing::write_text(pasteboard, text)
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
}

pub const fn plain(chars: &'static str, code: u16) -> Stroke {
    Stroke {
        chars,
        bare: chars,
        code,
        cmd: false,
        shift: false,
        alt: false,
    }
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
        objc2_foundation::NSProcessInfo::processInfo().systemUptime(),
        window.windowNumber(),
        None,
        &NSString::from_str(chars),
        &NSString::from_str(bare),
        repeat,
        code,
    )
}

/// The events a real key press makes: modifier down, key down, `held` repeats, key up, modifier up.
fn stroke_events(window: &NSWindow, stroke: Stroke, held: usize) -> Vec<Retained<NSEvent>> {
    let f = flags(stroke);
    let none = NSEventModifierFlags::empty();
    let key = |kind, repeat| {
        key_event(
            window,
            kind,
            f,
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
pub fn post_keys(strokes: &'static [Stroke]) {
    on_main_wait(move |mtm| {
        let app = NSApplication::sharedApplication(mtm);
        let Some(window) = first_window(mtm) else {
            return;
        };
        for stroke in strokes {
            for event in stroke_events(&window, *stroke, 0) {
                app.postEvent_atStart(&event, false);
            }
        }
    });
}

/// Handles the strokes and calls `terminate:` right after, without giving the run loop a turn.
/// iced has then received the keys but not yet processed them: the worst case for a draft.
pub fn type_then_terminate(strokes: &'static [Stroke], still_queued: &'static [Stroke]) {
    platform::on_main(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let Some(window) = first_window(mtm) else {
            return;
        };
        for stroke in strokes {
            for event in stroke_events(&window, *stroke, 0) {
                app.sendEvent(&event);
            }
        }
        for stroke in still_queued {
            for event in stroke_events(&window, *stroke, 0) {
                app.postEvent_atStart(&event, false);
            }
        }
        app.terminate(None);
    });
}

pub fn type_then_quit_event(strokes: &'static [Stroke], logout: bool) {
    platform::on_main(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let Some(window) = first_window(mtm) else {
            return;
        };
        for stroke in strokes {
            for event in stroke_events(&window, *stroke, 0) {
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
    // SAFETY: documented NSAppleEventDescriptor calls with valid arguments.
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

/// Text that arrives without a key press: dictation, the character palette, some input methods.
pub fn insert_text(text: &'static str) {
    on_main_wait(move |mtm| {
        let view = first_window(mtm)?.contentView()?;
        let text = NSString::from_str(text);
        let nowhere = objc2_foundation::NSRange::new(isize::MAX as usize, 0);
        // SAFETY: NSTextInputClient method, implemented by winit's view.
        unsafe {
            let _: () = msg_send![&*view, insertText: &*text, replacementRange: nowhere];
        }
        Some(())
    });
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
    platform::on_main(move || {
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
    {
        let app = NSApplication::sharedApplication(mtm);
        let Some(window) = first_window(mtm) else {
            return;
        };
        let point = NSPoint::new(x, window.frame().size.height - y);
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind, point, NSEventModifierFlags::empty(),
            objc2_foundation::NSProcessInfo::processInfo().systemUptime(),
            window.windowNumber(), None, 0, click,
            if kind == NSEventType::LeftMouseDown { 1.0 } else { 0.0 },
        );
        if let Some(event) = event {
            app.postEvent_atStart(&event, false);
        }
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
            let lights = platform::testing::traffic_lights(&window)?;
            worst = worst.max((lights.center_y - center).abs());
        }
        window.setFrame_display(start, true);
        Some(worst)
    })
    .flatten()
    .unwrap_or(f64::NAN)
}

/// Which view AppKit would give a click at this point.
pub fn view_at(x: f64, y: f64) -> String {
    on_main_wait(move |mtm| {
        let window = first_window(mtm)?;
        let point = NSPoint::new(x, window.frame().size.height - y);
        // SAFETY: superview is a plain read on the main thread.
        let frame_view: Retained<NSView> = unsafe { window.contentView()?.superview() }?;
        let hit = frame_view.hitTest(point)?;
        Some(format!(
            "{} canMoveWindow={}",
            hit.class().name().to_string_lossy(),
            hit.mouseDownCanMoveWindow()
        ))
    })
    .flatten()
    .unwrap_or_else(|| "nothing".into())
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
/// made-up event would tie the window to the user's real mouse).
pub fn count_window_calls() {
    let Some(class) = AnyClass::get(c"WinitWindow") else {
        return;
    };
    let class = std::ptr::from_ref(class).cast_mut();
    type Drag = extern "C-unwind" fn(&AnyObject, Sel, &NSEvent);
    type Zoom = extern "C-unwind" fn(&NSWindow, Sel, *mut AnyObject);
    // SAFETY: both have the signature in the type string: void result and one object.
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
        // SAFETY: plain reads on the main thread.
        let title_bar = window
            .standardWindowButton(objc2_app_kit::NSWindowButton::CloseButton)
            .and_then(|button| unsafe { button.superview() })
            .map_or(0.0, |view| view.frame().size.height);
        Some(WindowInfo {
            size: (size.width, size.height),
            zoomed: window.isZoomed(),
            full_screen: window.styleMask().contains(NSWindowStyleMask::FullScreen),
            minimised: window.isMiniaturized(),
            key: window.isKeyWindow(),
            app_active: NSApplication::sharedApplication(mtm).isActive(),
            lights: platform::testing::traffic_lights(&window),
            title_bar_height: title_bar,
            own_appearance: window.appearance().is_some(),
        })
    })
    .flatten()
    .unwrap_or_default()
}

pub fn native_window() -> Option<NativeWindow> {
    on_main_wait(|mtm| {
        let view = first_window(mtm)?.contentView()?;
        let pointer = std::ptr::NonNull::from(&*view).cast();
        let raw = raw_window_handle::RawWindowHandle::AppKit(
            raw_window_handle::AppKitWindowHandle::new(pointer),
        );
        // SAFETY: the view is alive for the whole closure.
        let handle = unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) };
        NativeWindow::from_handle(&handle)
    })
    .flatten()
}

pub fn toggle_full_screen() {
    on_main_wait(|mtm| first_window(mtm).map(|window| window.toggleFullScreen(None)));
}

/// The red button.
pub fn close_window() {
    on_main_wait(|mtm| first_window(mtm).map(|window| window.performClose(None)));
}

pub fn minimise() {
    on_main_wait(|mtm| first_window(mtm).map(|window| window.miniaturize(None)));
}

/// Changes the appearance of this app only. `None` follows the system again.
pub fn set_app_appearance(name: Option<&'static str>) {
    on_main_wait(move |mtm| {
        let appearance =
            name.and_then(|name| NSAppearance::appearanceNamed(&NSString::from_str(name)));
        NSApplication::sharedApplication(mtm).setAppearance(appearance.as_deref());
    });
}

/// "Menu > Item  key  on/off" for every item.
pub fn menu_lines() -> Vec<String> {
    fn walk(menu: &NSMenu, path: &str, out: &mut Vec<String>) {
        for item in menu.itemArray().iter() {
            let title = if item.isSeparatorItem() {
                "---".into()
            } else {
                item.title().to_string()
            };
            if let Some(sub) = item.submenu() {
                walk(&sub, &format!("{path}{} > ", sub.title()), out);
            } else {
                let mask = item.keyEquivalentModifierMask();
                let key = item.keyEquivalent().to_string();
                let mut label = String::new();
                if !key.is_empty() {
                    for (flag, sign) in [
                        (NSEventModifierFlags::Control, "⌃"),
                        (NSEventModifierFlags::Option, "⌥"),
                        (NSEventModifierFlags::Shift, "⇧"),
                        (NSEventModifierFlags::Command, "⌘"),
                    ] {
                        if mask.contains(flag) {
                            label.push_str(sign);
                        }
                    }
                    label.push_str(&key.escape_debug().to_string());
                }
                let action = item
                    .action()
                    .map(|a| a.name().to_string_lossy().into_owned());
                let state = if item.isEnabled() { "" } else { " (off)" };
                out.push(format!(
                    "{path}{title}\t{label}\t{}{state}",
                    action.unwrap_or_default()
                ));
            }
        }
    }
    on_main_wait(|mtm| {
        let mut out = Vec::new();
        if let Some(menu) = NSApplication::sharedApplication(mtm).mainMenu() {
            // Let AppKit add its own items, as it does when a menu is opened.
            menu.update();
            walk(&menu, "", &mut out);
        }
        out
    })
    .unwrap_or_default()
}

/// What choosing the item with the mouse does.
pub fn choose_menu_item(menu_title: &'static str, item_title: &'static str) -> bool {
    on_main_wait(move |mtm| {
        let menu = NSApplication::sharedApplication(mtm).mainMenu()?;
        let sub = menu.itemArray().iter().find_map(|item| {
            item.submenu()
                .filter(|sub| sub.title().to_string() == menu_title)
        })?;
        let index = sub.indexOfItemWithTitle(&NSString::from_str(item_title));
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
            .filter(|w| w.isVisible())
            .map(|w| w.class().name().to_string_lossy().into_owned())
            .filter(|name| name.contains("Panel"))
            .collect()
    })
    .unwrap_or_default()
}

pub fn cancel_panels() {
    platform::on_main(|| {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        for window in NSApplication::sharedApplication(mtm).windows().iter() {
            if window.class().name().to_string_lossy().contains("Panel") {
                // SAFETY: NSSavePanel and NSOpenPanel answer to cancel:.
                unsafe {
                    if msg_send![&*window, respondsToSelector: sel!(cancel:)] {
                        let _: () = msg_send![&*window, cancel: std::ptr::null_mut::<AnyObject>()];
                    }
                }
            }
        }
    });
}

/// Attaches an empty toolbar: the public way to get a taller title bar with centred buttons.
pub fn attach_toolbar(compact: bool) {
    use objc2::MainThreadOnly;
    use objc2_app_kit::{NSToolbar, NSWindowToolbarStyle};
    on_main_wait(move |mtm| {
        let window = first_window(mtm)?;
        let toolbar =
            NSToolbar::initWithIdentifier(NSToolbar::alloc(mtm), &NSString::from_str("u2"));
        window.setToolbar(Some(&toolbar));
        window.setToolbarStyle(if compact {
            NSWindowToolbarStyle::UnifiedCompact
        } else {
            NSWindowToolbarStyle::Unified
        });
        Some(())
    });
}
