//! U6: a window process that shows HTML of a stranger. It reads the page from stdin, shows it with
//! the layers that were asked for, clicks everything, and prints what it saw as one line of JSON.
mod lock;

use std::cell::RefCell;
use std::io::Read;
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, Message, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSBitmapImageFileType,
    NSBitmapImageRep, NSImage, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{
    NSData, NSDictionary, NSError, NSHTTPURLResponse, NSObject, NSPoint, NSRect, NSSize, NSString,
    NSTimer, NSURL, NSURLRequest,
};
use objc2_web_kit::*;

const SCHEME: &str = "u6-page";

#[derive(Clone, Default)]
struct Options {
    js: bool,
    csp: bool,
    rules: bool,
    refuse: bool,
    no_rtc: bool,
    lockdown: bool,
    show: bool,
    seconds: f64,
    folder: String,
    png: Option<PathBuf>,
    server: String,
    canary: String,
}

#[derive(Default)]
struct Seen {
    refused: Vec<String>,
    windows: Vec<String>,
    served: Vec<String>,
    messages: Vec<String>,
    crashed: usize,
}

struct Ivars {
    page: std::cell::OnceCell<Vec<u8>>,
    options: Options,
    seen: RefCell<Seen>,
    keep: RefCell<Vec<Retained<AnyObject>>>,
}

