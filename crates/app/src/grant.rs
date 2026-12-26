//! File permission for one-off actions: choosing a file to import, a place to export to, or
//! "Save to file" (architecture section 5.3).
//!
//! A [`GrantedPath`] can only be made in this module, and only from two sources: the answer of a
//! file dialog, and a file or folder the user dropped while the Import dialog was open. Code that
//! reads or writes a file for the user takes this type and not a bare path.
//!
//! The dialogs never block the app. They need the main window, because without a parent window
//! the dialog library falls back to a blocking dialog.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::{Task, window};

/// What the user allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Access {
    /// Chosen in an open dialog, or dropped.
    Read,
    /// Chosen in a save dialog. The file may not exist yet.
    Write,
}

/// A path the user picked for one action. Not stored: for lasting permissions the store writes
/// [`Self::real_path`] to its `file_grant` table.
///
/// Only [`Grants`] can make one, so code that reads or writes a file of the user can ask for
/// this type and be sure that a person chose the path:
///
/// ```compile_fail,E0451
/// use api_app::grant::{Access, GrantedPath};
/// let _made_up = GrantedPath { path: "/etc/hosts".into(), real: "/etc/hosts".into(), access: Access::Read };
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GrantedPath {
    path: PathBuf,
    real: PathBuf,
    access: Access,
}

impl GrantedPath {
    /// The path as the user chose it. Use it for display and for opening the file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The same place with all links followed, as it was when the user chose it.
    pub fn real_path(&self) -> &Path {
        &self.real
    }

    pub fn access(&self) -> Access {
        self.access
    }

    /// File name for display. Empty for a path without one, such as `/`.
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// Why a path the user chose is not granted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The path lies in the application's own data folder.
    AppData,
    /// The path cannot be looked up, for example because it vanished in the meantime.
    Unreachable(io::ErrorKind),
}

impl Refusal {
    /// Text for the user.
    pub fn message(self) -> &'static str {
        match self {
            Self::AppData => "This folder holds the app's own data. Choose another place.",
            Self::Unreachable(_) => "This file or folder can't be reached.",
        }
    }
}

/// The answer of a file dialog or of a drop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picked {
    /// The user closed the dialog without choosing.
    Cancelled,
    Granted(GrantedPath),
    Refused(Refusal),
}

impl Picked {
    pub fn granted(self) -> Option<GrantedPath> {
        match self {
            Self::Granted(path) => Some(path),
            Self::Cancelled | Self::Refused(_) => None,
        }
    }
}

/// A group of file name endings in a dialog, for example "JSON" with `["json"]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub name: String,
    pub extensions: Vec<String>,
}

impl Filter {
    pub fn new(name: impl Into<String>, extensions: &[&str]) -> Self {
        Self {
            name: name.into(),
            extensions: extensions.iter().map(|&ending| ending.to_owned()).collect(),
        }
    }

    /// The endings in the form the system wants: no dot, no star, none empty.
    fn usable_extensions(&self) -> Vec<String> {
        self.extensions
            .iter()
            .map(|ending| {
                ending
                    .trim()
                    .trim_start_matches('*')
                    .trim_start_matches('.')
            })
            .filter(|ending| !ending.is_empty() && !ending.contains(['*', '/', '\\']))
            .map(str::to_owned)
            .collect()
    }
}

/// What a dialog shows. All parts are optional.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Dialog {
    pub title: Option<String>,
    /// The folder the dialog starts in.
    pub directory: Option<PathBuf>,
    /// Suggested name, for save dialogs.
    pub file_name: Option<String>,
    pub filters: Vec<Filter>,
}

