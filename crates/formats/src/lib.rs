//! Text formats: cURL import, detection, pretty-printing, hex and base64 views, and the files of
//! Postman.
//!
//! For the files of Postman:
//!
//! - [`import`] reads a file or a pasted text and says what it is.
//! - [`preview`] tells what a collection contains and what to check before it is stored.
//! - [`folder`] does the same for all files in a folder.
//! - [`variables`] has environments, globals and the rules for names that exist already.
//! - [`curl_request`] makes a request document of a cURL command.
//! - [`export`] looks for secrets and writes the text of a file.
//!
//! For a response, [`detect`] says what it is, [`pretty`] formats it, and [`jsonpath`] finds a part of it.
//!
//! These modules know neither the window nor the database, and never put a value of a document
//! into an error or into `Debug`.

mod auth;
mod convert;
pub mod curl;
pub mod curl_request;
pub mod detect;
mod doc;
pub mod dump;
pub mod export;
pub mod folder;
pub mod import;
pub mod jsonpath;
mod place;
pub mod pretty;
pub mod preview;
mod secrets;
mod used;
pub mod variables;
