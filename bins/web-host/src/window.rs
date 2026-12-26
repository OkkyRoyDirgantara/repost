//! The window, and WebKit in it.
//!
//! The order counts: AppKit does not survive the lock before it has met the window server, and
//! WebKit writes a file when it prepares the rules against the network. Both happen before the
//! lock, with nothing from outside. Only then the first byte is read.

use std::cell::{Cell, OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Duration;

use api_lock::Gate;
use api_script_proto::handshake::{EXIT_REFUSED, Refused};
use api_script_proto::page::{self as wire, Page, Place};
use api_script_proto::{Frame, Kind, read_frame, write_frame};
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSApplication, NSApplicationActivationPolicy, NSAutoresizingMaskOptions, NSBackingStoreType,
    NSBox, NSBoxType, NSColor, NSEvent, NSFont, NSLineBreakMode, NSMenu, NSTextField,
    NSUserInterfaceItemIdentification, NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    NSData, NSDictionary, NSError, NSHTTPURLResponse, NSNotification, NSObject, NSPoint, NSRect,
    NSSize, NSString, NSTemporaryDirectory, NSURL, NSURLRequest, ns_string,
};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationDelegate, WKURLSchemeHandler, WKURLSchemeTask, WKUserScript,
    WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};

use crate::{lock, menu, page};

const SIZE: NSSize = NSSize::new(900.0, 640.0);
const LEAST: NSSize = NSSize::new(360.0, 240.0);
/// Larger than every screen.
const MOST_SIDE: f64 = 20_000.0;
/// The line above the page.
const NOTE: f64 = 32.0;
/// A page that does not answer for this long is busy with a script that may never end.
const SIGN_OF_LIFE: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Shown {
    html: Vec<u8>,
    charset: Option<String>,
    scripts: bool,
}

pub struct Ivars {
    shown: RefCell<Shown>,
    /// The next navigation is the one that this program asked for.
    is_loading: Cell<bool>,
    refused: Cell<u32>,
    /// Waits for the word of the page before it.
    next: RefCell<Option<(Page, Vec<u8>)>>,
    /// How many pages came, to know which one a late answer belongs to.
    count: Cell<u32>,
    rules: OnceCell<Retained<WKContentRuleList>>,
    parts: OnceCell<Parts>,
}

pub struct Parts {
    pub window: Retained<NSWindow>,
    content: Retained<NSView>,
    note: Retained<NSTextField>,
    /// Every page gets a new one, so nothing of a page can stay for the next one.
    view: RefCell<Option<Retained<View>>>,
}

impl Parts {
    pub fn view(&self) -> Option<Retained<View>> {
        self.view.borrow().clone()
    }

    /// Whether this is the page that is shown now, and not one that was just taken away.
    fn has(&self, view: &WKWebView) -> bool {
        let now = self.view.borrow();
        now.as_deref().is_some_and(|now| {
            let now: &WKWebView = now;
            std::ptr::eq(now, view)
        })
    }
}

thread_local! {
    static HOST: OnceCell<Retained<Host>> = const { OnceCell::new() };
}

define_class!(
    /// The page itself, without the entries of the menu that would leave it: a search in the
    /// browser, a dictionary, a download.
    // SAFETY: WKWebView can have subclasses, and this one has no Drop.
    #[unsafe(super(WKWebView))]
    #[thread_kind = MainThreadOnly]
    pub struct View;

    impl View {
        // SAFETY: the method has the type of the one of NSView.
        #[unsafe(method(willOpenMenu:withEvent:))]
        fn will_open_menu(&self, menu: &NSMenu, _event: &NSEvent) {
            for item in menu.itemArray().iter() {
                let is_copy = item
                    .identifier()
                    .is_some_and(|id| id.to_string() == "WKMenuItemIdentifierCopy");
                if !is_copy {
                    menu.removeItem(&item);
                }
            }
        }
    }
);