impl Dialog {
    pub fn titled(title: impl Into<String>) -> Self {
        Self {
            title: Some(title.into()),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn starting_in(mut self, directory: impl Into<PathBuf>) -> Self {
        self.directory = Some(directory.into());
        self
    }

    #[must_use]
    pub fn named(mut self, file_name: impl Into<String>) -> Self {
        self.file_name = Some(file_name.into());
        self
    }

    #[must_use]
    pub fn filter(mut self, filter: Filter) -> Self {
        self.filters.push(filter);
        self
    }

    /// The filters that have at least one usable ending, as name and endings.
    ///
    /// The system matches endings without a dot. With ".json" or "*.json" the dialog would
    /// show every file greyed out, and a filter without endings allows nothing at all, so
    /// endings are cleaned and an empty filter is left out.
    fn usable_filters(&self) -> Vec<(String, Vec<String>)> {
        self.filters
            .iter()
            .map(|filter| (filter.name.clone(), filter.usable_extensions()))
            .filter(|(_, endings)| !endings.is_empty())
            .collect()
    }

    fn build(self, parent: &dyn window::Window) -> rfd::AsyncFileDialog {
        let mut dialog = rfd::AsyncFileDialog::new().set_parent(&parent);
        if let Some(title) = &self.title {
            dialog = dialog.set_title(title);
        }
        if let Some(directory) = &self.directory {
            dialog = dialog.set_directory(directory);
        }
        if let Some(file_name) = &self.file_name {
            dialog = dialog.set_file_name(file_name);
        }
        for (name, endings) in self.usable_filters() {
            dialog = dialog.add_filter(name, &endings);
        }
        dialog
    }
}

/// Hands out [`GrantedPath`]s. Make one at start-up and keep it in the app state; clones share
/// the rules.
#[derive(Debug, Clone)]
pub struct Grants {
    rules: Arc<Rules>,
}

/// The folders are kept as they were named and looked up again for every answer. At start-up
/// the data folder may not exist yet, and the way to it may lead through a link; a place
/// looked up only once would then be a different text than the real place of a file chosen
/// later, and the data folder would be granted.
#[derive(Debug)]
struct Rules {
    /// Never granted, whatever the user picks: the data folder with database and keys.
    denied: Vec<PathBuf>,
    /// The exception inside the data folder: the built-in working folder.
    allowed: Vec<PathBuf>,
}

impl Grants {
    /// `data_folder` is the application's data folder. Nothing inside it is ever granted.
    pub fn new(data_folder: &Path) -> Self {
        Self {
            rules: Arc::new(Rules {
                denied: vec![data_folder.to_owned()],
                allowed: Vec::new(),
            }),
        }
    }

    /// Allows one folder inside the data folder: the built-in working folder
    /// (`files.workingDirectory` in its first setting).
    #[must_use]
    pub fn allowing(self, folder_inside: &Path) -> Self {
        let mut allowed = self.rules.allowed.clone();
        allowed.push(folder_inside.to_owned());
        Self {
            rules: Arc::new(Rules {
                denied: self.rules.denied.clone(),
                allowed,
            }),
        }
    }

    /// Whether a place is off limits. For code that walks a granted folder: the grant covers
    /// what is inside, except the data folder if the user picked a folder above it.
    ///
    /// `real_path` must have all links followed, as [`GrantedPath::real_path`] and
    /// `std::fs::canonicalize` give it.
    pub fn is_denied(&self, real_path: &Path) -> bool {
        self.rules.is_denied(real_path)
    }

    /// Asks for one file to read.
    pub fn open_file(&self, window: window::Id, dialog: Dialog) -> Task<Picked> {
        let rules = self.rules.clone();
        window::run(window, move |parent| dialog.build(parent).pick_file()).then(move |pending| {
            let rules = rules.clone();
            Task::perform(pending, move |file| {
                rules.judge(file.map(|file| file.path().to_owned()), Access::Read)
            })
        })
    }

    /// What the dialog of [`Self::open_file`] would answer if the user chose this file.
    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn as_if_chosen(&self, path: &Path) -> Picked {
        self.rules.judge(Some(path.to_owned()), Access::Read)
    }

    /// What the dialog of [`Self::save_file`] would answer if the user chose this file.
    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn as_if_saved(&self, path: &Path) -> Picked {
        self.rules.judge(Some(path.to_owned()), Access::Write)
    }

    /// Asks for one folder to read.
    pub fn open_folder(&self, window: window::Id, dialog: Dialog) -> Task<Picked> {
        let rules = self.rules.clone();
        window::run(window, move |parent| dialog.build(parent).pick_folder()).then(move |pending| {
            let rules = rules.clone();
            Task::perform(pending, move |folder| {
                rules.judge(folder.map(|folder| folder.path().to_owned()), Access::Read)
            })
        })
    }

    /// Asks where to write a file. The dialog itself asks before replacing an existing file.
    pub fn save_file(&self, window: window::Id, dialog: Dialog) -> Task<Picked> {
        let rules = self.rules.clone();
        window::run(window, move |parent| dialog.build(parent).save_file()).then(move |pending| {
            let rules = rules.clone();
            Task::perform(pending, move |file| {
                rules.judge(file.map(|file| file.path().to_owned()), Access::Write)
            })
        })
    }

    /// What the dialog for a new file would return for this place. Tests have no dialog.
    #[cfg(any(test, feature = "testkit"))]
    pub fn chosen(&self, path: &Path) -> Picked {
        self.rules.judge(Some(path.to_owned()), Access::Write)
    }

    /// A file or folder was dropped on the window. Only counts while the Import dialog is open;
    /// everywhere else a drop is ignored and this returns `None`. iced sends one event per
    /// dropped file and no position, so the whole dialog is the target.
    pub fn dropped(&self, event: &window::Event, import_dialog_open: bool) -> Option<Task<Picked>> {
        let window::Event::FileDropped(path) = event else {
            return None;
        };
        if !import_dialog_open {
            return None;
        }
        let rules = self.rules.clone();
        let path = path.clone();
        // Looking up the real place can wait for a slow disk, so not on the UI thread.
        Some(Task::perform(
            async move { rules.judge(Some(path), Access::Read) },
            |picked| picked,
        ))
    }
}

impl Rules {
    fn is_denied(&self, real: &Path) -> bool {
        let inside = |folders: &[PathBuf]| {
            folders
                .iter()
                .any(|folder| real.starts_with(real_place(folder)) || real.starts_with(folder))
        };
        inside(&self.denied) && !inside(&self.allowed)
    }

    fn judge(&self, chosen: Option<PathBuf>, access: Access) -> Picked {
        let Some(path) = chosen else {
            return Picked::Cancelled;
        };
        let real = match real_path(&path, access) {
            Ok(real) => real,
            Err(error) => return Picked::Refused(Refusal::Unreachable(error.kind())),
        };
        if self.is_denied(&real) {
            return Picked::Refused(Refusal::AppData);
        }
        Picked::Granted(GrantedPath { path, real, access })
    }
}

/// How many links in a row a save target may go through before it is refused.
const LINK_HOPS: u8 = 8;

/// The place a path really points to. A file that is about to be written need not exist, but
/// its folder must.
fn real_path(path: &Path, access: Access) -> io::Result<PathBuf> {
    match path.canonicalize() {
        Err(error) if access == Access::Write && error.kind() == io::ErrorKind::NotFound => {
            new_file_place(path, LINK_HOPS)
        }
        other => other,
    }
}

/// Where a write to `path` would make the file, given that nothing is there yet.
///
/// The name itself can be a link that points to nothing. Writing to it makes the file where
/// the link points, so that place is the real one, not the place of the link.
fn new_file_place(path: &Path, hops: u8) -> io::Result<PathBuf> {
    let not_found = || io::Error::from(io::ErrorKind::NotFound);
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(not_found());
    };
    let folder = folder.canonicalize()?;
    let place = folder.join(name);
    let Ok(target) = std::fs::read_link(&place) else {
        // No link: a new file in an existing folder.
        return Ok(place);
    };
    if hops == 0 {
        return Err(not_found());
    }
    // A relative link counts from the folder it lies in.
    let target = folder.join(target);
    match target.canonicalize() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => new_file_place(&target, hops - 1),
        other => other,
    }
}

