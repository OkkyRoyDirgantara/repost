//! Reads what a person gives to the Import dialog or pastes into the URL box.
//!
//! The kind comes from the content, never from a file name (data model section 7). The answer is
//! either something that can be stored, or an [`ImportError`] that says in one sentence what is
//! wrong and where. Nothing is run, and no other file is opened.
//!
//! A file of 50 MB takes a few hundred milliseconds, so call this from a worker thread.

use std::borrow::Cow;
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use api_core::error::{AppError, ErrorCode};
use api_core::json::{self, Object, ParseError, ParseOptions, Value};

use crate::curl;
use crate::curl_request::CurlImport;
use crate::doc::{collection_variables, short, text, title};
use crate::preview::{self, Preview, SecretNames};
use crate::variables::{FileScope, NewVariable, VariableFile};
use crate::{convert, variables};

/// How much one file may hold. The limits keep a file that was made to do harm from using up the
/// memory; real files stay far below them. The nesting is limited too, to
/// [`json::DEFAULT_MAX_DEPTH`] levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub bytes: u64,
    /// JSON values, also the ones inside others. A real collection has one for every 35 bytes
    /// (median of 390), so it reaches the limit for bytes first.
    pub values: usize,
    /// What becomes a row of the database: folders, requests, examples and variables.
    pub rows: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            bytes: 100 * 1024 * 1024,
            values: 5_000_000,
            rows: 200_000,
        }
    }
}

/// What was read, ready to be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub content: Content,
    /// Some bytes were no text in the encoding of the file and became `�`. The summary has to
    /// say so, because the original bytes are lost.
    pub replaced_bytes: bool,
    /// How many JSON values were in the file, which is what decides about the memory it needs.
    pub(crate) values: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Collection(CollectionFile),
    /// An environment or the globals, see [`VariableFile::scope`].
    Variables(VariableFile),
    Curl(CurlImport),
}

impl Import {
    /// The kind as the card of the dialog shows it.
    pub fn label(&self) -> &'static str {
        match &self.content {
            Content::Collection(file) => match file.version {
                CollectionVersion::V2_0 => "Collection v2.0",
                CollectionVersion::V2_1 => "Collection v2.1",
            },
            Content::Variables(file) => match file.scope() {
                FileScope::Environment => "Environment",
                FileScope::Globals => "Globals",
            },
            Content::Curl(_) => "cURL command",
        }
    }

    /// The name as the card shows it: one line, not too long, and "Untitled" when the file has
    /// none. The name itself is in the content.
    pub fn title(&self) -> String {
        let name = match &self.content {
            Content::Collection(file) => Some(Cow::Borrowed(file.name())),
            Content::Variables(file) => file.name(),
            Content::Curl(request) => Some(Cow::Borrowed(request.name())),
        };
        title(name.as_deref())
    }
}

/// The format that a collection had in the file. In memory it is always 2.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CollectionVersion {
    /// Was converted: the attributes of every authorization became lists.
    V2_0,
    V2_1,
}

/// A collection in format 2.1 whose basic structure is right: `info.name` is a text, `item` is a
/// list, and every entry in it, at every depth, is an object.
#[derive(Clone, PartialEq, Eq)]
pub struct CollectionFile {
    doc: Value,
    name: String,
    version: CollectionVersion,
}

impl CollectionFile {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// For a copy that should not have the same name as the collection that is there already.
    pub fn set_name(&mut self, name: &str) {
        if let Some(info) = self.doc.get_mut("info").and_then(Value::as_object_mut) {
            info.set("name", Value::string(name));
            name.clone_into(&mut self.name);
        }
    }

    pub fn version(&self) -> CollectionVersion {
        self.version
    }

    pub fn doc(&self) -> &Value {
        &self.doc
    }

    /// The whole document, for `api_store::collection::split`.
    pub fn into_doc(self) -> Value {
        self.doc
    }

    /// What the dialog shows before the import: counts and everything to check.
    pub fn preview(&self, secrets: &SecretNames) -> Preview {
        preview::of_collection(&self.doc, secrets)
    }

    /// The variables of the collection for [`variables::replace_variables`], in the order of the
    /// rows that the store makes.
    pub fn variables(&self) -> Vec<NewVariable> {
        let rows = collection_variables(&self.doc).iter().cloned();
        let rows = rows.filter_map(variables::Variable::from_value);
        rows.map(|row| NewVariable::from(&row)).collect()
    }

