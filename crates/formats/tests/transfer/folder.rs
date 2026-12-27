//! All files of a folder.

use std::cell::Cell;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use api_formats::folder::{FolderImport, FolderLimits, ScanError, Stop, scan};
use api_formats::import::{ImportError, Limits, Unsupported};

use crate::v2_1;

const ENVIRONMENT: &str = r#"{"name":"E","values":[],"_postman_variable_scope":"environment"}"#;

struct Folder(tempfile::TempDir);

impl Folder {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn at(&self, path: &str) -> PathBuf {
        self.0.path().join(path)
    }

    fn write(&self, path: &str, content: &str) {
        let path = self.at(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn scan(&self, limits: &FolderLimits) -> FolderImport {
        scan(self.0.path(), limits, &|_| false, &|| false).unwrap()
    }
}

/// The paths and what was found there.
fn found(import: &FolderImport) -> Vec<(String, &'static str)> {
    let label = |result: &Result<api_formats::import::Import, ImportError>| match result {
        Ok(import) => import.label(),
        Err(ImportError::Json(_)) => "broken",
        Err(ImportError::Unsupported(_)) => "unsupported",
        Err(ImportError::TooLarge { .. }) => "too large",
        Err(_) => "error",
    };
    let files = import.files.iter();
    files
        .map(|file| {
            let path = file.path.display().to_string();
            (
                path.replace(std::path::MAIN_SEPARATOR, "/"),
                label(&file.result),
            )
        })
        .collect()
}

#[test]
fn every_json_file_has_its_own_result() {
    let folder = Folder::new();
    folder.write("b.json", &v2_1("", "[]"));
    folder.write("a/deep/er/E.JSON", ENVIRONMENT);
    folder.write("a/broken.json", "{\n\"info\": oops}");
    folder.write("a/empty.json", "");
    folder.write("a/wrong.json", &v2_1("", "[1]"));
    folder.write("c/v1.json", r#"{"id":"1","order":[],"requests":[]}"#);
    folder.write("package.json", r#"{"name":"x","dependencies":{}}"#);
    folder.write("list.json", "[1,2]");
    folder.write("api.json", r#"{"openapi":"3.0.0"}"#);
    folder.write("notes.txt", ENVIRONMENT);
    folder.write("v3/a.yaml", "$kind: collection\n");
    folder.write("v3/b.yml", "# comment\n$kind: http-request\n");
    folder.write("v3/c.yaml", "name: something else\n");

    let import = folder.scan(&FolderLimits::default());
    assert_eq!(
        found(&import),
        [
            ("a/broken.json".to_owned(), "broken"),
            ("a/deep/er/E.JSON".to_owned(), "Environment"),
            ("a/empty.json".to_owned(), "error"),
            ("a/wrong.json".to_owned(), "error"),
            ("b.json".to_owned(), "Collection v2.1"),
            ("c/v1.json".to_owned(), "unsupported"),
        ]
    );
    assert_eq!((import.others, import.yaml_v3, import.links), (3, 2, 0));
    assert_eq!((import.closed.len(), import.stopped), (0, None));
    let broken = import.files[0].result.as_ref().unwrap_err();
    assert_eq!(broken.position(), Some((2, 9)));
    assert_eq!(import.files[1].bytes, ENVIRONMENT.len() as u64);
}

#[cfg(unix)]
#[test]
fn links_are_counted_and_not_followed() {
    use std::os::unix::fs::symlink;

    let outside = Folder::new();
    outside.write("secret.json", ENVIRONMENT);
    let folder = Folder::new();
    folder.write("a.json", ENVIRONMENT);
    symlink(outside.at("secret.json"), folder.at("link.json")).unwrap();
    symlink(outside.at(""), folder.at("outside")).unwrap();
    // A circle.
    symlink(folder.at(""), folder.at("again")).unwrap();
    symlink("nowhere", folder.at("broken.json")).unwrap();

    let import = folder.scan(&FolderLimits::default());
    assert_eq!(found(&import), [("a.json".to_owned(), "Environment")]);
    assert_eq!(import.links, 4);

    // The folder itself can be reached through a link: the user chose it.
    let entry = Folder::new();
    symlink(folder.at(""), entry.at("way")).unwrap();
    let import = scan(
        &entry.at("way"),
        &FolderLimits::default(),
        &|_| false,
        &|| false,
    )
    .unwrap();
    assert_eq!(import.files.len(), 1);
}

#[cfg(unix)]
#[test]
fn a_closed_folder_does_not_stop_the_others() {
    use std::os::unix::fs::PermissionsExt;

    let folder = Folder::new();
    folder.write("a/x.json", ENVIRONMENT);
    folder.write("closed/y.json", ENVIRONMENT);
    folder.write("b/no.json", ENVIRONMENT);
    let mode = |path: &str, mode: u32| {
        fs::set_permissions(folder.at(path), fs::Permissions::from_mode(mode)).unwrap();
    };
    mode("closed", 0o000);
    mode("b/no.json", 0o000);
    // It has the right ending but is no file at all.
    let made = std::process::Command::new("mkfifo")
        .arg(folder.at("pipe.json"))
        .status()
        .unwrap();
    assert!(made.success());
    let import = folder.scan(&FolderLimits::default());
    mode("closed", 0o700);

    assert_eq!(import.closed, [PathBuf::from("closed")]);
    assert_eq!(import.files.len(), 2);
    assert_eq!(
        import.files[0].result.as_ref().unwrap().label(),
        "Environment"
    );
    let unreadable = import.files[1].result.as_ref().unwrap_err();
    assert_eq!(*unreadable, ImportError::Read(ErrorKind::PermissionDenied));
}

#[test]
fn places_that_are_off_limits_are_never_opened() {
    let folder = Folder::new();
    folder.write("mine/a.json", ENVIRONMENT);
    folder.write("app-data/b.json", ENVIRONMENT);
    folder.write("mine/no.json", ENVIRONMENT);
    let top = folder.at("").canonicalize().unwrap();
    let denied = |path: &Path| path.starts_with(top.join("app-data")) || path.ends_with("no.json");
    let import = scan(&top, &FolderLimits::default(), &denied, &|| false).unwrap();
    assert_eq!(found(&import), [("mine/a.json".to_owned(), "Environment")]);
    assert_eq!(import.closed, [PathBuf::from("app-data")]);

    let inside = scan(
        &top.join("app-data"),
        &FolderLimits::default(),
        &denied,
        &|| false,
    );
    assert_eq!(inside.unwrap_err(), ScanError::OffLimits);
}

#[test]
fn limits_end_the_search_and_say_so() {
    let folder = Folder::new();
    for name in ["1.json", "2.json", "3.json", "z/4.json"] {
        folder.write(name, ENVIRONMENT);
    }
    let size = ENVIRONMENT.len() as u64;
    let all = FolderLimits {
        files: 4,
        bytes: 4 * size,
        entries: 5,
        values: 100,
        file: Limits::default(),
    };
    let import = folder.scan(&all);
    assert_eq!((import.files.len(), import.stopped), (4, None));

    // The files at the top come first.
    let import = folder.scan(&FolderLimits { files: 3, ..all });
    assert_eq!(
        (import.files.len(), import.stopped),
        (3, Some(Stop::Files(3)))
    );
    let import = folder.scan(&FolderLimits {
        bytes: 4 * size - 1,
        ..all
    });
    assert_eq!(
        (import.files.len(), import.stopped),
        (3, Some(Stop::Bytes(4 * size - 1)))
    );
    let import = folder.scan(&FolderLimits { entries: 4, ..all });
    assert_eq!(
        (import.files.len(), import.stopped),
        (3, Some(Stop::Entries(4)))
    );

    // An environment has 4 values. An empty list counts as if it had one more.
    let import = folder.scan(&FolderLimits { values: 19, ..all });
    assert_eq!(
        (import.files.len(), import.stopped),
        (3, Some(Stop::Values(19)))
    );
    assert_eq!(
        folder.scan(&FolderLimits { values: 20, ..all }).stopped,
        None
    );

    // Which files are read does not depend on the order in which the system lists them.
    let many = Folder::new();
    for index in (0..40).rev() {
        many.write(&format!("{index:02}.json"), ENVIRONMENT);
    }
    let import = many.scan(&FolderLimits {
        files: 10,
        values: 1_000,
        entries: 100,
        bytes: 40 * size,
        ..all
    });
    let first: Vec<String> = found(&import).into_iter().map(|(name, _)| name).collect();
    let expected: Vec<String> = (0..10).map(|index| format!("{index:02}.json")).collect();
    assert_eq!(first, expected);

    // One file that is too large is listed, and the others are still read.
    folder.write("2.json", &format!("{ENVIRONMENT}{}", " ".repeat(100)));
    let file = Limits {
        bytes: size,
        ..Limits::default()
    };
    let import = folder.scan(&FolderLimits { file, ..all });
    let labels: Vec<&str> = found(&import).into_iter().map(|(_, label)| label).collect();
    assert_eq!(
        labels,
        ["Environment", "too large", "Environment", "Environment"]
    );
    assert_eq!(
        Stop::Files(2_000).to_string(),
        "Only the first 2,000 JSON files were read."
    );
}

#[test]
fn a_search_can_be_cancelled() {
    let folder = Folder::new();
    for index in 0..10 {
        folder.write(&format!("{index}.json"), ENVIRONMENT);
    }
    let asked = Cell::new(0);
    let cancelled = || {
        asked.set(asked.get() + 1);
        asked.get() > 3
    };
    let stopped = scan(
        folder.0.path(),
        &FolderLimits::default(),
        &|_| false,
        &cancelled,
    );
    assert_eq!(stopped.unwrap_err(), ScanError::Cancelled);
    assert_eq!(asked.get(), 4);
}

#[test]
fn a_folder_that_is_not_there_is_an_error() {
    let folder = Folder::new();
    folder.write("file.json", ENVIRONMENT);
    let error = |path: &str| {
        scan(
            &folder.at(path),
            &FolderLimits::default(),
            &|_| false,
            &|| false,
        )
        .unwrap_err()
    };
    assert_eq!(error("missing"), ScanError::Unreadable(ErrorKind::NotFound));
    assert_eq!(
        error("file.json"),
        ScanError::Unreadable(ErrorKind::NotADirectory)
    );
    assert_eq!(
        error("missing").to_string(),
        "This folder is no longer there."
    );
}

#[test]
fn the_official_files_are_all_found() {
    let folder = crate::crate_dir().join("../store/tests/fixtures/official");
    let import = scan(&folder, &FolderLimits::default(), &|_| false, &|| false).unwrap();
    assert_eq!(
        import.files.len() + import.others,
        crate::official_files().len()
    );
    let is_v1 = |result: &Result<_, ImportError>| {
        matches!(
            result,
            Err(ImportError::Unsupported(Unsupported::CollectionV1))
        )
    };
    for file in &import.files {
        assert!(file.result.is_ok() || is_v1(&file.result), "{file:?}");
    }
}
