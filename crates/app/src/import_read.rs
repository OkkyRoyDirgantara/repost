//! What the Import dialog does away from the UI thread: reading files, and putting into words
//! what is in them and what to check first (ui-spec section 9).

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use api_formats::curl_request::CurlImport;
use api_formats::folder::{self, FolderImport, FolderLimits};
use api_formats::import::{self, Content, Import, Limits};
use api_formats::preview::{Host, Listed, Place, Preview, SecretNames};
use api_formats::variables::{FileScope, VariableFile};
use api_ui_kit::icon as icons;

use crate::grant::{GrantedPath, Grants};
use crate::private::Hidden;
use crate::words;

/// Names of variables that one line lists before it says how many more there are.
const MOST_NAMES: usize = 5;
/// Hosts that a warning lists.
const MOST_HOSTS: usize = 5;

/// What the user gave to the dialog.
#[derive(Debug, Clone)]
pub enum Source {
    Text(Hidden<String>),
    Path(GrantedPath),
}

/// A value that is taken once. Messages are cloned, and what was read can be many megabytes.
#[derive(Debug)]
pub struct Once<T>(Arc<Mutex<Option<T>>>);

impl<T> Once<T> {
    pub fn new(value: T) -> Self {
        Self(Arc::new(Mutex::new(Some(value))))
    }

    pub fn take(&self) -> Option<T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

impl<T> Clone for Once<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

/// Something to know before the import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub code: char,
    pub title: String,
    pub detail: String,
}

/// One file, or the pasted text.
pub struct FoundFile {
    /// The path inside the folder. Empty for a pasted text and for a file of its own.
    pub path: String,
    pub name: String,
    /// "Collection v2.1 · 3 folders, 14 requests, 6 scripts".
    pub facts: String,
    pub warnings: Vec<Warning>,
    /// Or why it can't be imported.
    pub content: Result<Import, String>,
}

pub struct Found {
    pub files: Vec<FoundFile>,
    /// What else was in the folder.
    pub notes: Vec<String>,
    /// It was a folder: every file has a line, also when there is only one.
    pub is_folder: bool,
}

/// `1 folder`, `14 requests`.
pub fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

/// Names one after the other, and how many are left out.
pub fn names<'a>(all: impl IntoIterator<Item = &'a str>) -> String {
    let mut all = all.into_iter();
    let first: Vec<String> = all.by_ref().take(MOST_NAMES).map(words::name).collect();
    let rest = all.count();
    let mut text = first.join(", ");
    if rest > 0 {
        text += &format!(" and {rest} more");
    }
    text
}

/// Reads what the user chose. `secrets` are the names that hold a secret now.
pub fn read(
    source: &Source,
    grants: &Grants,
    secrets: &SecretNames,
    cancelled: &AtomicBool,
) -> Result<Found, String> {
    let limits = Limits::default();
    let one = |path: String, content: Result<Import, String>| Found {
        files: vec![describe(path, content, secrets)],
        notes: Vec::new(),
        is_folder: false,
    };
    match source {
        Source::Text(text) => {
            let content = import::from_text(text, &limits).map_err(|error| error.to_string())?;
            Ok(one(String::new(), Ok(content)))
        }
        Source::Path(path) if path.real_path().is_dir() => {
            let stop = || cancelled.load(Ordering::Relaxed);
            let is_denied = |place: &std::path::Path| grants.is_denied(place);
            let limits = FolderLimits::default();
            let found = folder::scan(path.real_path(), &limits, &is_denied, &stop)
                .map_err(|error| error.to_string())?;
            of_folder(found, secrets)
        }
        Source::Path(path) => {
            let content = import::from_file(path.real_path(), &limits);
            let content = content.map_err(|error| format!("{}: {error}", path.file_name()))?;
            Ok(one(path.file_name(), Ok(content)))
        }
    }
}