    /// Marks variables as secret, by their position in [`Self::variables`]. The store encrypts
    /// the values of rows with this mark.
    pub fn make_secret(&mut self, rows: &[usize]) {
        let list = self.doc.get_mut("variable").and_then(Value::as_array_mut);
        let Some(list) = list else { return };
        for &index in rows {
            if let Some(row) = list.get_mut(index).and_then(Value::as_object_mut) {
                row.set("type", Value::string("secret"));
            }
        }
    }
}

impl fmt::Debug for CollectionFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The shape only: a document may hold tokens.
        f.debug_struct("CollectionFile")
            .field("name", &self.name)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

/// Files that are recognised but can't be imported.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Unsupported {
    CollectionV1,
    /// The YAML format of Postman, planned for phase 2 (or the same as JSON).
    CollectionV3,
    /// A version of the collection format that did not exist when this was written.
    NewerCollection(String),
    /// "Export data" of Postman: everything of an account in one JSON file.
    DataDump,
    /// Among others the form in which Postman hands out all data today.
    ZipArchive,
    OpenApi,
    Har,
    Insomnia,
}

/// Why nothing can be imported. `Display` gives the sentence for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportError {
    /// The file can't be read.
    Read(io::ErrorKind),
    /// There is nothing but spaces.
    Empty,
    TooLarge {
        bytes: u64,
        limit: u64,
    },
    TooManyValues {
        limit: usize,
    },
    TooManyRows {
        limit: usize,
    },
    /// The JSON is broken, or nested too deep.
    Json(ParseError),
    /// The cURL command is broken.
    Curl {
        line: usize,
        column: usize,
        message: String,
    },
    /// The JSON is fine, but a part has the wrong form.
    Shape {
        /// The path of the part, such as `item[0].item[3]`.
        path: String,
        problem: &'static str,
    },
    Unsupported(Unsupported),
    /// Neither a file of Postman nor a cURL command.
    Unknown,
}

pub const IMPORT_UNREADABLE: ErrorCode = ErrorCode::new("import.unreadable");
pub const IMPORT_EMPTY: ErrorCode = ErrorCode::new("import.empty");
pub const IMPORT_TOO_LARGE: ErrorCode = ErrorCode::new("import.too_large");
pub const IMPORT_BROKEN: ErrorCode = ErrorCode::new("import.broken");
pub const IMPORT_WRONG_SHAPE: ErrorCode = ErrorCode::new("import.wrong_shape");
pub const IMPORT_UNSUPPORTED: ErrorCode = ErrorCode::new("import.unsupported");
pub const IMPORT_UNKNOWN: ErrorCode = ErrorCode::new("import.unknown");

impl ImportError {
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Read(_) => IMPORT_UNREADABLE,
            Self::Empty => IMPORT_EMPTY,
            Self::TooLarge { .. } | Self::TooManyValues { .. } | Self::TooManyRows { .. } => {
                IMPORT_TOO_LARGE
            }
            Self::Json(_) | Self::Curl { .. } => IMPORT_BROKEN,
            Self::Shape { .. } => IMPORT_WRONG_SHAPE,
            Self::Unsupported(_) => IMPORT_UNSUPPORTED,
            Self::Unknown => IMPORT_UNKNOWN,
        }
    }

    /// Line and column of the mistake, both from 1.
    pub fn position(&self) -> Option<(usize, usize)> {
        match self {
            Self::Json(error) => Some((error.line, error.column)),
            Self::Curl { line, column, .. } => Some((*line, *column)),
            _ => None,
        }
    }
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(kind) => f.write_str(match kind {
                io::ErrorKind::NotFound => "This file is no longer there.",
                io::ErrorKind::PermissionDenied => "The app is not allowed to read this file.",
                io::ErrorKind::InvalidInput => "This is not a file.",
                _ => "This file can't be read.",
            }),
            Self::Empty => f.write_str("There is nothing to import. It is empty."),
            Self::TooLarge { bytes, limit } => write!(
                f,
                "This is too large: {}. Up to {} can be imported at once.",
                megabytes(*bytes),
                megabytes(*limit)
            ),
            Self::TooManyValues { limit } => write!(
                f,
                "This file has more than {} values, which is too many to import.",
                thousands(*limit)
            ),
            Self::TooManyRows { limit } => write!(
                f,
                "This file has more than {} folders, requests, examples and variables, which is \
                 too many to import.",
                thousands(*limit)
            ),
            Self::Json(error) => write!(f, "This is not valid JSON. {error}."),
            Self::Curl {
                line,
                column,
                message,
            } => write!(f, "{message} Line {line}, column {column}."),
            Self::Shape { path, problem } => write!(f, "{problem} Look at \"{path}\"."),
            Self::Unsupported(kind) => kind.fmt(f),
            Self::Unknown => f.write_str(
                "This is not a collection, an environment or globals from Postman, and not a \
                 cURL command.",
            ),
        }
    }
}

