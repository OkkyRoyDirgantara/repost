//! AppKit glue. The only place with `unsafe` in the main program.
//!
//! Rules kept in this file:
//! - Every function that touches AppKit gets a `MainThreadMarker` first, or hops to the main thread.
//! - Nothing calls `terminate:` or `replyToApplicationShouldTerminate:` directly from iced's
//!   `update`: winit panics when an event arrives while its handler is still running.
//! - winit's delegate object is never replaced (winit panics). Methods are only *added* to its class.

use std::cell::{Cell, RefCell};
use std::ffi::CStr;
use std::mem;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{ClassType, MainThreadMarker, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationTerminateReply, NSEvent, NSEventModifierFlags, NSEventType,
    NSPasteboard, NSPasteboardTypeString, NSView, NSViewFrameDidChangeNotification, NSWindow,
    NSWindowButton, NSWindowDidChangeBackingPropertiesNotification,
    NSWindowDidExitFullScreenNotification, NSWindowDidResizeNotification, NSWindowStyleMask,
    NSWindowWillEnterFullScreenNotification, NSWindowWillExitFullScreenNotification,
};
use objc2_core_foundation::{CFRunLoop, kCFRunLoopCommonModes};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSPoint, NSString, NSUserDefaults, ns_string,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::{DoubleClickAction, PlatformError, TrafficLights};

#[cfg(feature = "testkit")]
pub mod testkit;

/// A window by number. It can cross threads, and a closed window is simply not found any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NativeWindow(isize);

impl NativeWindow {
    /// Only works on the main thread, which is where iced's `window::run` calls it.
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

pub fn is_main_thread() -> bool {
    MainThreadMarker::new().is_some()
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
/// The app is ending on its own and no longer handles messages, see [`exit_started`].
static EXITING: AtomicBool = AtomicBool::new(false);

/// What macOS is told when it asks whether the app may end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuitReply {
    /// Go on, nothing is left to save.
    Now,
    /// Wait for [`answer_quit`]. With `ask`, the handler has to be told; without, it already
    /// knows from an earlier request that is still open.
    Later { ask: bool },
}

/// `exiting`: the app has started to end by itself. `hooked`: a handler is installed.
/// `pending`: an earlier request still waits for its answer.
const fn quit_reply(exiting: bool, hooked: bool, pending: bool) -> QuitReply {
    if exiting || !hooked {
        QuitReply::Now
    } else {
        QuitReply::Later { ask: !pending }
    }
}

extern "C-unwind" fn should_terminate(
    _this: &AnyObject,
    _sel: Sel,
    _app: *mut AnyObject,
) -> NSApplicationTerminateReply {
    let handler = QUIT_HANDLER.get();
    // Nobody would answer once the app is ending by itself: its drafts are on disk, and its
    // event loop stops handling messages.
    let exiting = EXITING.load(Ordering::SeqCst);
    let pending = !exiting && handler.is_some() && QUIT_PENDING.swap(true, Ordering::SeqCst);
    match quit_reply(exiting, handler.is_some(), pending) {
        QuitReply::Now => NSApplicationTerminateReply::TerminateNow,
        QuitReply::Later { ask } => {
            // A second request while the first is still open must not run the handler twice.
            if ask && let Some(handler) = handler {
                handler();
            }
            NSApplicationTerminateReply::TerminateLater
        }
    }
}

type Terminate = extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject);
static REAL_TERMINATE: OnceLock<Terminate> = OnceLock::new();

/// A quit that is asked for while an earlier one still waits for its answer is left out: the
/// answer to the first one ends the app. AppKit itself does not ask the delegate again. It
/// takes the second request as impatience and ends the process at once, before the drafts are
/// on disk (macOS 27).
extern "C-unwind" fn terminate_once(app: &AnyObject, sel: Sel, sender: *mut AnyObject) {
    if QUIT_PENDING.load(Ordering::SeqCst) {
        return;
    }
    if let Some(real) = REAL_TERMINATE.get() {
        real(app, sel, sender);
    }
}

