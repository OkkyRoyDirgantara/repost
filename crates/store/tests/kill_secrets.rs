#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! SIGKILL while secrets, history, response bodies and cookies are written, and while the
//! plain text of M1 is sealed. The process that is killed is this test program itself, started
//! again with a role, as in `process.rs`.
//!
//! The normal run kills a few times. The long one:
//!
//! ```text
//! KILL_ROUNDS=300 cargo test -p api-store --release --test kill_secrets -- --ignored --nocapture long
//! ```

mod common;

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use api_store::secrets::{KeyStoreError, SecretKey};
use api_store::{
    BodySource, CookieEdit, CookieId, Draft, HeaderValue, HistoryOutcome, KeyStore, NewHistory,
    NewResponse, Place, ResponseTimes, Running, SecretText, SecretsState, SendOrigin, StoreHandle,
    StoredBody, StoredCookie, Trust,
};
use common::{files_with, first_workspace, folder, marker_in, open_tab, request_with, start};

const ROLE: &str = "API_STORE_KILL_ROLE";
const FOLDER: &str = "API_STORE_KILL_FOLDER";
const MARK: &str = "@@ ";
/// Is in every secret of these tests.
const SECRET: &str = "hunter2-";

/// A keychain in files next to the data folder, so that several processes share it.
struct FileKeychain(PathBuf);

impl KeyStore for FileKeychain {
    fn get(&self, key_id: &str) -> Result<SecretKey, KeyStoreError> {
        let bytes = std::fs::read(self.0.join(key_id)).map_err(|_| KeyStoreError::NotFound)?;
        SecretKey::from_bytes(&bytes).ok_or(KeyStoreError::NotFound)
    }
    fn set(&self, key_id: &str, key: &SecretKey) -> Result<(), KeyStoreError> {
        // Whole or not at all, like the real one.
        let new = self.0.join("new");
        std::fs::write(&new, key.as_bytes()).unwrap();
        std::fs::rename(new, self.0.join(key_id)).unwrap();
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<(), KeyStoreError> {
        Err(KeyStoreError::NotFound)
    }
}

fn begin(home: &Path) -> Running {
    let running = start(&home.join("data"));
    let keys = Arc::new(FileKeychain(home.join("keys")));
    let status = running.store.unlock_secrets(keys).wait().unwrap();
    assert_eq!(status.state, SecretsState::Ready);
    running
}

fn say(text: &str) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{MARK}{text}").unwrap();
    out.flush().unwrap();
}

#[test]
fn child_entry() {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(120));
        std::process::exit(3);
    });
    let home = PathBuf::from(std::env::var(FOLDER).unwrap());
    match role.as_str() {
        "sender" => sender(&home),
        "sealer" => {
            say("start");
            let running = begin(&home);
            say("sealed");
            running.store.shutdown().unwrap();
        }
        other => panic!("unknown role {other}"),
    }
    std::process::exit(0);
}

fn cookie(name: &str, number: u64) -> CookieEdit {
    CookieEdit::Put(StoredCookie {
        id: CookieId {
            domain: "example.com".into(),
            path: "/".into(),
            name: name.into(),
        },
        value: SecretText::new(format!("{SECRET}{number}")),
        expires_at: None,
        attributes: "{}".into(),
    })
}

fn body(number: u64) -> Vec<u8> {
    format!("body {number} ").repeat(20_000).into_bytes()
}

/// Sends as fast as it can, and says what storage confirmed.
fn sender(home: &Path) {
    let running = begin(home);
    let store = &running.store;
    let workspace = first_workspace(&running);
    let first = std::fs::read_to_string(home.join("next")).map_or(1, |text| text.parse().unwrap());
    say("start");
    for number in first.. {
        let doc = request_with(&format!("{SECRET}{number}"), &format!("https://x/{number}"));
        let draft = Draft {
            tab_id: "t1".into(),
            doc: doc.clone(),
            trust: Trust::Trusted,
        };
        store.put_draft(draft, Instant::now()).unwrap();
        let added = store.add_history(NewHistory {
            origin: SendOrigin {
                workspace_id: workspace.clone(),
                tab_id: "t1".into(),
                node_id: None,
                environment_id: None,
                trust: Trust::Trusted,
            },
            at: number as i64,
            method: "GET".into(),
            url_display: format!("https://x/{number}"),
            outcome: HistoryOutcome::Completed,
            status: Some(200),
            duration_ms: None,
            size_bytes: None,
            doc,
            response: Some(NewResponse {
                reason: "OK".into(),
                headers: vec![("Set-Cookie".into(), format!("{SECRET}{number}"))],
                times: ResponseTimes::default(),
                complete: true,
                content_type: None,
            }),
            body: Some(BodySource::Memory(Box::new(body(number)))),
        });
        // Both cookies always change together. Not waiting lets this overlap with the body.
        let cookies = store.apply_cookie_changes(
            &*workspace,
            vec![cookie("one", number), cookie("two", number)],
        );
        cookies.wait().unwrap();
        say(&format!("cookies {number}"));
        assert!(added.wait().unwrap().body_problem.is_none());
        say(&format!("history {number}"));
        if number % 3 == 0 {
            store.flush_drafts().wait().unwrap();
            say(&format!("draft {number}"));
        }
    }
}