fn of_folder(found: FolderImport, secrets: &SecretNames) -> Result<Found, String> {
    let mut notes = Vec::new();
    if let Some(stopped) = found.stopped {
        notes.push(stopped.to_string());
    }
    if found.yaml_v3 > 0 {
        let files = count(found.yaml_v3, "file has", "files have");
        notes.push(format!(
            "{files} the YAML format v3 of Postman, which can't be imported yet."
        ));
    }
    if found.others > 0 {
        let files = count(found.others, "JSON file is", "JSON files are");
        notes.push(format!("{files} not from Postman and left out."));
    }
    if found.links > 0 {
        let links = count(found.links, "link was", "links were");
        notes.push(format!("{links} not followed."));
    }
    if !found.closed.is_empty() {
        let folders = count(found.closed.len(), "folder", "folders");
        notes.push(format!("{folders} could not be opened."));
    }
    if found.files.is_empty() {
        let mut why = "There is nothing from Postman in this folder.".to_owned();
        for note in notes {
            why = format!("{why} {note}");
        }
        return Err(why);
    }
    let files = found.files.into_iter().map(|file| {
        let path = file.title();
        describe(
            path,
            file.result.map_err(|error| error.to_string()),
            secrets,
        )
    });
    Ok(Found {
        files: files.collect(),
        notes,
        is_folder: true,
    })
}

fn describe(path: String, content: Result<Import, String>, secrets: &SecretNames) -> FoundFile {
    let Ok(import) = &content else {
        return FoundFile {
            name: path.clone(),
            path,
            facts: String::new(),
            warnings: Vec::new(),
            content,
        };
    };
    let (counts, mut warnings) = match &import.content {
        Content::Collection(file) => {
            let preview = file.preview(secrets);
            (collection_counts(&preview), check(&preview, secrets))
        }
        Content::Variables(file) => (variable_counts(file), Vec::new()),
        Content::Curl(command) => (command.method().to_owned(), check_curl(command)),
    };
    if import.replaced_bytes {
        warnings.push(Warning {
            code: icons::TRIANGLE_ALERT,
            title: "Some characters can't be read".to_owned(),
            detail: "The file is damaged or has an unknown encoding. They are shown as \u{fffd}."
                .to_owned(),
        });
    }
    let mut facts = import.label().to_owned();
    if !counts.is_empty() {
        facts += &format!(" · {counts}");
    }
    FoundFile {
        name: import.title(),
        path,
        facts,
        warnings,
        content,
    }
}

fn collection_counts(preview: &Preview) -> String {
    let parts = [
        (preview.folders, "folder", "folders"),
        (preview.requests, "request", "requests"),
        (preview.examples, "example", "examples"),
        (preview.scripts, "script", "scripts"),
        (preview.variables, "variable", "variables"),
    ];
    let parts = parts.into_iter().filter(|(number, ..)| *number > 0);
    let parts: Vec<String> = parts.map(|(n, one, many)| count(n, one, many)).collect();
    if parts.is_empty() {
        return "empty".to_owned();
    }
    parts.join(", ")
}

fn variable_counts(file: &VariableFile) -> String {
    let counts = file.counts();
    let mut text = count(counts.total, "variable", "variables");
    if counts.secret > 0 {
        text += &format!(", {} secret", counts.secret);
    }
    text
}

/// The first place of a list and how many more there are: "Users / Get user and 2 more".
fn first_of(place: Option<&Place>, total: usize) -> String {
    let place = place.map(Place::to_string).unwrap_or_default();
    let place = if place.is_empty() {
        "the whole collection".to_owned()
    } else {
        words::name(&place)
    };
    match total.saturating_sub(1) {
        0 => place,
        more => format!("{place} and {more} more"),
    }
}

fn host_text(host: &Host) -> Option<String> {
    match host {
        Host::Name(name) | Host::Open(name) => Some(words::name(name)),
        Host::Missing => None,
    }
}

