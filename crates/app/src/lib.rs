//! The application: state, messages and views (architecture section 3).
//!
//! Between iced and the operating system:
//!
//! - [`commands`]: the one table of commands and shortcuts.
//! - [`key_gate`]: takes shortcuts before text fields see the key.
//! - [`menu`]: the macOS menu bar, built from the table.
//! - [`title_bar`]: the header as title bar.
//! - [`platform`]: window, quit, theme and activation, with all `unsafe` in one module.
//! - [`grant`]: file dialogs and the paths the user allowed.
//!
//! The window. Every part has its own `State`, `Msg`, `update` and `view`, and asks the top
//! level for everything else through an [`effect::Effect`]:
//!
//! - [`app`]: the top level. The one `Message`, the state of all parts, start and quit.
//! - [`effect`]: what a part may ask for. [`dispatch`]: commands and their facts.
//! - [`store`]: calls, events and drafts. [`startup`]: data folder, lock, last session.
//! - [`shell`]: the frame and the saved layout. [`theme`]: light, dark, system.
//! - [`header`], [`rail`], [`sidebar`], [`tabs`], [`right_panel`], [`footer`], [`home`].
//! - [`page_request`], [`page_collection`], [`page_example`], [`page_environment`]: the pages
//!   of a tab. [`auth_form`] and [`variable_table`] are parts that several of them have.
//! - [`environments`]: their list and the choice of the active one. [`variables`]: what is
//!   known about variables. [`variable_box`]: what opens at a variable in a field.
//! - [`palette`], [`settings`], [`dialogs`], [`save_request`], [`toasts`]: what lies over
//!   the window. [`banners`]: the strips above the tab bar.
//! - [`ids`], [`jobs`], [`private`], [`words`]: small tools the parts share.
//!
//! [`testkit`] (feature `testkit`) drives the whole app without a window, for the tests.

pub mod commands;
pub mod console;
pub mod grant;
pub mod key_gate;
pub mod keymap;
pub mod links;
pub mod menu;
pub mod picture;
pub mod platform;
pub mod title_bar;

pub mod app;
mod app_variables;
mod app_workspaces;
pub mod auth_form;
pub mod banners;
pub mod code_panel;
pub mod cookies;
pub mod dialogs;
pub mod dispatch;
pub mod effect;
pub mod environments;
pub mod export;
pub mod footer;
pub mod header;
pub mod history;
pub mod home;
pub mod html_window;
pub mod ids;
pub mod import;
pub mod import_read;
pub mod jobs;
pub mod messages;
pub mod new_token;
pub mod page_collection;
pub mod page_environment;
pub mod page_example;
pub mod page_request;
pub mod palette;
pub mod private;
pub mod rail;
pub mod request_parts;
pub mod response;
pub mod right_panel;
pub mod save_request;
pub mod script_editor;
pub mod scripting;
pub mod sending;
pub mod settings;
pub mod shell;
pub mod sidebar;
pub mod startup;
pub mod store;
pub mod tabs;
pub mod test_results;
pub mod theme;
pub mod toasts;
pub mod tokens;
pub mod trust;
pub mod variable_box;
pub mod variable_table;
pub mod variables;
pub mod words;
pub mod workspaces;

#[cfg(feature = "testkit")]
pub mod testkit;

pub use app::{App, Message, run};
