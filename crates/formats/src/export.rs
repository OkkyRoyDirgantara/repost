//! Writes collections, environments and globals as Postman does (data model section 8).
//!
//! [`Export`] takes the document with all secrets already opened, finds what a person should
//! know before the file is written ([`Export::check`]), and makes the text with the choices of
//! the dialog. Clearing values only changes the file, never what is stored.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use api_core::json::{self, Indent, Value};

pub use crate::doc::Listed;
pub use crate::place::{Holder, Place};

use crate::doc::{each_member, short};
use crate::secrets::{self, What, is_filled};
use crate::variables::FileScope;

/// What is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExportKind {
    Collection,
    Environment,
    Globals,
}

impl From<FileScope> for ExportKind {
    fn from(scope: FileScope) -> Self {
        match scope {
            FileScope::Environment => Self::Environment,
            FileScope::Globals => Self::Globals,
        }
    }
}

/// What to tell before the file is written.
///
/// Found are secrets in a place that the format has for them (Authorization, cookies, the login in
/// an address, certificate, proxy), and values with a telling name such as `X-API-Key` or
/// `client_secret` in headers, in the query, in path variables and in form bodies. Not searched,
/// and the dialog has to say so: bodies that are one text, scripts, descriptions, and the bodies
/// of examples. The rest is rare: the path and the fragment of an address, addresses in an
/// authorization, and members that the format does not know.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Check {
    /// Secrets that go out unless they are cleared.
    pub secrets: Listed<FoundSecret>,
    /// Secret variables with a shared value. It is left empty unless "Include secret values" is
    /// on.
    pub secret_variables: Listed<SecretVariable>,
    /// Variables whose only value is local. They are written with an empty value.
    pub only_local: usize,
    /// Variables with a local value and another one that is written.
    pub local_and_shared: usize,
    /// Examples with a body. Bodies go out as well, and nobody looked for secrets in them.
    pub example_bodies: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundSecret {
    pub place: Place,
    pub kind: SecretKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SecretKind {
    /// An attribute of an authorization, such as `password` of `basic`. Of a type that is not
    /// known, every attribute is listed.
    Auth {
        auth_type: String,
        attribute: String,
    },
    /// A header with a value that was typed in, by its name as it is written: `Authorization`,
    /// `Set-Cookie`, `X-API-Key`.
    Header(String),
    /// A saved cookie of an example, by its name.
    Cookie(String),
    /// User and password in front of the host of an address.
    UrlLogin,
    /// A parameter of the query, a path variable or a field of a form body, by its name.
    Field(String),
    /// The passphrase of a client certificate that a request brings along.
    CertificatePassphrase,
    /// The password of a proxy that a request brings along.
    ProxyPassword,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretVariable {
    /// The row: `variable[2]` of a collection, `values[2]` of an environment. Folders and
    /// requests can have variables too.
    pub place: Place,
    pub name: String,
}

/// The choices of the dialog. The default writes no secret at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Choices {
    /// "Include secret values": the shared values of secret variables.
    pub include_secret_variables: bool,
    /// "Export with values" instead of "Clear these values", for [`Check::secrets`].
    pub keep_found_secrets: bool,
}

/// A document that is about to be written.
#[derive(Clone)]
pub struct Export {
    kind: ExportKind,
    doc: Value,
    check: Check,
}

impl Export {
    /// `doc` is the whole document, with items, examples and variables in it and every secret in
    /// plain text. `has_local` tells for each variable, in the order of the document, whether
    /// this computer has a local value for it. The local values themselves are not needed.
    pub fn new(kind: ExportKind, mut doc: Value, has_local: &[bool]) -> Self {
        let mut check = Check::default();
        if kind == ExportKind::Collection {
            fix_schema_domain(&mut doc);
            check.example_bodies = count_example_bodies(&doc);
        }
        secrets::each(kind, &mut doc, &mut |found| {
            match &found.what {
                What::Secret(kind) => check.secrets.add(|| FoundSecret {
                    place: found.place(),
                    kind: kind.clone(),
                }),
                What::Variable(name) => check.secret_variables.add(|| SecretVariable {
                    place: found.place(),
                    name: name.clone(),
                }),
            }
            false
        });
        for (variable, _) in rows_of(kind, &doc)
            .iter()
            .zip(has_local)
            .filter(|(_, has_local)| **has_local)
        {
            let count = if variable.get("value").is_some_and(is_filled) {
                &mut check.local_and_shared
            } else {
                &mut check.only_local
            };
            *count += 1;
        }
        Self { kind, doc, check }
    }

    pub fn kind(&self) -> ExportKind {
        self.kind
    }

    pub fn check(&self) -> &Check {
        &self.check
    }

    /// The document with the choices applied.
    pub fn into_doc(self, choices: Choices) -> Value {
        let Self { kind, mut doc, .. } = self;
        secrets::each(kind, &mut doc, &mut |found| match found.what {
            What::Secret(_) => !choices.keep_found_secrets,
            What::Variable(_) => !choices.include_secret_variables,
        });
        doc
    }

    /// The text of the file, as Postman writes it: tabs, and no line break at the end.
    pub fn into_text(self, choices: Choices) -> String {
        to_text(&self.into_doc(choices))
    }
}

impl fmt::Debug for Export {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Export")
            .field("kind", &self.kind)
            .field("check", &self.check)
            .finish_non_exhaustive()
    }
}