impl std::error::Error for ImportError {}

impl From<ImportError> for AppError {
    fn from(error: ImportError) -> Self {
        Self::new(error.code(), error.to_string())
    }
}

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::CollectionV1 => {
                "This collection has the old format v1. Open it in Postman and export it again \
                 as \"Collection v2.1\"."
            }
            Self::CollectionV3 => {
                "This is a collection in the YAML format v3. It can't be imported yet. Export it \
                 as \"Collection v2.1\"."
            }
            Self::NewerCollection(version) => {
                return write!(
                    f,
                    "This collection has the format v{version}, which is not known here. Export \
                     it as \"Collection v2.1\"."
                );
            }
            Self::DataDump => {
                "This is a full data export of Postman. It can't be imported as one file. Export \
                 the collections and environments one by one."
            }
            Self::ZipArchive => "This is a ZIP archive. Unpack it first, then choose the folder.",
            Self::OpenApi => "This is an OpenAPI description. It can't be imported yet.",
            Self::Har => "This is a HAR file with recorded requests. It can't be imported.",
            Self::Insomnia => "This is a file from Insomnia. It can't be imported.",
        })
    }
}

pub(crate) fn megabytes(bytes: u64) -> String {
    let tenths = bytes.saturating_mul(10).div_ceil(1024 * 1024);
    match (tenths / 10, tenths % 10) {
        (whole, 0) => format!("{whole} MB"),
        (whole, tenth) if whole < 10 => format!("{whole}.{tenth} MB"),
        (whole, _) => format!("{} MB", whole + 1),
    }
}

pub(crate) fn thousands(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Text from the paste field or the URL box.
pub fn from_text(text: &str, limits: &Limits) -> Result<Import, ImportError> {
    check_size(text.len() as u64, limits)?;
    let (content, values) = read_text(text, ParseOptions::default(), limits)?;
    Ok(Import {
        content,
        replaced_bytes: false,
        values,
    })
}

/// The content of a file: UTF-8 with or without a mark, or UTF-16.
pub fn from_bytes(bytes: &[u8], limits: &Limits) -> Result<Import, ImportError> {
    read_bytes(bytes, limits, read_text)
}

/// The same for a file that has to be JSON, so that a text that is no JSON is broken and not
/// unknown.
pub(crate) fn from_json_bytes(bytes: &[u8], limits: &Limits) -> Result<Import, ImportError> {
    read_bytes(bytes, limits, read_json)
}

/// A file that the user chose. The caller has to make sure that this was the case: pass the path
/// of a `GrantedPath`.
pub fn from_file(path: &Path, limits: &Limits) -> Result<Import, ImportError> {
    from_bytes(&read_file(path, true, limits.bytes)?, limits)
}

/// Reads a regular file up to a limit. Without `follow_link`, a symbolic link is an error, also
/// when it took the place of the file a moment ago.
pub(crate) fn read_file(
    path: &Path,
    follow_link: bool,
    limit: u64,
) -> Result<Vec<u8>, ImportError> {
    let read = || -> io::Result<Result<Vec<u8>, ImportError>> {
        let file = open(path, follow_link)?;
        let about = file.metadata()?;
        if !about.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let too_large = |bytes| Ok(Err(ImportError::TooLarge { bytes, limit }));
        if about.len() > limit {
            return too_large(about.len());
        }
        let mut bytes = Vec::with_capacity(usize::try_from(about.len()).unwrap_or_default());
        file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return too_large(bytes.len() as u64);
        }
        Ok(Ok(bytes))
    };
    read().unwrap_or_else(|error| Err(ImportError::Read(error.kind())))
}

#[cfg(unix)]
pub(crate) fn open(path: &Path, follow_link: bool) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    // Without O_NONBLOCK a named pipe would keep the thread waiting for a writer.
    let link = if follow_link { 0 } else { libc::O_NOFOLLOW };
    File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | link)
        .open(path)
}

