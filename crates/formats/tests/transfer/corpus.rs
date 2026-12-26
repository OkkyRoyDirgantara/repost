//! The collections of the technical trials: 390 from GitHub with different licences, and test
//! files of Postman, Newman and JSON parsers. They are not needed to work on the app, so these
//! tests only run when somebody asks for them. `TRANSFER_FOLDER` names a folder with other files.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use api_formats::folder::{FolderLimits, scan};
use api_formats::import::{Content, ImportError};

use crate::round_trip::{check_file, through_the_store};
use crate::{crate_dir, differences, json_files, read_file};

pub fn files() -> Vec<PathBuf> {
    if let Some(folder) = std::env::var_os("TRANSFER_FOLDER") {
        return json_files(&PathBuf::from(folder));
    }
    let spikes = crate_dir().join("../../spikes");
    let mut files = json_files(&spikes.join("u1-isolation/survey/corpus"));
    files.extend(json_files(&spikes.join("u5-store/corpus")));
    assert!(files.len() > 500, "only {} files", files.len());
    files
}

/// Every file is read, shown, sent through the store and written again.
#[test]
#[ignore = "cargo test --release -p api-formats --test transfer -- --ignored --nocapture real_files"]
fn real_files_come_out_as_they_went_in() {
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut count = |kind: &str| *kinds.entry(kind.to_owned()).or_default() += 1;
    let mut docs = Vec::new();
    let started = Instant::now();
    for path in files() {
        match read_file(&path) {
            Ok(import) => {
                count(import.label());
                let bytes = std::fs::read(&path).unwrap();
                let text = api_core::json::decode(&bytes).text.into_owned();
                if let Content::Curl(_) = import.content {
                    continue;
                }
                let mut original = crate::parse(&text);
                // An answer of the API of Postman has a member around the file.
                if let Some(inside) = original.get("collection") {
                    original = inside.clone();
                }
                if let Some(doc) = check_file(&path, &original, import) {
                    docs.push((path, doc));
                }
            }
            Err(ImportError::Unsupported(kind)) => count(&format!("{kind:?}")),
            Err(ImportError::Json(_)) => count("broken JSON"),
            Err(ImportError::Shape { path: place, .. }) => {
                println!("wrong shape at {place}: {}", path.display());
                count("wrong shape");
            }
            Err(error) => count(&error.code().to_string()),
        }
    }
    println!("{kinds:#?}\nread and written in {:?}", started.elapsed());

    let started = Instant::now();
    for docs in docs.chunks(50) {
        let back = through_the_store(docs.iter().map(|(_, doc)| doc.clone()).collect());
        for ((path, doc), back) in docs.iter().zip(back) {
            let mut changed = differences(doc, &back);
            changed.retain(|path| path != "info.schema");
            assert!(changed.is_empty(), "{}: {changed:?}", path.display());
        }
    }
    println!(
        "{} collections through the store in {:?}",
        docs.len(),
        started.elapsed()
    );
}

/// What a person sees in the dialog for these files.
#[test]
#[ignore = "cargo test --release -p api-formats --test transfer -- --ignored --nocapture previews_of_real_files"]
fn previews_of_real_files_are_complete() {
    let mut warnings: BTreeMap<&str, usize> = BTreeMap::new();
    let mut slowest = (std::time::Duration::ZERO, PathBuf::new());
    for path in files() {
        let Ok(import) = read_file(&path) else {
            continue;
        };
        let Content::Collection(file) = import.content else {
            continue;
        };
        let started = Instant::now();
        let preview = file.preview(&Default::default());
        slowest = slowest.max((started.elapsed(), path.clone()));
        assert!(preview.used_variables_complete, "{}", path.display());
        let mut count =
            |name, found: bool| *warnings.entry(name).or_default() += usize::from(found);
        count("collections", true);
        count("with warnings", preview.has_warnings());
        count("ssl off", !preview.ssl_off.is_empty());
        count("proxy", !preview.proxies.is_empty());
        count("certificate", !preview.certificates.is_empty());
        count("attachments", !preview.attachments.is_empty());
        count("inner variables", !preview.inner_variables.is_empty());
        count("auth without form", !preview.auth_without_form.is_empty());
        count("used variables", !preview.used_variables.is_empty());
    }
    println!("{warnings:#?}\nslowest: {slowest:?}");
}

/// The whole folder at once, as when somebody chooses it in the dialog.
#[test]
#[ignore = "cargo test --release -p api-formats --test transfer -- --ignored --nocapture a_folder_of_real_files"]
fn a_folder_of_real_files_is_read() {
    let folder = crate_dir().join("../../spikes/u1-isolation/survey/corpus");
    let limits = FolderLimits {
        files: 100_000,
        bytes: u64::MAX / 2,
        ..FolderLimits::default()
    };
    let started = Instant::now();
    let found = scan(&folder, &limits, &|_| false, &|| false).unwrap();
    let good = found
        .files
        .iter()
        .filter(|file| file.result.is_ok())
        .count();
    println!(
        "{} files, {good} good, {} others, {} links, {:?}, {:?}",
        found.files.len(),
        found.others,
        found.links,
        found.stopped,
        started.elapsed()
    );
    assert!(good > 300);
}