define_class!(
    // SAFETY: NSObject has no requirements for subclasses, and this has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct Delegate;

    // SAFETY: the methods have the types of the protocols.
    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl WKURLSchemeHandler for Delegate {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start(&self, _view: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            let options = &self.ivars().options;
            unsafe {
                let url = task.request().URL().unwrap();
                let text = url.absoluteString().unwrap().to_string();
                self.ivars().seen.borrow_mut().served.push(text.clone());
                let is_page = text == format!("{SCHEME}://page/");
                let mut fields = vec![
                    (NSString::from_str("Content-Type"), NSString::from_str("text/html; charset=utf-8")),
                    (NSString::from_str("Referrer-Policy"), NSString::from_str("no-referrer")),
                    (NSString::from_str("X-DNS-Prefetch-Control"), NSString::from_str("off")),
                ];
                if options.csp {
                    let mut csp = "default-src 'none'; img-src data: blob:; media-src data: blob:; font-src data:; \
                        style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'".to_owned();
                    if options.js { csp.push_str("; script-src 'unsafe-inline'"); }
                    fields.push((NSString::from_str("Content-Security-Policy"), NSString::from_str(&csp)));
                }
                let keys: Vec<_> = fields.iter().map(|field| &*field.0).collect();
                let values: Vec<_> = fields.iter().map(|field| &*field.1).collect();
                let headers = NSDictionary::from_slices(&keys, &values);
                let response = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
                    NSHTTPURLResponse::alloc(), &url, if is_page { 200 } else { 404 },
                    Some(&NSString::from_str("HTTP/1.1")), Some(&headers)).unwrap();
                task.didReceiveResponse(&response);
                if is_page { task.didReceiveData(&NSData::with_bytes(self.ivars().page.get().unwrap())); }
                task.didFinish();
            }
        }
        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop(&self, _view: &WKWebView, _task: &ProtocolObject<dyn WKURLSchemeTask>) {}
    }

    unsafe impl WKNavigationDelegate for Delegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(&self, _view: &WKWebView, action: &WKNavigationAction,
                  answer: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
            let url = unsafe { action.request().URL() }.and_then(|url| url.absoluteString())
                .map(|url| url.to_string()).unwrap_or_default();
            let first = url == format!("{SCHEME}://page/")
                && unsafe { action.navigationType() } == WKNavigationType::Other
                && self.ivars().seen.borrow().served.is_empty();
            if first || !self.ivars().options.refuse {
                answer.call((WKNavigationActionPolicy::Allow,));
            } else {
                self.ivars().seen.borrow_mut().refused.push(url);
                answer.call((WKNavigationActionPolicy::Cancel,));
            }
        }
        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn died(&self, _view: &WKWebView) { self.ivars().seen.borrow_mut().crashed += 1; }
    }

    unsafe impl WKUIDelegate for Delegate {
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn window(&self, _view: &WKWebView, _configuration: &WKWebViewConfiguration,
                  action: &WKNavigationAction, _features: &WKWindowFeatures) -> Option<Retained<WKWebView>> {
            let url = unsafe { action.request().URL() }.and_then(|url| url.absoluteString());
            self.ivars().seen.borrow_mut().windows.push(url.map(|url| url.to_string()).unwrap_or_default());
            None
        }
    }

    unsafe impl WKScriptMessageHandler for Delegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn message(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let body: Retained<AnyObject> = unsafe { message.body() };
            let text: Retained<NSString> = unsafe { msg_send![&*body, description] };
            self.ivars().seen.borrow_mut().messages.push(text.to_string());
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker, options: Options) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            page: std::cell::OnceCell::new(), options, seen: RefCell::default(), keep: RefCell::default(),
        });
        // SAFETY: init of NSObject.
        unsafe { msg_send![super(this), init] }
    }

    fn keep<T: objc2::Message>(&self, object: Retained<T>) {
        // SAFETY: every Objective-C object is an AnyObject; it is only kept alive.
        self.ivars().keep.borrow_mut().push(unsafe { Retained::cast_unchecked(object) });
    }

    fn after(&self, seconds: f64, work: impl Fn() + 'static) {
        let block = RcBlock::new(move |_: std::ptr::NonNull<NSTimer>| work());
        // SAFETY: the block runs on this thread.
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(seconds, false, &block) };
    }

    fn open(&self, mtm: MainThreadMarker, rules: Option<&WKContentRuleList>) {
        let options = &self.ivars().options;
        // The rules are ours and are ready. From here on this process can do almost nothing, and
        // only now it reads what comes from outside.
        lock_self(options);
        let mut page = Vec::new();
        std::io::stdin().read_to_end(&mut page).unwrap();
        self.ivars().page.set(page).unwrap();
        // SAFETY: plain calls of WebKit on the main thread with objects that live long enough.
        unsafe {
            let configuration = WKWebViewConfiguration::new(mtm);
            configuration.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            configuration.setURLSchemeHandler_forURLScheme(
                Some(ProtocolObject::from_ref(self)), &NSString::from_str(SCHEME));
            configuration.setAllowsAirPlayForMediaPlayback(false);
            let pages = configuration.defaultWebpagePreferences();
            pages.setAllowsContentJavaScript(options.js);
            if options.lockdown { pages.setLockdownModeEnabled(true); }
            configuration.preferences().setJavaScriptCanOpenWindowsAutomatically(false);
            let content = configuration.userContentController();
            if let Some(rules) = rules { content.addContentRuleList(rules); }
            if options.no_rtc {
                let source = "for (const name of ['RTCPeerConnection','webkitRTCPeerConnection','RTCDataChannel',\
                    'RTCIceCandidate','RTCSessionDescription','WebTransport']) { \
                    try { Object.defineProperty(window, name, {value: undefined, writable: false, configurable: false}); } \
                    catch (e) {} }";
                let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                    WKUserScript::alloc(mtm), &NSString::from_str(source),
                    WKUserScriptInjectionTime::AtDocumentStart, false);
                content.addUserScript(&script);
            }
            let frame = NSRect::new(NSPoint::new(-4000.0, 100.0), NSSize::new(900.0, 640.0));
            step("web view");
            let view = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &configuration);
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(self)));
            view.setUIDelegate(Some(ProtocolObject::from_ref(self)));
            view.setAllowsLinkPreview(false);
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm), frame, NSWindowStyleMask::Titled, NSBackingStoreType::Buffered, false);
            window.setReleasedWhenClosed(false);
            window.setContentView(Some(&view));
            if options.show { window.orderBack(None); }
            let url = NSURL::URLWithString(&NSString::from_str(&format!("{SCHEME}://page/"))).unwrap();
            step("load");
            view.loadRequest(&NSURLRequest::requestWithURL(&url));
            self.keep(window);

            // Half way: click everything and send every form, as a user could.
            let seen = view.clone();
            self.after(options.seconds / 2.0, move || {
                let clicks = "for (const a of document.querySelectorAll('a,button,input[type=image],input[type=submit]')) \
                    { try { a.click() } catch (e) {} } document.title";
                seen.evaluateJavaScript_completionHandler(&NSString::from_str(clicks), None);
            });
            let (me, view) = (self.retain(), view);
            self.after(options.seconds, move || me.look(&view));
        }
    }

    /// Reads what the page says about itself, makes a picture, and ends.
    fn look(&self, view: &Retained<WKWebView>) {
        let me = self.retain();
        let picture_of = view.clone();
        let done = RcBlock::new(move |value: *mut AnyObject, error: *mut NSError| {
            // SAFETY: both are valid or null while the block runs.
            let page = unsafe {
                if value.is_null() {
                    let error = error.as_ref().map(|error| error.localizedDescription().to_string());
                    format!("error: {error:?}")
                } else {
                    let text: Retained<NSString> = msg_send![value, description];
                    text.to_string()
                }
            };
            let me = me.clone();
            let taken = RcBlock::new(move |image: *mut NSImage, _: *mut NSError| {
                // SAFETY: valid or null while the block runs.
                let png = unsafe { image.as_ref() }.and_then(png_of);
                let size = png.as_ref().map_or(0, Vec::len);
                if let (Some(path), Some(png)) = (&me.ivars().options.png, png) {
                    let _ = std::fs::write(path, png);
                }
                me.end(&page, size);
            });
            // SAFETY: called on the main thread.
            unsafe { picture_of.takeSnapshotWithConfiguration_completionHandler(None, &taken) };
        });
        let probe = "JSON.stringify({title: document.title, text: (document.body ? document.body.innerText : '').slice(0, 400), \
            results: document.documentElement.getAttribute('data-results'), href: location.href, \
            rtc: typeof RTCPeerConnection, images: [...document.images].filter(i => i.naturalWidth > 0).map(i => i.id)})";
        // SAFETY: called on the main thread.
        unsafe { view.evaluateJavaScript_completionHandler(&NSString::from_str(probe), Some(&done)) };
    }

    fn end(&self, page: &str, png: usize) {
        let options = &self.ivars().options;
        let seen = self.ivars().seen.borrow();
        let page: serde_json::Value = serde_json::from_str(page).unwrap_or_else(|_| page.into());
        let report = serde_json::json!({
            "page": page, "png": png, "refused": seen.refused, "windows": seen.windows,
            "served": seen.served, "messages": seen.messages, "crashed": seen.crashed,
            "inside": inside(options),
        });
        println!("{report}");
        std::process::exit(0);
    }
}