#[cfg(not(unix))]
pub(crate) fn open(path: &Path, follow_link: bool) -> io::Result<File> {
    if !follow_link && path.symlink_metadata()?.file_type().is_symlink() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    File::open(path)
}

fn check_size(bytes: u64, limits: &Limits) -> Result<(), ImportError> {
    if bytes > limits.bytes {
        return Err(ImportError::TooLarge {
            bytes,
            limit: limits.bytes,
        });
    }
    Ok(())
}

/// The content, and how many JSON values it had.
type Found = Result<(Content, usize), ImportError>;
type ReadText = fn(&str, ParseOptions, &Limits) -> Found;

fn read_bytes(bytes: &[u8], limits: &Limits, read: ReadText) -> Result<Import, ImportError> {
    check_size(bytes.len() as u64, limits)?;
    if bytes.starts_with(b"PK\x03\x04") {
        return Err(ImportError::Unsupported(Unsupported::ZipArchive));
    }
    // The hidden files that macOS adds to an archive have the same ending as the real ones.
    if bytes.starts_with(&[0, 5, 0x16, 7]) {
        return Err(ImportError::Unknown);
    }
    let decoded = json::decode(bytes);
    let options = ParseOptions {
        // Only one mark is allowed, and it may be gone already.
        allow_mark: !decoded.had_mark,
        ..ParseOptions::default()
    };
    let (content, values) = read(&decoded.text, options, limits)?;
    Ok(Import {
        content,
        replaced_bytes: decoded.had_invalid_bytes,
        values,
    })
}

fn is_blank(text: &str) -> bool {
    text.chars().all(|c| c.is_whitespace() || c == '\u{feff}')
}

fn read_text(text: &str, options: ParseOptions, limits: &Limits) -> Found {
    if is_blank(text) {
        return Err(ImportError::Empty);
    }
    if curl::looks_like_curl(text) {
        return Ok((read_curl(text)?, 0));
    }
    let start = text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if start.starts_with(['{', '[']) || names_postman(text) {
        return read_json(text, options, limits);
    }
    Err(match known_yaml(start) {
        Some(kind) => ImportError::Unsupported(kind),
        None => ImportError::Unknown,
    })
}

/// A file of Postman that lost its beginning is broken, not unknown.
fn names_postman(text: &str) -> bool {
    ["\"_postman_", "getpostman.com/json/collection"]
        .iter()
        .any(|mark| memchr::memmem::find(text.as_bytes(), mark.as_bytes()).is_some())
}

/// The formats that are written as YAML, told by the members at the top.
pub(crate) fn known_yaml(text: &str) -> Option<Unsupported> {
    /// Members further down than this do not tell the format any more.
    const LINES: usize = 200;
    for line in text.lines().take(LINES) {
        // A member at the top starts at the margin.
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim().trim_matches(['"', '\'']);
        match name.trim_end().trim_matches(['"', '\'']) {
            "$kind" => return Some(Unsupported::CollectionV3),
            "openapi" | "swagger" => return Some(Unsupported::OpenApi),
            "__export_format" => return Some(Unsupported::Insomnia),
            "type"
                if value
                    .split('/')
                    .next()
                    .is_some_and(|v| v.ends_with(".insomnia.rest")) =>
            {
                return Some(Unsupported::Insomnia);
            }
            _ => {}
        }
    }
    None
}

fn read_curl(text: &str) -> Result<Content, ImportError> {
    match curl::parse(text) {
        Ok(request) => Ok(Content::Curl(CurlImport::new(request))),
        Err(error) => {
            let before = text.get(..error.at).unwrap_or(text);
            let line_start = before.rfind('\n').map_or(0, |at| at + 1);
            Err(ImportError::Curl {
                line: before.matches('\n').count() + 1,
                column: before[line_start..].chars().count() + 1,
                message: error.message,
            })
        }
    }
}

fn read_json(text: &str, options: ParseOptions, limits: &Limits) -> Found {
    if is_blank(text) {
        return Err(ImportError::Empty);
    }
    let Some(values) = count_values(text.as_bytes(), limits.values) else {
        return Err(ImportError::TooManyValues {
            limit: limits.values,
        });
    };
    let value = json::parse_with(text, options).map_err(ImportError::Json)?;
    let Value::Object(object) = value else {
        return Err(ImportError::Unknown);
    };
    let (object, envelope) = open_envelope(object);
    let content = classify(object, envelope, limits).map_err(|error| match (error, envelope) {
        // The place is one in the file, so it starts with the member around the document.
        (ImportError::Shape { path, problem }, Some(name)) => {
            wrong(format!("{name}.{path}"), problem)
        }
        (error, _) => error,
    })?;
    Ok((content, values))
}