/// The real place of a folder of the rules, also when it does not exist yet: the part that
/// exists is looked up, the rest keeps its name.
fn real_place(path: &Path) -> PathBuf {
    let mut missing = Vec::new();
    let mut existing = path;
    loop {
        if let Ok(mut real) = existing.canonicalize() {
            real.extend(missing.iter().rev());
            return real;
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name);
                existing = parent;
            }
            _ => return path.to_owned(),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A folder of its own for one test, removed at the end.
    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let name = format!(
                "{}-grant-test-{}-{}",
                api_core::app::APP_ID,
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let path = std::env::temp_dir().join(name);
            fs::create_dir_all(&path).unwrap();
            Self(path.canonicalize().unwrap())
        }

        fn folder(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(&path).unwrap();
            path
        }

        fn file(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"{}").unwrap();
            path
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn grants(temp: &Temp) -> Grants {
        Grants::new(&temp.folder("data"))
    }

    fn judge(grants: &Grants, path: &Path, access: Access) -> Picked {
        grants.rules.judge(Some(path.to_owned()), access)
    }

    #[test]
    fn closing_the_dialog_grants_nothing() {
        let temp = Temp::new();
        assert_eq!(
            grants(&temp).rules.judge(None, Access::Read),
            Picked::Cancelled
        );
        assert_eq!(Picked::Cancelled.granted(), None);
    }

    #[test]
    fn a_chosen_file_is_granted_for_reading_with_its_real_place() {
        let temp = Temp::new();
        let file = temp.file("docs/collection.json");
        let picked = judge(&grants(&temp), &file, Access::Read);
        let granted = picked.granted().expect("granted");
        assert_eq!(granted.path(), file);
        assert_eq!(granted.real_path(), file);
        assert_eq!(granted.access(), Access::Read);
        assert_eq!(granted.file_name(), "collection.json");
    }

    #[test]
    fn the_data_folder_is_never_granted() {
        let temp = Temp::new();
        let grants = grants(&temp);
        let database = temp.file("data/app.sqlite");
        let refused = Picked::Refused(Refusal::AppData);
        assert_eq!(judge(&grants, &database, Access::Read), refused);
        assert_eq!(judge(&grants, &database, Access::Write), refused);
        assert_eq!(judge(&grants, &temp.0.join("data"), Access::Read), refused);
        // A new file there is refused too, although it does not exist yet.
        let new = temp.0.join("data").join("export.json");
        assert_eq!(judge(&grants, &new, Access::Write), refused);
        // A folder that only starts with the same letters is somewhere else.
        let neighbour = temp.file("data-backup/app.sqlite");
        assert!(judge(&grants, &neighbour, Access::Read).granted().is_some());
        assert!(!Refusal::AppData.message().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_into_the_data_folder_is_seen_through() {
        let temp = Temp::new();
        let grants = grants(&temp);
        let database = temp.file("data/app.sqlite");
        let link = temp.0.join("innocent.json");
        std::os::unix::fs::symlink(&database, &link).unwrap();
        assert_eq!(
            judge(&grants, &link, Access::Read),
            Picked::Refused(Refusal::AppData)
        );
        // Writing through a linked folder ends in the data folder as well.
        let folder_link = temp.0.join("shortcut");
        std::os::unix::fs::symlink(temp.0.join("data"), &folder_link).unwrap();
        assert_eq!(
            judge(&grants, &folder_link.join("new.json"), Access::Write),
            Picked::Refused(Refusal::AppData)
        );
        // A link to an ordinary file is fine, and the real place is recorded.
        let plain = temp.file("plain.json");
        let alias = temp.0.join("alias.json");
        std::os::unix::fs::symlink(&plain, &alias).unwrap();
        let granted = judge(&grants, &alias, Access::Read).granted().unwrap();
        assert_eq!(granted.path(), alias);
        assert_eq!(granted.real_path(), plain);
    }

    #[test]
    fn the_built_in_working_folder_is_the_one_exception() {
        let temp = Temp::new();
        let working = temp.folder("data/files");
        let grants = grants(&temp).allowing(&working);
        let inside = temp.file("data/files/body.bin");
        assert!(judge(&grants, &inside, Access::Read).granted().is_some());
        assert!(!grants.is_denied(&inside));
        let database = temp.file("data/app.sqlite");
        assert_eq!(
            judge(&grants, &database, Access::Read),
            Picked::Refused(Refusal::AppData)
        );
        assert!(grants.is_denied(&database));
    }

    #[test]
    fn a_folder_above_the_data_folder_is_granted_but_the_data_folder_stays_denied() {
        let temp = Temp::new();
        let grants = grants(&temp);
        let granted = judge(&grants, &temp.0, Access::Read).granted().unwrap();
        assert_eq!(granted.real_path(), temp.0);
        let database = temp.file("data/app.sqlite");
        assert!(grants.is_denied(&database));
        assert!(!grants.is_denied(&temp.file("other.json")));
    }

    #[test]
    fn a_save_target_may_be_new_but_its_folder_must_exist() {
        let temp = Temp::new();
        let grants = grants(&temp);
        let new = temp.folder("exports").join("collection.json");
        let granted = judge(&grants, &new, Access::Write).granted().unwrap();
        assert_eq!(granted.access(), Access::Write);
        assert_eq!(granted.real_path(), new);
        assert!(!new.exists(), "granting writes nothing");

        let nowhere = temp.0.join("missing").join("collection.json");
        assert_eq!(
            judge(&grants, &nowhere, Access::Write),
            Picked::Refused(Refusal::Unreachable(io::ErrorKind::NotFound))
        );
        // A file to read must exist.
        assert_eq!(
            judge(&grants, &new, Access::Read),
            Picked::Refused(Refusal::Unreachable(io::ErrorKind::NotFound))
        );
    }

    #[test]
    fn a_drop_only_counts_while_the_import_dialog_is_open() {
        let temp = Temp::new();
        let grants = grants(&temp);
        let dropped = window::Event::FileDropped(temp.file("dropped.json"));
        assert!(grants.dropped(&dropped, false).is_none());
        assert!(grants.dropped(&dropped, true).is_some());
        // Other window events are no drops, whatever is open.
        let hovered = window::Event::FileHovered(temp.file("hovered.json"));
        assert!(grants.dropped(&hovered, true).is_none());
        assert!(
            grants
                .dropped(&window::Event::FilesHoveredLeft, true)
                .is_none()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_data_folder_that_is_made_later_or_reached_through_a_link_is_still_denied() {
        // The rules are made at start-up, before the store has created its folder, and the
        // way to it goes through a link (as /var and /tmp do on macOS, /home on some Linux).
        let temp = Temp::new();
        let real_home = temp.folder("disk/home");
        let home = temp.0.join("home");
        std::os::unix::fs::symlink(&real_home, &home).unwrap();
        let data = home.join("app-data");
        let grants = Grants::new(&data).allowing(&data.join("files"));
        assert!(!data.exists());

        fs::create_dir_all(data.join("files")).unwrap();
        fs::write(data.join("app.sqlite"), b"db").unwrap();
        fs::write(data.join("files/body.bin"), b"body").unwrap();
        let refused = Picked::Refused(Refusal::AppData);
        // Through the link and by the real name.
        assert_eq!(
            judge(&grants, &data.join("app.sqlite"), Access::Read),
            refused
        );
        assert_eq!(
            judge(
                &grants,
                &real_home.join("app-data/app.sqlite"),
                Access::Read
            ),
            refused
        );
        assert_eq!(
            judge(&grants, &data.join("export.json"), Access::Write),
            refused
        );
        assert_eq!(judge(&grants, &data, Access::Read), refused);
        assert!(grants.is_denied(&real_home.join("app-data/app.sqlite")));
        // The working folder inside it stays the exception.
        let inside = data.join("files/body.bin");
        assert!(judge(&grants, &inside, Access::Read).granted().is_some());
        // A folder next to it is not caught.
        let other = temp.file("disk/home/notes.json");
        assert!(judge(&grants, &other, Access::Read).granted().is_some());
    }

    #[test]
    fn a_file_may_not_be_saved_where_the_data_folder_will_be() {
        let temp = Temp::new();
        let data = temp.0.join("not-yet");
        let grants = Grants::new(&data);
        assert_eq!(
            judge(&grants, &data, Access::Write),
            Picked::Refused(Refusal::AppData)
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_save_target_that_is_a_dead_link_is_followed_before_it_is_granted() {
        // Writing to a link writes where the link points, also when nothing is there yet.
        let temp = Temp::new();
        let grants = grants(&temp);
        let link = temp.folder("desktop").join("export.json");
        std::os::unix::fs::symlink(temp.0.join("data/keys.json"), &link).unwrap();
        assert!(!link.exists(), "the link points to nothing");
        assert_eq!(
            judge(&grants, &link, Access::Write),
            Picked::Refused(Refusal::AppData)
        );
        // The same with a relative link and one more hop.
        let hop = temp.0.join("desktop/hop.json");
        std::os::unix::fs::symlink("../data/keys.json", &hop).unwrap();
        let first = temp.0.join("desktop/first.json");
        std::os::unix::fs::symlink("hop.json", &first).unwrap();
        assert_eq!(
            judge(&grants, &first, Access::Write),
            Picked::Refused(Refusal::AppData)
        );
        // A dead link to a harmless place is granted, with the place the write will reach.
        let fine = temp.0.join("desktop/fine.json");
        std::os::unix::fs::symlink(temp.0.join("desktop/target.json"), &fine).unwrap();
        let granted = judge(&grants, &fine, Access::Write).granted().unwrap();
        assert_eq!(granted.path(), fine);
        assert_eq!(granted.real_path(), temp.0.join("desktop/target.json"));
        // Links in a circle end in a refusal, not in an endless loop.
        let a = temp.0.join("desktop/a.json");
        let b = temp.0.join("desktop/b.json");
        std::os::unix::fs::symlink(&b, &a).unwrap();
        std::os::unix::fs::symlink(&a, &b).unwrap();
        assert!(matches!(
            judge(&grants, &a, Access::Write),
            Picked::Refused(Refusal::Unreachable(_))
        ));
    }

    #[test]
    fn another_spelling_of_the_data_folder_is_no_way_in() {
        let temp = Temp::new();
        let grants = grants(&temp);
        let database = temp.file("data/app.sqlite");
        let refused = Picked::Refused(Refusal::AppData);
        // Detours through other folders.
        temp.folder("other");
        for detour in [
            "other/../data/app.sqlite",
            "./data/./app.sqlite",
            "data//app.sqlite",
        ] {
            assert_eq!(
                judge(&grants, &temp.0.join(detour), Access::Read),
                refused,
                "{detour}"
            );
        }
        assert_eq!(
            judge(
                &grants,
                &temp.0.join("other/../data/new.json"),
                Access::Write
            ),
            refused
        );
        // On a disk that ignores case (the default on macOS and Windows) capitals are the same
        // file. On a disk that keeps case apart there is no such file at all.
        let shouting = temp.0.join("DATA").join("APP.SQLITE");
        if shouting.exists() {
            assert_eq!(judge(&grants, &shouting, Access::Read), refused);
            assert_eq!(
                judge(&grants, &temp.0.join("DATA/new.json"), Access::Write),
                refused
            );
        } else {
            assert!(judge(&grants, &shouting, Access::Read).granted().is_none());
        }
        assert!(database.exists());
    }

    #[test]
    fn hostile_paths_are_refused_without_a_panic() {
        let temp = Temp::new();
        let grants = grants(&temp);
        let long = "x".repeat(5000);
        let odd: Vec<PathBuf> = vec![
            PathBuf::new(),
            PathBuf::from("."),
            PathBuf::from(".."),
            PathBuf::from("/"),
            PathBuf::from("relative.json"),
            PathBuf::from("with\0nul.json"),
            temp.0.join("with\0nul.json"),
            temp.0.join(&long),
            temp.0.join("missing").join("..").join("x.json"),
            temp.0.join("..").join(".."),
            temp.0.join("emoji-🙂-漢.json"),
            temp.0.join("data").join(".."),
        ];
        for path in &odd {
            for access in [Access::Read, Access::Write] {
                match judge(&grants, path, access) {
                    // Whatever is granted lies outside the data folder for real.
                    Picked::Granted(granted) => {
                        assert!(!grants.is_denied(granted.real_path()), "{path:?}");
                        assert_eq!(granted.path(), path);
                        let _ = granted.file_name();
                    }
                    Picked::Refused(refusal) => assert!(!refusal.message().is_empty()),
                    Picked::Cancelled => panic!("{path:?} was not cancelled"),
                }
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            // Not UTF-8: still a file, and its name can be shown.
            let name = std::ffi::OsString::from_vec(vec![b'a', 0xff, b'.', b'j']);
            let path = temp.0.join(name);
            if fs::write(&path, b"{}").is_ok() {
                let granted = judge(&grants, &path, Access::Read).granted().unwrap();
                assert!(granted.file_name().starts_with('a'));
            }
        }
    }

    #[test]
    fn file_name_endings_are_cleaned_before_the_system_sees_them() {
        // AppKit raises an exception for an empty list of endings, which would end the app.
        let cleaned = |endings: &[&str]| Filter::new("Any", endings).usable_extensions();
        assert_eq!(
            cleaned(&["json", ".yaml", "*.yml", "*", "", " ", "tar.gz"]),
            ["json", "yaml", "yml", "tar.gz"]
        );
        assert!(cleaned(&[]).is_empty());
        assert!(cleaned(&["", "*", "."]).is_empty());
        let dialog = Dialog::titled("Import")
            .filter(Filter::new("Nothing", &[]))
            .filter(Filter::new("JSON", &[".json"]))
            .filter(Filter::new("Stars", &["*"]));
        assert_eq!(
            dialog.usable_filters(),
            [("JSON".to_owned(), vec!["json".to_owned()])]
        );
        assert!(Dialog::default().usable_filters().is_empty());
    }

    #[test]
    fn a_dialog_is_described_before_it_opens() {
        let dialog = Dialog::titled("Import")
            .starting_in("/tmp")
            .named("collection.json")
            .filter(Filter::new("JSON", &["json"]));
        assert_eq!(dialog.title.as_deref(), Some("Import"));
        assert_eq!(dialog.directory.as_deref(), Some(Path::new("/tmp")));
        assert_eq!(dialog.file_name.as_deref(), Some("collection.json"));
        assert_eq!(dialog.filters, [Filter::new("JSON", &["json"])]);
        assert_eq!(Dialog::default().title, None);
    }
}
