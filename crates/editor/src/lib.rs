//! Text editing and viewing: the code editor for request bodies and scripts,
//! and `BigTextView` for response bodies of any size.
//!
//! - [`code::Editor`]: the editor, one for each tab.
//! - [`viewer::Viewer`]: a body in the formats of the response panel, with
//!   its find bar and worker jobs. Built on [`view::BigTextView`] and
//!   [`text`], which can also be used alone.
//! - [`find::FindBar`]: the find bar, also for the editor.
//! - [`limits`]: the size table of the architecture.

pub mod code;
pub mod filter;
pub mod find;
pub mod job;
pub mod limits;
pub mod text;
pub mod view;
pub mod viewer;
