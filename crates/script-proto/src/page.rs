//! Messages between the application and `web-host`, the window that shows HTML of a stranger
//! (architecture section 12). They use the frames and the handshake of `script-host`.
//!
//! `BodyChunk` frames carry the HTML, and `ShowPage` shows what they collected. The window
//! answers with `PageShown` and, when the user closed it, with `WindowClosed`. Another
//! `ShowPage` goes into the same window, unless a script of the page before never ends: WebKit
//! does not stop it as long as the process lives. Then the answer is `PageStuck`, and the
//! application takes a new process. The process ends when its input ends.

use serde::{Deserialize, Serialize};

/// HTML above this size is not shown.
pub const MOST_HTML: usize = 20 << 20;
/// Data for `pm.getData` above this size is not sent.
pub const MOST_DATA: usize = 20 << 20;
/// Room for one frame: a piece of the page, or the JSON around the data.
pub const MOST_FRAME: usize = 2 * MOST_DATA + (64 << 10);
/// Every message of the window is short.
pub const MOST_ANSWER: usize = 1 << 10;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Page {
    /// The scripts of the page run: a visualisation, and not a preview.
    pub scripts: bool,
    pub title: String,
    /// Of the `Content-Type` of the response. Without it the page tells it itself.
    pub charset: Option<String>,
    /// JSON for `pm.getData`.
    pub data: Option<String>,
    /// The window follows the theme of the application.
    pub dark: bool,
    /// Where the window was that this one takes the place of. It does not come to the front then.
    pub place: Option<Place>,
}

/// The frame of a window, as AppKit counts it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// The title and the data come from requests and responses, so they are not printed.
impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Page")
            .field("scripts", &self.scripts)
            .field("charset", &self.charset)
            .field("dark", &self.dark)
            .finish_non_exhaustive()
    }
}