/// Counts JSON values before they take memory: a list of many small ones needs thirty times the
/// space of its text. Every value that is not the first in its list or object has a comma in
/// front of it. `None` when there are more than `limit`.
fn count_values(text: &[u8], limit: usize) -> Option<usize> {
    let mut count = 1;
    let mut at = 0;
    while let Some(&byte) = text.get(at) {
        at += 1;
        match byte {
            b'"' => {
                // To the end of the text, over escaped characters.
                while let Some(step) =
                    memchr::memchr2(b'"', b'\\', text.get(at..).unwrap_or_default())
                {
                    at += step + 1;
                    if text[at - 1] == b'"' {
                        break;
                    }
                    at += 1;
                }
            }
            b',' | b'[' | b'{' => {
                count += 1;
                if count > limit {
                    return None;
                }
            }
            _ => {}
        }
    }
    Some(count)
}

/// The API of Postman answers with `{"collection": {...}}` or `{"environment": {...}}`. Returns
/// what is inside, and the name of the member that was around it.
fn open_envelope(mut object: Object) -> (Object, Option<&'static str>) {
    if object.len() == 1 {
        for name in ["collection", ENVIRONMENT] {
            if let Some(Value::Object(inside)) = object.get_mut(name) {
                return (std::mem::take(inside), Some(name));
            }
        }
    }
    (object, None)
}

const ENVIRONMENT: &str = "environment";

fn wrong(path: impl Into<String>, problem: &'static str) -> ImportError {
    ImportError::Shape {
        path: path.into(),
        problem,
    }
}

fn classify(
    object: Object,
    envelope: Option<&str>,
    limits: &Limits,
) -> Result<Content, ImportError> {
    let info = object.get("info").and_then(Value::as_object);
    let schema = info.and_then(|info| text(info.get("schema")));
    if let Some(version) = schema.as_deref().and_then(schema_version) {
        let version = match version {
            Version::V2_0 => CollectionVersion::V2_0,
            Version::V2_1 => CollectionVersion::V2_1,
            Version::Unsupported(kind) => return Err(ImportError::Unsupported(kind)),
        };
        return read_collection(Value::Object(object), version, limits);
    }
    if let Some(scope) = object.get("_postman_variable_scope") {
        let scope = match text(Some(scope)).as_deref() {
            Some("environment") => FileScope::Environment,
            Some("globals") => FileScope::Globals,
            _ => {
                return Err(wrong(
                    "_postman_variable_scope",
                    "The file does not say whether it is an environment or globals.",
                ));
            }
        };
        return read_variables(scope, object, limits);
    }
    if let Some(kind) = unsupported(&object) {
        return Err(ImportError::Unsupported(kind));
    }
    // The API leaves the scope out, because the member around it says what it is.
    let is_named = envelope == Some(ENVIRONMENT) && object.contains_key("values");
    if is_named || looks_like_environment(&object) {
        return read_variables(FileScope::Environment, object, limits);
    }
    if info.is_some() && object.get("item").and_then(Value::as_array).is_some() {
        return Err(wrong(
            "info.schema",
            "The collection does not say which version of the format it has.",
        ));
    }
    Err(ImportError::Unknown)
}

enum Version {
    V2_0,
    V2_1,
    Unsupported(Unsupported),
}

/// Reads the version out of an address such as
/// `https://schema.getpostman.com/json/collection/v2.1.0/collection.json`. The forms with
/// `draft-07` in the path, without the last number and with `v2.0.0-rc.1` are in real files.
fn schema_version(schema: &str) -> Option<Version> {
    let (host, path) = schema.split_once("postman.com/")?;
    if !(host.ends_with("schema.get") || host.ends_with("schema.")) {
        return None;
    }
    let (_, version) = path.split_once("collection/v")?;
    let version = version.split('/').next()?;
    let mut numbers = version.split(['.', '-']);
    let mut number = || numbers.next().map(str::parse::<u32>);
    let major = number()?.ok()?;
    let minor = match number() {
        Some(minor) => minor.ok()?,
        None => 0,
    };
    Some(match (major, minor) {
        (1, _) => Version::Unsupported(Unsupported::CollectionV1),
        (2, 0) => Version::V2_0,
        (2, 1) => Version::V2_1,
        (3, _) => Version::Unsupported(Unsupported::CollectionV3),
        _ => Version::Unsupported(Unsupported::NewerCollection(short(version, 20))),
    })
}

