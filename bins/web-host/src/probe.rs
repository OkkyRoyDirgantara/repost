//! For the tests: clicks everything that can be clicked, as a user could, and then tells what
//! is in the window. The answer goes to the test and nowhere else.

use std::time::Duration;

use api_script_proto::Kind;
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSBitmapImageRep, NSImage};
use objc2_foundation::{NSError, NSString};

use crate::window::{Host, Parts, send};

const CLICK: &str = "for (const element of document.querySelectorAll( \
    'a,button,input[type=image],input[type=submit]')) { try { element.click() } catch (error) {} }";

const LOOK: &str = "JSON.stringify({title: document.title, href: location.href, \
    text: document.body ? document.body.innerText.slice(0, 2000) : '', \
    results: document.documentElement.getAttribute('data-results'), \
    rtc: typeof RTCPeerConnection, \
    images: [...document.images].filter(image => image.naturalWidth > 0).map(image => image.id)})";

/// After the clicks the page gets some time to do its worst.
const REST: Duration = Duration::from_millis(2500);

pub fn look(host: &Host) {
    let Some(view) = host.parts().and_then(Parts::view) else {
        return send(Kind::ProbeReport, b"{}");
    };
    // SAFETY: called on the main thread.
    unsafe { view.evaluateJavaScript_completionHandler(&NSString::from_str(CLICK), None) };
    let time = DispatchTime::try_from(REST).unwrap_or(DispatchTime::NOW);
    let _ = DispatchQueue::main().after(time, || {
        crate::window::with_host(|host, _| read(host));
    });
}

fn read(host: &Host) {
    let Some((parts, view)) = host.parts().and_then(|parts| Some((parts, parts.view()?))) else {
        return;
    };
    let title = parts.window.title().to_string();
    let (refused, view_too) = (host.refused(), view.clone());
    let read = RcBlock::new(move |value: *mut AnyObject, _: *mut NSError| {
        let mut page = serde_json::Value::Null;
        if !value.is_null() {
            // SAFETY: WebKit gives a valid object, and every object describes itself.
            let text: Retained<NSString> = unsafe { msg_send![value, description] };
            page = serde_json::from_str(&text.to_string()).unwrap_or_default();
        }
        let title = title.clone();
        let taken = RcBlock::new(move |image: *mut NSImage, _: *mut NSError| {
            // SAFETY: valid or null while the block runs.
            let colors = unsafe { image.as_ref() }.map_or(0, colors);
            let report = serde_json::json!({
                "page": page, "refused": refused, "window": title, "colors": colors,
            });
            send(Kind::ProbeReport, report.to_string().as_bytes());
        });
        // SAFETY: called on the main thread.
        unsafe { view_too.takeSnapshotWithConfiguration_completionHandler(None, &taken) };
    });
    // SAFETY: called on the main thread.
    unsafe { view.evaluateJavaScript_completionHandler(&NSString::from_str(LOOK), Some(&read)) };
}

/// How many different bytes are in the picture: a blank page has almost none.
fn colors(image: &NSImage) -> usize {
    let Some(data) = image
        .TIFFRepresentation()
        .and_then(|tiff| NSBitmapImageRep::imageRepWithData(&tiff))
        .and_then(|bitmap| bitmap.TIFFRepresentation())
    else {
        return 0;
    };
    let mut seen = [false; 256];
    data.to_vec()
        .iter()
        .for_each(|byte| seen[usize::from(*byte)] = true);
    seen.iter().filter(|seen| **seen).count()
}