define_class!(
    // SAFETY: NSObject has no requirements for subclasses, and this one has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    pub struct Host;

    unsafe impl NSObjectProtocol for Host {}

    // SAFETY: the methods have the types of the protocol.
    unsafe impl WKURLSchemeHandler for Host {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start(&self, view: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            self.answer(view, task);
        }

        /// Every answer is complete before the call returns.
        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop(&self, _view: &WKWebView, _task: &ProtocolObject<dyn WKURLSchemeTask>) {}
    }

    // SAFETY: as above.
    unsafe impl WKNavigationDelegate for Host {
        /// Nothing leads out of the page: no link, no form, no script, no frame.
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            view: &WKWebView,
            action: &WKNavigationAction,
            answer: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            // SAFETY: plain questions on the main thread.
            let address = unsafe { action.request().URL() }
                .and_then(|url| url.absoluteString())
                .map(|address| address.to_string());
            let is_ours = address.as_deref() == Some(page::ADDRESS);
            let allowed = is_ours && self.is_shown(view) && self.ivars().is_loading.take();
            if !allowed {
                self.ivars().refused.set(self.ivars().refused.get() + 1);
            }
            answer.call((if allowed {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn stopped(&self, view: &WKWebView) {
            if let Some(parts) = self.ivars().parts.get().filter(|parts| parts.has(view)) {
                parts
                    .note
                    .setStringValue(ns_string!("This page stopped working"));
            }
        }
    }

    // SAFETY: as above.
    unsafe impl NSWindowDelegate for Host {
        #[unsafe(method(windowWillClose:))]
        fn will_close(&self, _notification: &NSNotification) {
            send(Kind::WindowClosed, &[]);
            std::process::exit(0);
        }
    }
);

impl Host {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            shown: RefCell::default(),
            is_loading: Cell::new(false),
            refused: Cell::new(0),
            next: RefCell::default(),
            count: Cell::new(0),
            rules: OnceCell::new(),
            parts: OnceCell::new(),
        });
        // SAFETY: the usual start of an NSObject.
        unsafe { msg_send![super(this), init] }
    }

    #[cfg(feature = "probes")]
    pub fn parts(&self) -> Option<&Parts> {
        self.ivars().parts.get()
    }

    #[cfg(feature = "probes")]
    pub fn refused(&self) -> u32 {
        self.ivars().refused.get()
    }

    fn is_shown(&self, view: &WKWebView) -> bool {
        self.ivars()
            .parts
            .get()
            .is_some_and(|parts| parts.has(view))
    }

    /// Gives the page to WebKit, with the policy as a header.
    fn answer(&self, view: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
        let shown = self.ivars().shown.borrow();
        // SAFETY: the task is alive during the call, and its methods come in the order that
        // WebKit asks for: a response, the data, the end.
        unsafe {
            let address = task.request().URL();
            let is_page = address
                .as_ref()
                .and_then(|url| url.absoluteString())
                .is_some_and(|text| text.to_string() == page::ADDRESS)
                && self.is_shown(view);
            let (true, Some(address)) = (is_page, address) else {
                let error = NSError::new(404, ns_string!("web-host"));
                task.didFailWithError(&error);
                return;
            };
            let fields = [
                ("Content-Type", page::content_type(shown.charset.as_deref())),
                ("Content-Security-Policy", page::policy(shown.scripts)),
                ("Referrer-Policy", "no-referrer".to_owned()),
                ("X-DNS-Prefetch-Control", "off".to_owned()),
                ("Cache-Control", "no-store".to_owned()),
            ]
            .map(|(name, value)| (NSString::from_str(name), NSString::from_str(&value)));
            let headers = NSDictionary::from_slices(
                &fields.each_ref().map(|field| &*field.0),
                &fields.each_ref().map(|field| &*field.1),
            );
            let response = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
                NSHTTPURLResponse::alloc(),
                &address,
                200,
                Some(ns_string!("HTTP/1.1")),
                Some(&headers),
            );
            let Some(response) = response else {
                task.didFailWithError(&NSError::new(500, ns_string!("web-host")));
                return;
            };
            task.didReceiveResponse(&response);
            task.didReceiveData(&NSData::with_bytes(&shown.html));
            task.didFinish();
        }
    }

    /// Makes the window, with nothing in it yet.
    fn build(&self, mtm: MainThreadMarker) -> Parts {
        let whole = NSRect::new(NSPoint::new(0.0, 0.0), SIZE);
        // SAFETY: plain calls of AppKit on the main thread. The delegate lives as long as the
        // process.
        unsafe {
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                whole,
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            );
            window.setReleasedWhenClosed(false);
            window.setContentMinSize(LEAST);
            window.setDelegate(Some(ProtocolObject::from_ref(self)));

            let note = NSTextField::labelWithString(ns_string!(""), mtm);
            note.setFont(Some(&NSFont::systemFontOfSize(12.0)));
            note.setTextColor(Some(&NSColor::secondaryLabelColor()));
            note.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            note.setFrame(NSRect::new(
                NSPoint::new(12.0, SIZE.height - NOTE + 8.0),
                NSSize::new(SIZE.width - 24.0, 16.0),
            ));
            note.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewMinYMargin,
            );

            let content = NSView::initWithFrame(NSView::alloc(mtm), whole);
            content.addSubview(&note);
            // Tells the words of this program from those of the page.
            let edge = NSBox::new(mtm);
            edge.setBoxType(NSBoxType::Separator);
            edge.setFrame(NSRect::new(
                NSPoint::new(0.0, SIZE.height - NOTE),
                NSSize::new(SIZE.width, 1.0),
            ));
            edge.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewMinYMargin,
            );
            content.addSubview(&edge);
            window.setContentView(Some(&content));
            window.center();
            Parts {
                window,
                content,
                note,
                view: RefCell::default(),
            }
        }
    }

    /// A page without anything in it, with every rule in place.
    fn new_view(&self, mtm: MainThreadMarker, page: &Page, size: NSSize) -> Retained<View> {
        // SAFETY: plain calls of WebKit on the main thread. The delegates live as long as the
        // process.
        unsafe {
            let configuration = WKWebViewConfiguration::new(mtm);
            // Nothing is kept: no cookies, no storage, no cache.
            configuration.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            configuration.setURLSchemeHandler_forURLScheme(
                Some(ProtocolObject::from_ref(self)),
                &NSString::from_str(page::SCHEME),
            );
            configuration.setAllowsAirPlayForMediaPlayback(false);
            configuration
                .preferences()
                .setJavaScriptCanOpenWindowsAutomatically(false);
            let preferences = configuration.defaultWebpagePreferences();
            preferences.setAllowsContentJavaScript(page.scripts);
            // Without WebRTC, WebGL and the fast engine for JavaScript, and with less to attack.
            preferences.setLockdownModeEnabled(true);

            let content = configuration.userContentController();
            if let Some(rules) = self.ivars().rules.get() {
                content.addContentRuleList(rules);
            }
            let add = |source: &str, only_main: bool| {
                content.addUserScript(
                    &WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                        WKUserScript::alloc(mtm),
                        &NSString::from_str(source),
                        WKUserScriptInjectionTime::AtDocumentStart,
                        only_main,
                    ),
                );
            };
            add(page::WITHOUT_CONNECTIONS, false);
            if page.scripts
                && let Some(source) = page.data.as_deref().and_then(page::get_data)
            {
                add(&source, true);
            }

            let below = NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(size.width, (size.height - NOTE).max(0.0)),
            );
            let view: Retained<View> =
                msg_send![View::alloc(mtm), initWithFrame: below, configuration: &*configuration];
            view.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(self)));
            view.setAllowsLinkPreview(false);
            view.setAllowsMagnification(true);
            view
        }
    }

    /// Shows the page as soon as the one before it has given a sign of life.
    fn show_next(&self, mtm: MainThreadMarker, page: Page, html: Vec<u8>) {
        let Some(view) = self.ivars().parts.get().and_then(Parts::view) else {
            return self.show(mtm, page, html);
        };
        let number = self.ivars().count.get().wrapping_add(1);
        self.ivars().count.set(number);
        *self.ivars().next.borrow_mut() = Some((page, html));
        let take = move |host: &Self| {
            let is_mine = host.ivars().count.get() == number;
            is_mine.then(|| host.ivars().next.take()).flatten()
        };
        // An error is a sign of life too: the page has stopped.
        let answered = RcBlock::new(move |_: *mut AnyObject, _: *mut NSError| {
            with_host(|host, mtm| {
                if let Some((page, html)) = take(host) {
                    host.show(mtm, page, html);
                }
            });
        });
        // SAFETY: called on the main thread, and WebKit keeps the block.
        unsafe { view.evaluateJavaScript_completionHandler(ns_string!("1"), Some(&answered)) };
        let time = DispatchTime::try_from(SIGN_OF_LIFE).unwrap_or(DispatchTime::NOW);
        let _ = DispatchQueue::main().after(time, move || {
            with_host(|host, _| {
                if let (Some(_), Some(parts)) = (take(host), host.ivars().parts.get()) {
                    let frame = parts.window.frame();
                    let place = Place {
                        x: frame.origin.x,
                        y: frame.origin.y,
                        width: frame.size.width,
                        height: frame.size.height,
                    };
                    let place = serde_json::to_vec(&place).unwrap_or_default();
                    send(Kind::PageStuck, &place);
                }
            });
        });
    }

    fn show(&self, mtm: MainThreadMarker, page: Page, html: Vec<u8>) {
        let is_new = self.ivars().parts.get().is_none();
        let parts = self.ivars().parts.get_or_init(|| self.build(mtm));
        parts
            .window
            .setTitle(&NSString::from_str(&page::title(&page)));
        parts
            .note
            .setStringValue(&NSString::from_str(&page::note(&page, &html)));
        let view = self.new_view(mtm, &page, parts.content.frame().size);
        *self.ivars().shown.borrow_mut() = Shown {
            html,
            charset: page.charset,
            scripts: page.scripts,
        };
        self.ivars().is_loading.set(true);
        let old = parts.view.replace(Some(view.clone()));
        // SAFETY: plain calls on the main thread.
        unsafe {
            let name = if page.dark {
                NSAppearanceNameDarkAqua
            } else {
                NSAppearanceNameAqua
            };
            parts
                .window
                .setAppearance(NSAppearance::appearanceNamed(name).as_deref());
            if let Some(old) = old {
                old.setNavigationDelegate(None);
                old.removeFromSuperview();
            }
            parts.content.addSubview(&view);
            parts.window.makeFirstResponder(Some(&view));
            if let Some(address) = NSURL::URLWithString(&NSString::from_str(page::ADDRESS)) {
                view.loadRequest(&NSURLRequest::requestWithURL(&address));
            }
        }
        match page.place {
            _ if !is_new => {}
            None => self.to_front(mtm),
            Some(place) => {
                let frame = NSRect::new(
                    NSPoint::new(place.x, place.y),
                    NSSize::new(
                        place.width.clamp(LEAST.width, MOST_SIDE),
                        place.height.clamp(LEAST.height, MOST_SIDE),
                    ),
                );
                // Never where the user cannot reach it.
                let screen = parts.window.screen();
                let frame = parts
                    .window
                    .constrainFrameRect_toScreen(frame, screen.as_deref());
                parts.window.setFrame_display(frame, false);
                if !cfg!(feature = "probes") {
                    parts.window.orderFrontRegardless();
                }
            }
        }
        send(Kind::PageShown, &[]);
    }

    fn to_front(&self, mtm: MainThreadMarker) {
        // The tests look at the page in a window that nobody sees.
        if cfg!(feature = "probes") {
            return;
        }
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        if parts.window.isMiniaturized() {
            parts.window.deminiaturize(None);
        }
        // The user pressed a button in another program, the application, so macOS would not
        // bring this one forward by itself.
        parts.window.makeKeyAndOrderFront(None);
        parts.window.orderFrontRegardless();
        #[allow(deprecated)]
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    }
}

