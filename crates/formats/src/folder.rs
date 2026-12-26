//! Finds everything of Postman in a folder (data model section 7).
//!
//! All `.json` files are read, also in folders inside. Symbolic links are not followed, so
//! nothing outside the folder is ever opened. The number of files and their size are limited.
//! Each file has a result of its own: a broken one does not stop the others.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use api_core::error::{AppError, ErrorCode};

use crate::doc::short;
use crate::import::{
    self, IMPORT_UNREADABLE, Import, ImportError, Limits, Unsupported, megabytes, thousands,
};
use crate::pretty::Cancel;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FolderLimits {
    /// JSON files.
    pub files: usize,
    /// All JSON files together. What was read stays in memory until it is stored.
    pub bytes: u64,
    /// JSON values in all files that are kept. This is what limits the memory: a file of many
    /// small values needs up to thirty times the space of its text.
    pub values: usize,
    /// Files and folders of every kind that are looked at.
    pub entries: usize,
    /// For each file.
    pub file: Limits,
}

impl Default for FolderLimits {
    fn default() -> Self {
        Self {
            files: 2_000,
            bytes: 200 * 1024 * 1024,
            values: 5_000_000,
            entries: 100_000,
            file: Limits::default(),
        }
    }
}

/// What was found in a folder.
#[derive(Clone, Debug, Default)]
pub struct FolderImport {
    /// Collections, environments and globals, and every JSON file that is broken or can't be
    /// imported. Sorted by path.
    pub files: Vec<FolderFile>,
    /// JSON files that do not belong to Postman. They are left out.
    pub others: usize,
    /// Files of the YAML format v3 of Postman, which can't be imported yet.
    pub yaml_v3: usize,
    /// Symbolic links, which are not followed.
    pub links: usize,
    /// Folders inside that could not be opened, or that are off limits.
    pub closed: Vec<PathBuf>,
    /// A limit was reached, so there can be more in the folder than is shown here.
    pub stopped: Option<Stop>,
}

#[derive(Clone, Debug)]
pub struct FolderFile {
    /// The path inside the folder.
    pub path: PathBuf,
    pub bytes: u64,
    pub result: Result<Import, ImportError>,
}

impl FolderFile {
    /// The path as a list shows it: one line, and without marks that turn the text around.
    pub fn title(&self) -> String {
        short(&self.path.to_string_lossy(), 1_000)
    }
}

/// Why the search ended early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Files(usize),
    Bytes(u64),
    Values(usize),
    Entries(usize),
}

impl fmt::Display for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Files(limit) => {
                write!(
                    f,
                    "Only the first {} JSON files were read.",
                    thousands(*limit)
                )
            }
            Self::Bytes(limit) => write!(
                f,
                "Not everything was read: the JSON files have more than {} together.",
                megabytes(*limit)
            ),
            Self::Values(limit) => write!(
                f,
                "Not everything was read: the JSON files have more than {} values together.",
                thousands(*limit)
            ),
            Self::Entries(limit) => write!(
                f,
                "Not everything was read: the folder has more than {} files and folders.",
                thousands(*limit)
            ),
        }
    }
}

/// Why a folder was not searched at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanError {
    Unreadable(io::ErrorKind),
    /// The folder of the application's own data.
    OffLimits,
    Cancelled,
}

pub const IMPORT_OFF_LIMITS: ErrorCode = ErrorCode::new("import.off_limits");
pub const IMPORT_CANCELLED: ErrorCode = ErrorCode::new("import.cancelled");

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unreadable(io::ErrorKind::NotFound) => "This folder is no longer there.",
            Self::Unreadable(io::ErrorKind::PermissionDenied) => {
                "The app is not allowed to read this folder."
            }
            Self::Unreadable(io::ErrorKind::NotADirectory) => "This is not a folder.",
            Self::Unreadable(_) => "This folder can't be read.",
            Self::OffLimits => "This folder holds the app's own data. Choose another place.",
            Self::Cancelled => "Cancelled",
        })
    }
}

impl std::error::Error for ScanError {}

impl From<ScanError> for AppError {
    fn from(error: ScanError) -> Self {
        let code = match error {
            ScanError::Unreadable(_) => IMPORT_UNREADABLE,
            ScanError::OffLimits => IMPORT_OFF_LIMITS,
            ScanError::Cancelled => IMPORT_CANCELLED,
        };
        Self::new(code, error.to_string())
    }
}