/// Catches every way macOS ends the app: Dock, logout, shutdown, and `terminate:` in general.
///
/// winit's delegate has no `applicationShouldTerminate:`, so AppKit would end the process without
/// a word. `handler` runs on the main thread and must lead to exactly one [`answer_quit`]; it
/// should only send a message.
/// Call once, after the event loop exists (iced: in the `boot` closure).
pub fn install_quit_hook(handler: impl Fn() + Send + Sync + 'static) -> Result<(), PlatformError> {
    let mtm = MainThreadMarker::new().ok_or(PlatformError::NotMainThread)?;
    let class = AnyClass::get(c"WinitApplicationDelegate")
        .ok_or(PlatformError::WinitChanged("WinitApplicationDelegate"))?;
    if QUIT_HANDLER.get().is_some() {
        return Err(PlatformError::AlreadyInstalled);
    }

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
    let Some(terminate) = NSApplication::class().instance_method(sel!(terminate:)) else {
        return Err(PlatformError::WinitChanged("terminate:"));
    };
    // SAFETY: the replacement and the stored original have the signature of the method: no
    // result, self, selector, one object. Nothing can call it in between, because this is the
    // main thread.
    unsafe {
        let real = terminate.set_implementation(mem::transmute::<Terminate, Imp>(terminate_once));
        let _ = REAL_TERMINATE.set(mem::transmute::<Imp, Terminate>(real));
    }
    // Only now: without a handler the new method lets every quit through, as before.
    let _ = QUIT_HANDLER.set(Box::new(handler));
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
/// destructors do not run, so everything must be on disk before. Without a waiting quit nothing
/// happens. Safe to call from any thread and from `update`.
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

/// The app ends by itself now: the drafts are on disk and iced's event loop is about to stop.
/// Call it together with `iced::exit()`.
///
/// A quit from macOS (Dock, logout) can cross our own. Its question would then sit in a queue
/// that nobody reads any more, macOS would wait for the answer for ever, and the app would
/// hang half closed and hold up a logout. So a question that is already open gets its yes
/// here, and a later one is answered yes at once.
pub fn exit_started() {
    EXITING.store(true, Ordering::SeqCst);
    answer_quit(true);
}

// ---------------------------------------------------------------- menu

/// Whether the event that chose a menu item is an automatic key repeat. AppKit runs the item
/// again for each of them, which would send a request several times.
pub fn current_event_is_key_repeat() -> bool {
    MainThreadMarker::new()
        .and_then(|mtm| NSApplication::sharedApplication(mtm).currentEvent())
        .is_some_and(|event| event.r#type() == NSEventType::KeyDown && event.isARepeat())
}

/// Takes the shortcut away from the item with this title. muda 0.22.3 cannot: it leaves the old
/// keys when it is told that there are none. Says whether the item was found.
pub fn clear_menu_shortcut(title: &str) -> bool {
    let Some(bar) =
        MainThreadMarker::new().and_then(|mtm| NSApplication::sharedApplication(mtm).mainMenu())
    else {
        return false;
    };
    let mut found = false;
    for menu in bar.itemArray().iter().filter_map(|item| item.submenu()) {
        for item in menu.itemArray().iter() {
            if item.title().to_string() == title {
                item.setKeyEquivalent(&NSString::new());
                item.setKeyEquivalentModifierMask(NSEventModifierFlags::empty());
                found = true;
            }
        }
    }
    found
}

// ---------------------------------------------------------------- header as title bar

extern "C-unwind" fn no(_this: &AnyObject, _sel: Sel) -> Bool {
    Bool::NO
}

static HEADER_OWNS_MOUSE: AtomicBool = AtomicBool::new(false);

/// Makes AppKit leave the content under the hidden title bar alone. winit's view is not opaque, so
/// AppKit treats its top 32 points as background to drag the window by. Measured: in a window that
/// is not active, iced gets no mouse events there at all, so buttons in the header are dead.
/// Dragging from the empty header works through [`drag_window`].
/// Call after the first window has opened: winit registers its view class only then.
pub fn let_header_own_the_mouse() -> Result<(), PlatformError> {
    MainThreadMarker::new().ok_or(PlatformError::NotMainThread)?;
    if HEADER_OWNS_MOUSE.load(Ordering::SeqCst) {
        return Ok(());
    }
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
        HEADER_OWNS_MOUSE.store(true, Ordering::SeqCst);
        Ok(())
    } else {
        Err(PlatformError::WinitChanged("a free mouseDownCanMoveWindow"))
    }
}

/// What the user chose under System Settings for a double click on a title bar.
pub fn double_click_action() -> DoubleClickAction {
    let choice = NSUserDefaults::standardUserDefaults()
        .stringForKey(ns_string!("AppleActionOnDoubleClick"))
        .map(|choice| choice.to_string());
    DoubleClickAction::from_setting(choice.as_deref())
}

/// Does what the user chose under System Settings for a double click on a title bar.
///
/// The work is done one step later on the main thread. Zooming sends resize events at once; from
/// inside iced's `update` they would reach winit while its handler is still running.
pub fn title_bar_double_click(window: NativeWindow) {
    on_main(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let Some(window) = window.find(mtm) else {
            return;
        };
        if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
            return;
        }
        match double_click_action() {
            DoubleClickAction::Nothing => {}
            DoubleClickAction::Minimize => window.performMiniaturize(None),
            DoubleClickAction::Zoom => window.performZoom(None),
        }
    });
}