/// Runs until the window is closed or the application ends.
pub fn run() {
    let gate = Gate::open().unwrap_or_else(|reason| refuse(reason));
    let Some(mtm) = MainThreadMarker::new() else {
        refuse("not the main thread".into());
    };
    let app = NSApplication::sharedApplication(mtm);
    // A window of the application, and no program of its own in the Dock.
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.setMainMenu(Some(&menu::bar(mtm)));
    let host = Host::new(mtm);
    HOST.with(|slot| {
        let _ = slot.set(host);
    });
    prepare_rules(mtm, gate);
    app.run();
}

pub fn with_host(work: impl FnOnce(&Host, MainThreadMarker)) {
    HOST.with(|host| {
        if let (Some(host), Some(mtm)) = (host.get(), MainThreadMarker::new()) {
            // AppKit empties its own pool only after an event. Without one here, a page that was
            // taken away would stay, with a script that may never end.
            autoreleasepool(|_| work(host, mtm));
        }
    });
}

/// WebKit turns the rules into a file and keeps it open. The file is removed again at once.
fn prepare_rules(mtm: MainThreadMarker, gate: Gate) {
    let folder = PathBuf::from(NSTemporaryDirectory().to_string())
        .join(format!("web-host-{}", std::process::id()));
    if let Err(error) = std::fs::create_dir_all(&folder) {
        refuse(format!("the rules for the network: {error}"));
    }
    let gate = Cell::new(Some(gate));
    let place = folder.clone();
    let done = RcBlock::new(move |rules: *mut WKContentRuleList, _error: *mut NSError| {
        let _ = std::fs::remove_dir_all(&place);
        // SAFETY: WebKit gives a valid list or null.
        let Some(rules) = (unsafe { Retained::retain(rules) }) else {
            refuse("the rules for the network could not be prepared".into());
        };
        with_host(|host, _| {
            let _ = host.ivars().rules.set(rules);
        });
        if let Some(gate) = gate.take() {
            lock_and_read(gate);
        }
    });
    // SAFETY: called on the main thread, and WebKit keeps the block.
    unsafe {
        let store = WKContentRuleListStore::storeWithURL(Some(&url_of(&folder)), mtm);
        let Some(store) = store else {
            let _ = std::fs::remove_dir_all(&folder);
            refuse("the rules for the network have no place".into());
        };
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(ns_string!("block-all")),
            Some(&NSString::from_str(page::BLOCK_ALL)),
            Some(&done),
        );
    }
}