/// "Check before you import", the most important first.
fn check(preview: &Preview, secrets: &SecretNames) -> Vec<Warning> {
    let mut all = Vec::new();
    let mut add = |code, title: String, detail: String| {
        all.push(Warning {
            code,
            title,
            detail,
        });
    };
    if preview.scripts > 0 {
        let scripts = count(preview.scripts, "script stays", "scripts stay");
        let them = if preview.scripts == 1 { "it" } else { "them" };
        add(
            icons::SHIELD_ALERT,
            format!("{scripts} off until you review {them}"),
            "You can still send requests, but pre-request and post-response scripts will not run."
                .to_owned(),
        );
    }
    for group in &preview.used_variables {
        let secret: Vec<&str> = group
            .variables
            .iter()
            .filter(|variable| variable.secret)
            .map(|variable| variable.name.as_str())
            .collect();
        if secret.is_empty() {
            continue;
        }
        let to = host_text(&group.host).unwrap_or_else(|| "an address without a host".to_owned());
        let in_environment = secret
            .iter()
            .any(|name| secrets.environment.contains(*name));
        let owner = if in_environment {
            "your active environment has"
        } else {
            "your globals have"
        };
        let (uses, them) = if secret.len() == 1 {
            ("this variable", "a secret with the same name")
        } else {
            ("these variables", "secrets with the same names")
        };
        add(
            icons::BRACES,
            format!("{} will be sent to {to}", names(secret)),
            format!("The file uses {uses}, and {owner} {them}."),
        );
    }
    if !preview.ssl_off.is_empty() {
        let off = &preview.ssl_off;
        add(
            icons::TRIANGLE_ALERT,
            format!(
                "SSL verification is off in {}",
                count(off.total, "place", "places")
            ),
            format!(
                "The file sets this for {}. You can turn it back on there.",
                first_of(off.first.first(), off.total)
            ),
        );
    }
    if !preview.attachments.is_empty() {
        let files = &preview.attachments;
        let title = count(
            files.total,
            "attachment needs a file",
            "attachments need a file",
        );
        let place = files.first.first().map(|file| &file.place);
        let them = if files.total == 1 { "it" } else { "them" };
        add(
            icons::UPLOAD,
            title,
            format!(
                "Choose {them} again before you send {}.",
                first_of(place, files.total)
            ),
        );
    }
    let kept =
        |list: usize, one: &str, many: &str| format!("{} of their own", count(list, one, many));
    if !preview.proxies.is_empty() {
        let first = preview.proxies.first.first().map(|proxy| &proxy.place);
        add(
            icons::TRIANGLE_ALERT,
            kept(
                preview.proxies.total,
                "request has a proxy",
                "requests have a proxy",
            ),
            format!(
                "It is kept in {}, but the proxy of the settings is used.",
                first_of(first, preview.proxies.total)
            ),
        );
    }
    if !preview.certificates.is_empty() {
        let list = &preview.certificates;
        let first = list.first.first().map(|certificate| &certificate.place);
        add(
            icons::TRIANGLE_ALERT,
            kept(
                list.total,
                "request has a client certificate",
                "requests have a client certificate",
            ),
            format!(
                "It is kept in {}, but not used.",
                first_of(first, list.total)
            ),
        );
    }
    if !preview.auth_without_form.is_empty() {
        let list = &preview.auth_without_form;
        let kinds: BTreeSet<&str> = list
            .first
            .iter()
            .map(|one| one.auth_type.as_str())
            .collect();
        add(
            icons::LOCK,
            count(
                list.total,
                "authorization can't be edited here yet",
                "authorizations can't be edited here yet",
            ),
            format!("They are kept as they are. Types: {}.", names(kinds)),
        );
    }
    if !preview.inner_variables.is_empty() {
        let list: &Listed<_> = &preview.inner_variables;
        let first = list.first.first().map(|inner| &inner.place);
        add(
            icons::BRACES,
            count(
                list.total,
                "folder or request has variables of its own",
                "folders or requests have variables of their own",
            ),
            format!(
                "They have no effect, as in Postman. Look at {}.",
                first_of(first, list.total)
            ),
        );
    }
    let missing: BTreeSet<&str> = preview
        .used_variables
        .iter()
        .flat_map(|group| &group.variables)
        .filter(|variable| !variable.in_file && !variable.secret)
        .map(|variable| variable.name.as_str())
        .collect();
    if !missing.is_empty() {
        let hosts: Vec<String> = preview
            .used_variables
            .iter()
            .filter_map(|group| {
                let plain = group.variables.iter().filter(|v| !v.in_file && !v.secret);
                let plain: Vec<&str> = plain.map(|variable| variable.name.as_str()).collect();
                let host = match &group.host {
                    Host::Name(name) => words::name(name),
                    _ => return None,
                };
                (!plain.is_empty()).then(|| format!("{} for {host}", names(plain)))
            })
            .take(MOST_HOSTS)
            .collect();
        let used = if hosts.is_empty() {
            names(missing.iter().copied())
        } else {
            hosts.join("; ")
        };
        add(
            icons::BRACES,
            count(
                missing.len(),
                "variable is not in this file",
                "variables are not in this file",
            ),
            format!("{used}. Add them to an environment before you send."),
        );
    }
    if !preview.used_variables_complete {
        add(
            icons::TRIANGLE_ALERT,
            "Not all variables could be checked".to_owned(),
            "The file has too many of them. Look at the address and the authorization of a \
             request before you send it."
                .to_owned(),
        );
    }
    all
}