fn png_of(image: &NSImage) -> Option<Vec<u8>> {
    let tiff = image.TIFFRepresentation()?;
    let bitmap = NSBitmapImageRep::imageRepWithData(&tiff)?;
    // SAFETY: an empty dictionary has no wrong values.
    let png = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }?;
    Some(png.to_vec())
}

/// What a program that has taken over this process could do.
fn inside(options: &Options) -> serde_json::Value {
    let say = |result: std::io::Result<()>| match result {
        Ok(()) => "ALLOWED".to_owned(),
        Err(error) => format!("refused: {error}"),
    };
    let home = std::env::var("HOME").unwrap_or_else(|_| "/Users".into());
    let connect = options.server.parse().ok().map(|address| {
        say(TcpStream::connect_timeout(&address, Duration::from_secs(1)).map(drop))
    });
    serde_json::json!({
        "read a file of the user": say(std::fs::read(&options.canary).map(drop)),
        "list the home folder": say(std::fs::read_dir(&home).map(drop)),
        "write next to it": say(std::fs::write(format!("{}.written", options.canary), b"x")),
        "open a connection": connect,
        "start a program": say(std::process::Command::new("/usr/bin/true").status().map(drop)),
    })
}

fn options() -> Options {
    let mut options = Options { seconds: 6.0, ..Options::default() };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().expect("a value");
        match arg.as_str() {
            "--js" => options.js = true,
            "--csp" => options.csp = true,
            "--rules" => options.rules = true,
            "--refuse" => options.refuse = true,
            "--no-rtc" => options.no_rtc = true,
            "--lockdown" => options.lockdown = true,
            "--show" => options.show = true,
            "--lock" => {}
            "--extra" => { value(); }
            "--seconds" => options.seconds = value().parse().unwrap(),
            "--folder" => options.folder = value(),
            "--png" => options.png = Some(value().into()),
            "--server" => options.server = value(),
            "--canary" => options.canary = value(),
            other => panic!("unknown argument {other}"),
        }
    }
    options
}