/// Starts moving the window with the mouse. Use this instead of `iced::window::drag`: iced acts at
/// the end of the turn, and after a quick tap the current event is then already the release.
/// AppKit expects the press. Call it from `update`, on the main thread.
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
    let target = window.find(mtm).ok_or(PlatformError::WindowGone)?;
    let on_full_screen = Rc::new(on_full_screen);
    let lights = Rc::new(Lights {
        window,
        header_height,
        left,
        watched: RefCell::new(None),
    });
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
        let lights = lights.clone();
        let block = RcBlock::new(move |_: NonNull<NSNotification>| {
            if let Some(on) = full_screen {
                on_full_screen(on);
            }
            lights.place();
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
    lights.place();
    Ok(())
}

type Observer = Retained<ProtocolObject<dyn NSObjectProtocol>>;

/// The place of the buttons of one window, and what is needed to put them back there.
struct Lights {
    window: NativeWindow,
    header_height: f64,
    left: f64,
    /// The view of the title bar whose frame is watched, and the observer on it.
    watched: RefCell<Option<(Retained<NSView>, Observer)>>,
}

impl Lights {
    fn place(self: &Rc<Self>) -> Option<()> {
        let window = self.window.find(MainThreadMarker::new()?)?;
        if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
            return None;
        }
        let container = title_bar_container(&window)?;
        #[cfg(feature = "testkit")]
        testkit::LIGHT_PLACEMENTS.fetch_add(1, Ordering::SeqCst);
        place_traffic_lights(&window, &container, self.header_height, self.left)?;
        self.watch(container);
        Some(())
    }

    /// AppKit also lays the title bar out again when nothing was resized, for one when the look
    /// changes between light and dark. It then gives the title bar its own height back and the
    /// buttons sit too high. That change of the frame is the sign to place them again.
    fn watch(self: &Rc<Self>, container: Retained<NSView>) {
        let Ok(mut watched) = self.watched.try_borrow_mut() else {
            return;
        };
        if let Some((view, _)) = watched.as_ref()
            && Retained::as_ptr(view) == Retained::as_ptr(&container)
        {
            return;
        }
        let center = NSNotificationCenter::defaultCenter();
        if let Some((_, old)) = watched.take() {
            // SAFETY: `old` is the observer the center itself handed out for the view before.
            unsafe { center.removeObserver(old.as_ref()) };
        }
        container.setPostsFrameChangedNotifications(true);
        let lights = Rc::downgrade(self);
        let block = RcBlock::new(move |_: NonNull<NSNotification>| {
            if let Some(lights) = lights.upgrade() {
                // Placing sets the frame once more and so comes back here one time; then the
                // frame is already right and nothing is set, so this ends.
                lights.place();
            }
        });
        // SAFETY: reading an AppKit string constant. A view posts this on the main thread, and
        // without a queue the block runs right there, so the non-`Send` captures never leave it.
        let observer = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(NSViewFrameDidChangeNotification),
                Some(&*container),
                None,
                &block,
            )
        };
        *watched = Some((container, observer));
    }
}

/// The view that holds the title bar with the three buttons.
fn title_bar_container(window: &NSWindow) -> Option<Retained<NSView>> {
    let close = window.standardWindowButton(NSWindowButton::CloseButton)?;
    // SAFETY: plain view hierarchy reads on the main thread.
    unsafe { close.superview()?.superview() }
}

fn place_traffic_lights(
    window: &NSWindow,
    container: &NSView,
    header_height: f64,
    left: f64,
) -> Option<()> {
    let buttons = [
        window.standardWindowButton(NSWindowButton::CloseButton)?,
        window.standardWindowButton(NSWindowButton::MiniaturizeButton)?,
        window.standardWindowButton(NSWindowButton::ZoomButton)?,
    ];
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
#[cfg_attr(not(feature = "testkit"), allow(dead_code))]
fn traffic_lights(window: &NSWindow) -> Option<TrafficLights> {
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

/// Brings the window to the front, also when it is in the Dock or the app is hidden. For the
/// first copy of the app when a second one was started.
///
/// Callable from any thread. The work is done one step later on the main thread, because
/// activation sends window events at once (see [`title_bar_double_click`]).
pub fn bring_to_front(window: NativeWindow) {
    on_main(move || {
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
        #[allow(deprecated)]
        // `activate` alone is only a request and is ignored from the background.
        app.activateIgnoringOtherApps(true);
    });
}

// ---------------------------------------------------------------- clipboard

/// Writes plain text to the general clipboard without going through iced.
/// Only needed if iced's own path turns out to damage text.
pub fn write_clipboard(text: &str) -> Result<(), PlatformError> {
    MainThreadMarker::new().ok_or(PlatformError::NotMainThread)?;
    write_text(&NSPasteboard::generalPasteboard(), text);
    Ok(())
}

fn write_text(pasteboard: &NSPasteboard, text: &str) -> bool {
    pasteboard.clearContents();
    // SAFETY: reading an AppKit string constant.
    let kind = unsafe { NSPasteboardTypeString };
    pasteboard.setString_forType(&NSString::from_str(text), kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_waits_for_the_flush_unless_the_app_is_already_ending() {
        // Without the hook everything is as winit has it: the app ends at once.
        assert_eq!(quit_reply(false, false, false), QuitReply::Now);
        // With the hook macOS waits, and the handler hears of it once.
        assert_eq!(
            quit_reply(false, true, false),
            QuitReply::Later { ask: true }
        );
        assert_eq!(
            quit_reply(false, true, true),
            QuitReply::Later { ask: false }
        );
        // Once the app ends by itself nobody is left to answer, so macOS must not wait.
        for hooked in [false, true] {
            for pending in [false, true] {
                assert_eq!(quit_reply(true, hooked, pending), QuitReply::Now);
            }
        }
    }
}