fn unsupported(object: &Object) -> Option<Unsupported> {
    let list = |key| object.get(key).and_then(Value::as_array).is_some();
    let has_text = |key| text(object.get(key)).is_some();
    if list("collections") && (list("environments") || list("globals") || list("headerPresets")) {
        Some(Unsupported::DataDump)
    } else if list("requests") && (list("order") || list("folders")) {
        Some(Unsupported::CollectionV1)
    } else if has_text("$kind") {
        Some(Unsupported::CollectionV3)
    } else if has_text("openapi") || has_text("swagger") {
        Some(Unsupported::OpenApi)
    } else if object.contains_key("__export_format") && list("resources") {
        Some(Unsupported::Insomnia)
    } else if (object.get("log"))
        .is_some_and(|log| log.get("entries").is_some_and(|e| e.as_array().is_some()))
    {
        Some(Unsupported::Har)
    } else {
        None
    }
}

/// Files from before 2016 have no `_postman_variable_scope`. A name and a list of rows that all
/// have a key and a value are close enough: the user sees what it is before anything is stored.
fn looks_like_environment(object: &Object) -> bool {
    let is_row = |row: &Value| text(row.get("key")).is_some() && row.get("value").is_some();
    text(object.get("name")).is_some()
        && object
            .get("values")
            .and_then(Value::as_array)
            .is_some_and(|rows| !rows.is_empty() && rows.iter().all(is_row))
}

fn read_variables(
    scope: FileScope,
    object: Object,
    limits: &Limits,
) -> Result<Content, ImportError> {
    let file = VariableFile::read(scope, object).map_err(|path| {
        wrong(
            path,
            "The variables do not have the form of a Postman file.",
        )
    })?;
    if file.rows().len() > limits.rows {
        return Err(ImportError::TooManyRows { limit: limits.rows });
    }
    Ok(Content::Variables(file))
}

fn read_collection(
    mut doc: Value,
    version: CollectionVersion,
    limits: &Limits,
) -> Result<Content, ImportError> {
    let name = text(doc.get("info").and_then(|info| info.get("name")));
    let Some(name) = name.map(Cow::into_owned) else {
        return Err(wrong("info.name", "The collection has no name."));
    };
    check_items(&doc, limits)?;
    if version == CollectionVersion::V2_0 {
        convert::to_v2_1(&mut doc);
    }
    Ok(Content::Collection(CollectionFile { doc, name, version }))
}

/// Only the structure that the tables of the store need. The schema of format 2.1 is not used to
/// refuse a file: it does not know `jwt` and `asap`, which Postman itself writes.
fn check_items(doc: &Value, limits: &Limits) -> Result<(), ImportError> {
    let Some(items) = doc.get("item").and_then(Value::as_array) else {
        return Err(wrong("item", "The collection has no list of requests."));
    };
    let mut rows = collection_variables(doc).len();
    // The lists that are being read, and the position in each, which together are the path.
    let mut open = vec![(items, 0)];
    while let Some((items, next)) = open.last_mut() {
        let Some(item) = items.get(*next) else {
            open.pop();
            continue;
        };
        *next += 1;
        let Some(members) = item.as_object() else {
            let path: Vec<String> = open
                .iter()
                .map(|(_, next)| format!("item[{}]", next - 1))
                .collect();
            return Err(wrong(
                path.join("."),
                "This entry is not a folder or a request.",
            ));
        };
        rows += 1;
        if members.contains_key("item") {
            open.push((crate::doc::list(members, "item"), 0));
        } else {
            rows += crate::doc::list(members, "response").len();
        }
        if rows > limits.rows {
            return Err(ImportError::TooManyRows { limit: limits.rows });
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A folder is listed first and read later. In between, a file can become a link that leads
    /// out of the folder.
    #[test]
    fn a_link_that_took_the_place_of_a_file_is_not_followed() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.json");
        let link = folder.path().join("link.json");
        std::fs::write(&file, "{}").unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert_eq!(read_file(&file, false, 10).unwrap(), b"{}");
        assert_eq!(read_file(&link, true, 10).unwrap(), b"{}");
        assert!(matches!(
            read_file(&link, false, 10),
            Err(ImportError::Read(_))
        ));
    }
}