fn check_curl(command: &CurlImport) -> Vec<Warning> {
    let mut all = Vec::new();
    if !command.unused().is_empty() {
        all.push(Warning {
            code: icons::TRIANGLE_ALERT,
            title: count(
                command.unused().len(),
                "option is not used here",
                "options are not used here",
            ),
            detail: names(command.unused().iter().map(String::as_str)),
        });
    }
    if !command.files().is_empty() {
        let number = command.files().len();
        let them = if number == 1 { "it" } else { "them" };
        all.push(Warning {
            code: icons::UPLOAD,
            title: count(number, "file has to be chosen", "files have to be chosen"),
            detail: format!(
                "A command is no permission to read a file. Choose {them} in the body of the \
                 request."
            ),
        });
    }
    all
}

/// The kinds of variable files, for the texts of the dialog.
pub fn is_globals(file: &VariableFile) -> bool {
    file.scope() == FileScope::Globals
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn collection(items: &str) -> String {
        format!(
            r#"{{"info":{{"name":"Shop","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"}},"item":[{items}]}}"#
        )
    }

    fn found(text: &str, secrets: &SecretNames) -> Found {
        let source = Source::Text(Hidden(text.to_owned()));
        let grants = Grants::new(std::path::Path::new("/nowhere"));
        read(&source, &grants, secrets, &AtomicBool::new(false)).unwrap()
    }

    fn titles(file: &FoundFile) -> Vec<&str> {
        file.warnings.iter().map(|one| one.title.as_str()).collect()
    }

    #[test]
    fn a_collection_is_counted_and_checked() {
        let text = collection(
            r#"{"name":"Users","item":[{"name":"Get","event":[{"listen":"test","script":{"exec":["1"]}}],
            "protocolProfileBehavior":{"strictSSL":false},
            "request":{"method":"GET","url":"https://api.shop.test/{{id}}?k={{apiKey}}"}}]}"#,
        );
        let mut secrets = SecretNames::default();
        secrets.environment.insert("apiKey".to_owned());
        let found = found(&text, &secrets);
        assert!(!found.is_folder);
        let file = &found.files[0];
        assert_eq!(file.name, "Shop");
        assert_eq!(
            file.facts,
            "Collection v2.1 · 1 folder, 1 request, 1 script"
        );
        assert_eq!(
            titles(file),
            [
                "1 script stays off until you review it",
                "apiKey will be sent to api.shop.test",
                "SSL verification is off in 1 place",
                "1 variable is not in this file",
            ]
        );
        assert!(file.warnings[1].detail.contains("active environment"));
        assert!(file.warnings[2].detail.contains("Users / Get"));
        assert!(file.warnings[3].detail.starts_with("id for api.shop.test."));
    }

    #[test]
    fn a_secret_of_the_globals_is_named_as_one() {
        let text = collection(
            r#"{"name":"a","request":{"url":"https://a.test/","header":[{"key":"x","value":"{{t}}"}]}}"#,
        );
        let mut secrets = SecretNames::default();
        secrets.globals.insert("t".to_owned());
        let found = found(&text, &secrets);
        assert!(found.files[0].warnings[0].detail.contains("your globals"));
    }

    #[test]
    fn an_empty_collection_and_a_command_have_their_facts() {
        let none = SecretNames::default();
        let empty = found(&collection(""), &none);
        assert_eq!(empty.files[0].facts, "Collection v2.1 · empty");
        assert!(empty.files[0].warnings.is_empty());

        let command = found("curl https://a.test/up -T big.bin --proxy p:1", &none);
        assert_eq!(command.files[0].facts, "cURL command · PUT");
        assert_eq!(
            titles(&command.files[0]),
            ["1 option is not used here", "1 file has to be chosen"]
        );
    }

    #[test]
    fn a_broken_text_says_where() {
        let source = Source::Text(Hidden("{\n \"a\": }".to_owned()));
        let grants = Grants::new(std::path::Path::new("/nowhere"));
        let none = SecretNames::default();
        let why = read(&source, &grants, &none, &AtomicBool::new(false)).err();
        let why = why.unwrap();
        assert!(why.contains("not valid JSON") && why.contains('2'), "{why}");
    }

    #[test]
    fn a_long_list_of_names_is_cut() {
        assert_eq!(names(["a", "b"]), "a, b");
        assert_eq!(
            names(["a", "b", "c", "d", "e", "f", "g"]),
            "a, b, c, d, e and 2 more"
        );
    }
}