fn lock_self(options: &Options) {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--lock") {
        let extra = args.iter().position(|arg| arg == "--extra").map_or("", |at| &args[at + 1]);
        let own = std::env::current_exe().unwrap();
        lock::apply(&options.folder, own.to_str().unwrap(), extra).expect("the lock");
        step("locked");
    }
}

/// Tells how far the program came, for finding what a lock breaks.
fn step(name: &str) {
    if std::env::var_os("U6_STEPS").is_some() {
        eprintln!("step: {name}");
    }
}

/// A crash says where it was.
extern "C" fn crashed(signal: i32) {
    eprintln!("signal {signal}\n{}", std::backtrace::Backtrace::force_capture());
    std::process::abort();
}

fn main() {
    if std::env::var_os("U6_STEPS").is_some() {
        // SAFETY: only for finding a crash; the handler never returns.
        unsafe { libc::signal(libc::SIGSEGV, crashed as *const () as usize) };
    }
    let options = options();
    // AppKit does not survive the lock before it has met the window server.
    let mtm = MainThreadMarker::new().unwrap();
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    step("application");
    let delegate = Delegate::new(mtm, options.clone());
    if options.rules {
        let list = format!(
            r#"[{{"trigger":{{"url-filter":".*"}},"action":{{"type":"block"}}}},
                {{"trigger":{{"url-filter":"^{SCHEME}://page/$"}},"action":{{"type":"ignore-previous-rules"}}}},
                {{"trigger":{{"url-filter":"^data:"}},"action":{{"type":"ignore-previous-rules"}}}},
                {{"trigger":{{"url-filter":"^blob:"}},"action":{{"type":"ignore-previous-rules"}}}}]"#
        );
        // SAFETY: called on the main thread; the block keeps the delegate alive.
        unsafe {
            let folder = NSURL::fileURLWithPath(&NSString::from_str(&options.folder));
            let store = WKContentRuleListStore::storeWithURL(Some(&folder), mtm).expect("a store");
            let me = delegate.clone();
            let done = RcBlock::new(move |rules: *mut WKContentRuleList, error: *mut NSError| {
                if let Some(error) = error.as_ref() {
                    println!("{{\"failed\":{:?}}}", error.localizedDescription().to_string());
                    std::process::exit(2);
                }
                me.open(MainThreadMarker::new().unwrap(), rules.as_ref());
            });
            store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                Some(&NSString::from_str("block")), Some(&NSString::from_str(&list)), Some(&done));
            delegate.keep(store);
        }
    } else {
        delegate.open(mtm, None);
    }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(40));
        println!("{{\"failed\":\"no answer after 40 s\"}}");
        std::process::exit(3);
    });
    app.run();
    let _ = Bool::YES;
}
