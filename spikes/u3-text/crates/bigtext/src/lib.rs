//! `BigTextView`: a read-only iced widget for text of any size.
//!
//! The application owns a [`BigText`] per tab: the document, the scroll
//! position, the selection, the folds and the search results. The widget only
//! borrows it, so switching tabs never mixes state and dropping the tab frees
//! everything. Scrolling and selecting change `BigText` directly and ask for a
//! redraw, without a message, so the rest of the window is not rebuilt.

mod shaped;
mod state;
mod style;
mod widget;

pub use bigtext_core as core;
pub use state::{BigText, Copied, SearchState};
pub use style::{Colors, Style};
pub use widget::{BigTextView, Event};