/// Starts the role and kills it `after` it said "start". Answers with the last number that
/// it confirmed for each word.
fn kill(home: &Path, role: &str, after: Duration) -> std::collections::HashMap<String, u64> {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["child_entry", "--exact", "--nocapture"])
        .env(ROLE, role)
        .env(FOLDER, home)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while !line.contains("start") {
        line.clear();
        assert!(out.read_line(&mut line).unwrap() > 0, "the child ended");
    }
    std::thread::sleep(after);
    child.kill().unwrap();
    let mut said = std::collections::HashMap::new();
    for line in out.lines() {
        let line = line.unwrap();
        // A line that the kill cut off has no number.
        if let Some((_, text)) = line.split_once(MARK) {
            let (word, number) = text.split_once(' ').unwrap_or((text, "0"));
            said.insert(word.to_owned(), number.parse().unwrap_or(0));
        }
    }
    child.wait().unwrap();
    said
}

fn open_secret(store: &StoreHandle, id: &str) -> String {
    store.open_secret(id).wait().unwrap().as_str().to_owned()
}

fn check_whole(store: &StoreHandle) {
    let problems = store
        .wait(|s| {
            let mut problems = api_store::db::integrity_problems(&s.conn)?;
            let mut statement = s.conn.prepare("PRAGMA foreign_key_check")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            problems.extend(rows.flatten());
            Ok(problems)
        })
        .unwrap();
    assert_eq!(problems, Vec::<String>::new());
}

fn send_and_kill(rounds: u64) {
    let home = folder();
    std::fs::create_dir(home.path().join("keys")).unwrap();
    let data = home.path().join("data");
    {
        let running = begin(home.path());
        let workspace = first_workspace(&running);
        open_tab(&running.store, "t1", &workspace);
        let change = |all: &mut api_core::settings::Settings| {
            all.history.save_responses = true;
            all.history.max_entries = 40;
        };
        running.store.update_settings(change).wait().unwrap();
    }
    let mut random = common::generate::Rng(7);
    let (mut sent, mut without_body, mut orphans) = (0, 0, 0);
    for round in 0..rounds {
        let after = Duration::from_micros(random.below(120_000) as u64);
        let said = kill(home.path(), "sender", after);
        assert_eq!(files_with(&data, SECRET), Vec::<String>::new());
        let confirmed = |word: &str| said.get(word).copied().unwrap_or(0);
        sent = confirmed("history").max(sent);

        let files = |folder: &Path| match std::fs::read_dir(folder.join("bodies")) {
            Ok(entries) => entries.count(),
            Err(_) => 0,
        };
        let before = files(&data);
        let running = begin(home.path());
        let store = &running.store;
        let workspace = first_workspace(&running);
        check_whole(store);
        orphans += before - files(&data);

        let page = store.history(&*workspace, "", None, 500).wait().unwrap();
        assert_eq!(page.damaged, 0);
        assert!(page.rows.len() <= 40);
        let newest = page.rows.first().map_or(0, |row| row.at as u64);
        assert!(newest >= confirmed("history"), "round {round}");
        let mut with_body = 0;
        for row in &page.rows {
            let number = row.at as u64;
            let entry = store.history_entry(&*row.id).wait().unwrap();
            let expected = format!("{SECRET}{number}");
            assert_eq!(open_secret(store, &marker_in(&entry.doc)), expected);
            let response = entry.response.unwrap();
            let HeaderValue::Secret(id) = &response.headers[0].1 else {
                panic!("a cookie as plain text");
            };
            assert_eq!(open_secret(store, id), expected);
            match response.body {
                StoredBody::File { path, .. } => {
                    assert!(std::fs::read(path).unwrap() == body(number), "a cut body");
                    with_body += 1;
                }
                // Its entry was there, and the kill came before the body.
                StoredBody::None => {
                    without_body += 1;
                    assert!(
                        said.get("history").is_none_or(|last| *last != number),
                        "confirmed with its body, and it is gone"
                    );
                }
                StoredBody::Missing => panic!("a row without its file"),
            }
        }
        assert_eq!(files(&data), with_body, "a file that belongs to nothing");

        let cookies = store.cookies(&*workspace).wait().unwrap();
        assert!(cookies.closed.is_empty() && cookies.damaged == 0);
        if let [one, two] = &cookies.cookies[..] {
            assert_eq!(one.value, two.value, "one jar, half written");
            let number = one.value.as_str().trim_start_matches(SECRET);
            assert!(number.parse::<u64>().unwrap() >= confirmed("cookies"));
        } else {
            assert_eq!((cookies.cookies.len(), confirmed("cookies")), (0, 0));
        }
        let draft = store.wait(|s| s.newest_draft("t1")).unwrap();
        if let Some(draft) = draft {
            let value = open_secret(store, &marker_in(&draft.doc));
            let number = value.trim_start_matches(SECRET).parse::<u64>().unwrap();
            assert!(number >= confirmed("draft"));
            assert!(draft.doc.contains(&format!("https://x/{number}")));
        } else {
            assert_eq!(confirmed("draft"), 0);
        }
        std::fs::write(home.path().join("next"), (newest + 1).to_string()).unwrap();
    }
    println!(
        "{rounds} kills, {sent} sends confirmed, {without_body} times an entry without its body, {orphans} files cleaned up"
    );
}