/// Reads all JSON files in a folder. Folders near the top come first when a limit is reached.
///
/// The caller has to make sure that the user chose the folder: pass the real path of a
/// `GrantedPath`. `is_denied` gets the real path of every folder and file before it is opened
/// (`Grants::is_denied`), because the user may have picked a folder above the application's data.
pub fn scan(
    folder: &Path,
    limits: &FolderLimits,
    is_denied: &dyn Fn(&Path) -> bool,
    cancelled: Cancel<'_>,
) -> Result<FolderImport, ScanError> {
    // From here on no link is followed, so every path that is built from this one is real.
    let top = folder
        .canonicalize()
        .map_err(|error| ScanError::Unreadable(error.kind()))?;
    if is_denied(&top) {
        return Err(ScanError::OffLimits);
    }
    let mut out = FolderImport::default();
    let (mut entries, mut bytes, mut values) = (0, 0, 0);
    let mut open = VecDeque::from([PathBuf::new()]);
    'folders: while let Some(inside) = open.pop_front() {
        // One more than allowed, to see whether there is more.
        let listed = match list(
            &top.join(&inside),
            (limits.entries - entries).saturating_add(1),
        ) {
            Ok(listed) => listed,
            Err(error) if inside.as_os_str().is_empty() => {
                return Err(ScanError::Unreadable(error.kind()));
            }
            Err(_) => {
                out.closed.push(inside);
                continue;
            }
        };
        for entry in listed {
            if cancelled() {
                return Err(ScanError::Cancelled);
            }
            if entries == limits.entries {
                out.stopped = Some(Stop::Entries(limits.entries));
                break 'folders;
            }
            entries += 1;
            let path = inside.join(&entry.name);
            let real = top.join(&path);
            match entry.kind {
                Kind::Link => out.links += 1,
                Kind::Folder if is_denied(&real) => out.closed.push(path),
                Kind::Folder => open.push_back(path),
                Kind::Yaml => out.yaml_v3 += usize::from(!is_denied(&real) && is_yaml_v3(&real)),
                Kind::Json => {
                    if is_denied(&real) {
                        continue;
                    }
                    if out.files.len() + out.others >= limits.files {
                        out.stopped = Some(Stop::Files(limits.files));
                        break 'folders;
                    }
                    // One that is too large on its own is not read at all.
                    let is_read = entry.bytes <= limits.file.bytes;
                    if is_read && entry.bytes.saturating_add(bytes) > limits.bytes {
                        out.stopped = Some(Stop::Bytes(limits.bytes));
                        break 'folders;
                    }
                    let content = import::read_file(&real, false, limits.file.bytes);
                    let size = content.as_ref().map_or(entry.bytes, |c| c.len() as u64);
                    if is_read {
                        bytes += size;
                    }
                    let own = Limits {
                        values: limits.file.values.min(limits.values - values),
                        ..limits.file
                    };
                    let result = content.and_then(|c| import::from_json_bytes(&c, &own));
                    if own.values < limits.file.values
                        && matches!(result, Err(ImportError::TooManyValues { .. }))
                    {
                        out.stopped = Some(Stop::Values(limits.values));
                        break 'folders;
                    }
                    values += result.as_ref().map_or(0, |import| import.values);
                    if belongs_to_another(&result) {
                        out.others += 1;
                    } else {
                        out.files.push(FolderFile {
                            path,
                            bytes: size,
                            result,
                        });
                    }
                }
                Kind::Other => {}
            }
        }
    }
    out.files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

fn belongs_to_another(result: &Result<Import, ImportError>) -> bool {
    use Unsupported::{Har, Insomnia, OpenApi};
    matches!(
        result,
        Err(ImportError::Unknown | ImportError::Unsupported(OpenApi | Har | Insomnia))
    )
}

enum Kind {
    Folder,
    Json,
    Yaml,
    Link,
    Other,
}

struct Entry {
    name: std::ffi::OsString,
    kind: Kind,
    bytes: u64,
}

/// The entries of one folder, sorted by name, so that the same folder always gives the same
/// answer. At most `limit` of them.
fn list(folder: &Path, limit: usize) -> io::Result<Vec<Entry>> {
    if !folder.symlink_metadata()?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(folder)?.take(limit) {
        // An entry that vanished in the meantime is not there.
        let Ok(entry) = entry else { continue };
        // Tells about the link itself, not about what it leads to.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name();
        let has_ending = |ending: &str| {
            Path::new(&name)
                .extension()
                .and_then(OsStr::to_str)
                .is_some_and(|e| e.eq_ignore_ascii_case(ending))
        };
        let kind = if kind.is_symlink() {
            Kind::Link
        } else if kind.is_dir() {
            Kind::Folder
        } else if !kind.is_file() {
            Kind::Other
        } else if has_ending("json") {
            Kind::Json
        } else if has_ending("yaml") || has_ending("yml") {
            Kind::Yaml
        } else {
            Kind::Other
        };
        let bytes = match kind {
            Kind::Json => entry.metadata().map_or(0, |about| about.len()),
            _ => 0,
        };
        entries.push(Entry { name, kind, bytes });
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

/// The start is enough: `$kind` is one of the first members.
fn is_yaml_v3(path: &Path) -> bool {
    let mut head = Vec::new();
    let read =
        import::open(path, false).and_then(|file| file.take(4 * 1024).read_to_end(&mut head));
    read.is_ok()
        && import::known_yaml(&String::from_utf8_lossy(&head)) == Some(Unsupported::CollectionV3)
}
