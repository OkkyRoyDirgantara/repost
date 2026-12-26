//! The shortcuts of the window. A program without a place in the Dock shows no menu bar, but
//! macOS still looks up its shortcuts there.

use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{NSMenu, NSMenuItem};
use objc2_foundation::{NSString, ns_string};

#[allow(unsafe_code)] // The actions exist and take the sender.
fn item(
    mtm: MainThreadMarker,
    title: &NSString,
    action: Sel,
    key: &NSString,
) -> Retained<NSMenuItem> {
    // SAFETY: every action below is a method of AppKit or WebKit with one argument, the sender.
    unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            title,
            Some(action),
            key,
        )
    }
}

pub fn bar(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let (bar, holder, menu) = (NSMenu::new(mtm), NSMenuItem::new(mtm), NSMenu::new(mtm));
    for (title, action, key) in [
        (ns_string!("Copy"), sel!(copy:), ns_string!("c")),
        (ns_string!("Select All"), sel!(selectAll:), ns_string!("a")),
        (ns_string!("Close"), sel!(performClose:), ns_string!("w")),
        // This program is only a window of the application, so it closes as one.
        (ns_string!("Quit"), sel!(performClose:), ns_string!("q")),
        (
            ns_string!("Minimize"),
            sel!(performMiniaturize:),
            ns_string!("m"),
        ),
    ] {
        menu.addItem(&item(mtm, title, action, key));
    }
    holder.setSubmenu(Some(&menu));
    bar.addItem(&holder);
    bar
}