/// A folder as M1 left it, with `requests` secrets as plain text.
fn m1_folder(home: &Path, requests: usize) -> Vec<String> {
    std::fs::create_dir(home.join("keys")).unwrap();
    let running = start(&home.join("data"));
    let workspace = first_workspace(&running);
    let store = &running.store;
    let collection = store.create_collection(workspace, "Old").wait().unwrap();
    let mut nodes = Vec::new();
    for _ in 0..requests {
        let place = Place::in_collection(&*collection.id);
        nodes.push(store.create_request(place, "R").wait().unwrap().id);
    }
    let of = nodes.clone();
    store
        .wait(move |s| {
            let tx = s.conn.transaction()?;
            for (number, id) in of.iter().enumerate() {
                let url = format!("https://x/{number}/{}", "long".repeat(500));
                let doc = request_with(&format!("{SECRET}{number}"), &url);
                tx.execute("UPDATE node SET doc = ?1 WHERE id = ?2", [&doc, id])?;
            }
            Ok(tx.commit()?)
        })
        .unwrap();
    common::make_it_m1(store);
    nodes
}

fn seal_and_kill(folders: u64, requests: usize, longest: Duration) {
    let mut random = common::generate::Rng(11);
    let (mut kills, mut halfway) = (0, 0);
    for _ in 0..folders {
        let home = folder();
        let nodes = m1_folder(home.path(), requests);
        let data = home.path().join("data");
        // Again and again on the same folder, until one time it gets to the end.
        loop {
            let after = Duration::from_micros(random.below(longest.as_micros() as usize) as u64);
            let said = kill(home.path(), "sealer", after);
            kills += 1;
            if said.contains_key("sealed") {
                break;
            }
            halfway += usize::from(!files_with(&data, SECRET).is_empty());
        }
        assert_eq!(files_with(&data, SECRET), Vec::<String>::new());
        let running = begin(home.path());
        check_whole(&running.store);
        for (number, id) in nodes.iter().enumerate() {
            let node = running.store.load_node(&**id).wait().unwrap();
            assert!(node.doc.contains(&format!("https://x/{number}/long")));
            let value = open_secret(&running.store, &marker_in(&node.doc));
            assert_eq!(value, format!("{SECRET}{number}"));
        }
        let secrets = common::count(&running.store, "SELECT count(*) FROM secret");
        assert_eq!(secrets, requests as i64, "no row twice");
    }
    println!("{kills} kills in {folders} folders, {halfway} while there was still plain text");
}

#[test]
fn a_kill_while_sending_leaves_nothing_by_halves() {
    send_and_kill(6);
}

#[test]
fn a_kill_while_old_secrets_are_sealed_loses_none() {
    seal_and_kill(2, 60, Duration::from_millis(120));
}

#[test]
#[ignore = "minutes; run by hand: KILL_ROUNDS=300"]
fn long() {
    let rounds = std::env::var("KILL_ROUNDS").map_or(100, |text| text.parse().unwrap());
    let begin = Instant::now();
    send_and_kill(rounds);
    seal_and_kill(rounds / 5, 600, Duration::from_millis(40));
    println!("in {:.0} s", begin.elapsed().as_secs_f64());
}