/// A document as the text of a file of Postman. The order of the members and the way numbers are
/// written do not change.
pub fn to_text(doc: &Value) -> String {
    json::to_writer_string(doc, Indent::Tab)
}

/// The name that Postman gives to a file, without the characters that a file system does not
/// allow. For globals, `name` is the name of the workspace.
pub fn file_name(kind: ExportKind, name: &str) -> String {
    /// The longest part for the name, in bytes. File systems allow 255 for the whole name.
    const LONGEST: usize = 180;
    let (fallback, ending) = match kind {
        ExportKind::Collection => ("collection", "postman_collection.json"),
        ExportKind::Environment => ("environment", "postman_environment.json"),
        ExportKind::Globals => ("globals", "postman_globals.json"),
    };
    let name: String = short(name, usize::MAX)
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c => c,
        })
        .collect();
    let end = name.floor_char_boundary(LONGEST);
    // A dot at the start would hide the file, and Windows drops dots and spaces at the end.
    let name = name[..end].trim_matches(|c: char| c == '.' || c.is_whitespace());
    // Windows takes these names for devices, whatever comes after the first dot.
    let device = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let port = device
        .strip_prefix("COM")
        .or_else(|| device.strip_prefix("LPT"));
    let is_device = matches!(
        &*device,
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || port.is_some_and(|port| {
        port.chars().count() == 1
            && port.contains(|c: char| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
    });
    let guard = if is_device { "_" } else { "" };
    let name = if name.is_empty() { fallback } else { name };
    format!("{guard}{name}.{ending}")
}

/// Writes the file in one step: a file that is there stays complete until the new one is, also
/// when the disk is full or the power fails. Pass the real path of a `GrantedPath`; a symbolic
/// link would be replaced and not followed.
pub fn write_file(path: &Path, text: &str) -> io::Result<()> {
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty());
    let folder = folder.unwrap_or(Path::new("."));
    let mut draft = match Draft::create(folder) {
        // The system can allow the file that the user chose, but no other one next to it.
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            let mut file = File::create(path)?;
            file.write_all(text.as_bytes())?;
            return file.sync_all();
        }
        draft => draft?,
    };
    // Before the content: it may be a file that nobody else is allowed to read.
    if let Ok(old) = fs::metadata(path) {
        draft.file.set_permissions(old.permissions())?;
    }
    draft.file.write_all(text.as_bytes())?;
    draft.file.sync_all()?;
    fs::rename(&draft.path, path)?;
    draft.done = true;
    // The new name is only safe when the folder is. Not every file system can do this.
    #[cfg(unix)]
    let _ = File::open(folder).and_then(|folder| folder.sync_all());
    Ok(())
}

/// The new file under a name of its own. It goes away when it did not become the real one.
struct Draft {
    file: File,
    path: std::path::PathBuf,
    done: bool,
}

impl Draft {
    fn create(folder: &Path) -> io::Result<Self> {
        const TRIES: usize = 1_000;
        let mut number = std::process::id();
        for _ in 0..TRIES {
            let path = folder.join(format!(".export-{number:08x}.tmp"));
            match File::options().write(true).create_new(true).open(&path) {
                Ok(file) => {
                    return Ok(Self {
                        file,
                        path,
                        done: false,
                    });
                }
                // Left over from a crash, or somebody else's. Never touched.
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    number = number.wrapping_add(0x9e37_79b9);
                }
                Err(error) => return Err(error),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }
}

impl Drop for Draft {
    fn drop(&mut self) {
        if !self.done {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Postman refuses files that name `schema.postman.com`.
fn fix_schema_domain(doc: &mut Value) {
    each_member(doc, "info", &mut |info| {
        each_member(info, "schema", &mut |schema| {
            if let Some(old) = schema.as_str()
                && let Some((scheme, rest)) = old.split_once("//schema.postman.com/")
            {
                *schema = Value::string(format!("{scheme}//schema.getpostman.com/{rest}"));
            }
        });
    });
}

fn list_name(kind: ExportKind) -> &'static str {
    match kind {
        ExportKind::Collection => "variable",
        ExportKind::Environment | ExportKind::Globals => "values",
    }
}

fn rows_of(kind: ExportKind, doc: &Value) -> &[Value] {
    doc.get(list_name(kind))
        .and_then(Value::as_array)
        .unwrap_or_default()
}

/// Bodies of the saved responses.
fn count_example_bodies(doc: &Value) -> usize {
    let mut count = 0;
    let mut open = vec![doc];
    while let Some(owner) = open.pop() {
        for item in owner
            .get("item")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            open.push(item);
            let examples = item.get("response").and_then(Value::as_array);
            let with_body = |example: &&Value| example.get("body").is_some_and(is_filled);
            count += examples.into_iter().flatten().filter(with_body).count();
        }
    }
    count
}