fn url_of(folder: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&folder.to_string_lossy()))
}

/// From here on this process can do almost nothing, and only now it reads from outside.
fn lock_and_read(gate: Gate) {
    match gate.lock(&lock::RULES, &mut std::io::stdin().lock()) {
        Ok(locked) => match serde_json::to_vec(&locked) {
            Ok(answer) => send(Kind::Locked, &answer),
            Err(error) => refuse(error.to_string()),
        },
        Err(reason) => refuse(reason),
    }
    let reader = std::thread::Builder::new().name("input".into()).spawn(|| {
        let code = read_all();
        std::process::exit(code);
    });
    if reader.is_err() {
        std::process::exit(70);
    }
}

/// Reads what the application sends, until it ends. The exit code.
fn read_all() -> i32 {
    let mut input = std::io::stdin().lock();
    let mut html = Vec::new();
    while let Ok(Frame { kind, payload }) = read_frame(&mut input, |_| wire::MOST_FRAME) {
        match kind {
            Kind::BodyChunk if html.len() + payload.len() <= wire::MOST_HTML => {
                html.extend_from_slice(&payload);
            }
            Kind::ShowPage => {
                let Ok(page) = serde_json::from_slice::<Page>(&payload) else {
                    return 64;
                };
                let html = std::mem::take(&mut html);
                DispatchQueue::main()
                    .exec_async(move || with_host(|host, mtm| host.show_next(mtm, page, html)));
            }
            Kind::ShowWindow => {
                DispatchQueue::main().exec_async(|| with_host(Host::to_front));
            }
            #[cfg(feature = "probes")]
            Kind::Probe => {
                DispatchQueue::main().exec_async(|| with_host(|host, _| crate::probe::look(host)));
            }
            _ => return 64,
        }
    }
    0
}

fn refuse(reason: String) -> ! {
    if let Ok(answer) = serde_json::to_vec(&Refused { reason }) {
        send(Kind::Refused, &answer);
    }
    std::process::exit(EXIT_REFUSED);
}

/// A closed pipe is no error: the application has ended, and so does this program.
pub fn send(kind: Kind, payload: &[u8]) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = write_frame(&mut out, kind, payload);
    let _ = out.flush();
}
