#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use api_core::json::{Value, parse, to_string};
use api_store::secrets::state::KeyFacts;
use api_store::secrets::{
    KeyState, KeyStore, LostReason, SealedSecret, SecretError, SecretKey, Vault, reset, unlock,
};
use common::{FakeKeychain, Mood, database, folder, ready};

fn put(conn: &mut rusqlite::Connection, row: &SealedSecret) {
    let tx = conn.transaction().unwrap();
    row.insert(&tx, api_store::now_ms()).unwrap();
    tx.commit().unwrap();
}

#[test]
fn values_keep_their_exact_form() {
    let vault = common::vault();
    for text in [
        r#""s3cret""#,
        "12.50",
        "1E5",
        "true",
        r#"{"a":1,"a":[null]}"#,
        r#""\ud800""#,
        r#""""#,
    ] {
        let row = vault.seal(&parse(text).unwrap()).unwrap();
        assert_eq!(to_string(&vault.open(&row).unwrap()), text);
        assert!(
            !row.ciphertext
                .windows(4)
                .any(|w| text.as_bytes().windows(4).any(|t| t == w))
        );
    }
    let same = [
        vault.seal(&Value::Null).unwrap(),
        vault.seal(&Value::Null).unwrap(),
    ];
    assert_ne!(same[0].nonce, same[1].nonce);
    assert_ne!(same[0].ciphertext, same[1].ciphertext);
}

#[test]
fn a_value_is_bound_to_its_row_and_key() {
    let key = SecretKey::random().unwrap();
    let vault = Vault::new("key-1", &key);
    let row = vault.seal(&Value::string("token")).unwrap();
    type Change = fn(&mut SealedSecret);
    let changed: [(&str, Change); 7] = [
        ("row id", |r| r.id = "other".into()),
        ("key id", |r| r.key_id = "key-2".into()),
        ("moved boundary", |r| {
            r.key_id.push('x');
            r.id.remove(0);
        }),
        ("nonce", |r| r.nonce[0] ^= 1),
        ("short nonce", |r| {
            r.nonce.pop();
        }),
        ("text", |r| r.ciphertext[0] ^= 1),
        ("cut", |r| r.ciphertext.truncate(3)),
    ];
    for (what, change) in changed {
        let mut row = row.clone();
        change(&mut row);
        assert_eq!(vault.open(&row), Err(SecretError::Unreadable), "{what}");
    }
    // Same bytes of the key under another id: also refused.
    assert_eq!(
        Vault::new("key-2", &key).open(&SealedSecret {
            key_id: "key-2".into(),
            ..row.clone()
        }),
        Err(SecretError::Unreadable)
    );
    assert_eq!(vault.open(&row), Ok(Value::string("token")));
}

#[test]
fn nothing_secret_in_debug_output() {
    let key = SecretKey::from_bytes(&[65; 32]).unwrap();
    let text = format!("{key:?} {:?}", Vault::new("id", &key));
    assert_eq!(text, "SecretKey(hidden) Vault(id)");
}

/// First start makes one key; the next start finds it.
#[test]
fn first_start_and_second_start() {
    let (dir, mut conn, _) = database();
    let keychain = FakeKeychain::default();
    let secrets = ready(unlock(
        dir.path(),
        &KeyFacts::read(&conn).unwrap(),
        &keychain,
    ));
    let row = secrets.seal(&Value::string("v")).unwrap();
    put(&mut conn, &row);
    let again = ready(unlock(
        dir.path(),
        &KeyFacts::read(&conn).unwrap(),
        &keychain,
    ));
    assert_eq!(again.key_id(), secrets.key_id());
    assert!(again.reveal(&conn, &row.id).unwrap() == Value::string("v"));
    assert_eq!((keychain.count(), keychain.writes()), (1, 1));
    // The file must not hold the key itself.
    let file = std::fs::read_to_string(dir.path().join("keys.json")).unwrap();
    let key = keychain.get(secrets.key_id()).unwrap();
    let hex: String = key.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
    assert!(
        file.contains(secrets.key_id()) && !file.contains(&hex),
        "{file}"
    );
}

/// Every combination of file, rows and keychain answer. A new key may appear
/// only for a folder that never had one.
#[test]
fn a_key_is_only_made_for_a_new_folder() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum File {
        Good,
        Absent,
        Damaged,
    }
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Keychain {
        HasKey,
        NoEntry,
        WrongKey,
        Refuses,
    }
    let mut seen = Vec::new();
    for file in [File::Good, File::Absent, File::Damaged] {
        for has_rows in [false, true] {
            for answer in [
                Keychain::HasKey,
                Keychain::NoEntry,
                Keychain::WrongKey,
                Keychain::Refuses,
            ] {
                let (dir, mut conn, _) = database();
                let keychain = FakeKeychain::default();
                // Another app folder uses the same keychain. It must not be touched.
                keychain
                    .set("other-folder", &SecretKey::random().unwrap())
                    .unwrap();
                let secrets = ready(unlock(dir.path(), &KeyFacts::default(), &keychain));
                if has_rows {
                    put(&mut conn, &secrets.seal(&Value::string("v")).unwrap());
                }
                let path = dir.path().join("keys.json");
                match file {
                    File::Good => {}
                    File::Absent => std::fs::remove_file(&path).unwrap(),
                    File::Damaged => std::fs::write(&path, "{\"keyId\":").unwrap(),
                }
                match answer {
                    Keychain::HasKey => {}
                    Keychain::NoEntry => keychain.delete(secrets.key_id()).unwrap(),
                    Keychain::WrongKey => keychain
                        .set(secrets.key_id(), &SecretKey::random().unwrap())
                        .unwrap(),
                    Keychain::Refuses => keychain.set_mood(Mood::Refuses),
                }
                let (count, writes) = (keychain.count(), keychain.writes());
                let state = unlock(dir.path(), &KeyFacts::read(&conn).unwrap(), &keychain);
                let made = keychain.count() - count;
                let label = match &state {
                    KeyState::Ready(s) if s.key_id() == secrets.key_id() => "ready",
                    KeyState::Ready(_) => "new key",
                    KeyState::Locked(_) => "locked",
                    KeyState::Lost(_) => "lost",
                };
                let expected = match (file, has_rows, answer) {
                    (File::Absent, false, Keychain::Refuses) => "locked",
                    (File::Absent, false, _) => "new key",
                    (File::Damaged, false, _) => "lost",
                    (_, _, Keychain::HasKey) => "ready",
                    (_, _, Keychain::Refuses) => "locked",
                    (_, _, Keychain::NoEntry | Keychain::WrongKey) => "lost",
                };
                assert_eq!(label, expected, "{file:?} rows={has_rows} {answer:?}");
                assert_eq!(
                    made,
                    usize::from(label == "new key"),
                    "{file:?} {has_rows} {answer:?}"
                );
                if label != "new key" && !(file == File::Absent && !has_rows) {
                    assert_eq!(keychain.writes(), writes, "must not even try to write");
                }
                assert!(
                    keychain
                        .entries
                        .lock()
                        .unwrap()
                        .contains_key("other-folder")
                );
                if label == "ready" {
                    assert!(path.exists(), "keys.json is written again");
                }
                seen.push(label);
            }
        }
    }
    assert_eq!(seen.len(), 24);
}

#[test]
fn a_keychain_that_forgets_is_never_used() {
    let dir = folder();
    let keychain = FakeKeychain::default();
    keychain.set_mood(Mood::ForgetsWrites);
    assert!(matches!(
        unlock(dir.path(), &KeyFacts::default(), &keychain),
        KeyState::Locked(_)
    ));
    assert!(!dir.path().join("keys.json").exists());
}

#[test]
fn reset_makes_a_new_key_and_keeps_the_old_one() {
    let (dir, mut conn, workspace) = database();
    let keychain = FakeKeychain::default();
    let old = ready(unlock(dir.path(), &KeyFacts::default(), &keychain));
    let row = old.seal(&Value::string("old value")).unwrap();
    put(&mut conn, &row);
    conn.execute(
        "INSERT INTO cookie(workspace_id, domain, path, name, attributes, value_secret_id) VALUES (?1, 'a.b', '/', 'n', '{}', ?2)",
        [&workspace, &row.id],
    ).unwrap();
    let key = keychain
        .entries
        .lock()
        .unwrap()
        .remove(old.key_id())
        .unwrap();
    assert!(matches!(
        unlock(dir.path(), &KeyFacts::read(&conn).unwrap(), &keychain),
        KeyState::Lost(LostReason::NotInKeychain)
    ));

    let new = ready(reset(dir.path(), &mut conn, &keychain).unwrap());
    assert_ne!(new.key_id(), old.key_id());
    assert_eq!(new.open(&row), Err(SecretError::Unreadable));
    assert_eq!(
        conn.query_row("SELECT count(*) FROM cookie", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    let row2 = new.seal(&Value::string("new value")).unwrap();
    put(&mut conn, &row2);
    // The old key appears again, for example after a keychain was restored.
    keychain.set(old.key_id(), &key).unwrap();
    let both = ready(unlock(
        dir.path(),
        &KeyFacts::read(&conn).unwrap(),
        &keychain,
    ));
    assert_eq!(both.key_id(), new.key_id());
    assert_eq!(both.open(&row), Ok(Value::string("old value")));
    assert_eq!(both.open(&row2), Ok(Value::string("new value")));
}

/// While the system asks the user about the keychain, drafts go on.
#[test]
fn a_waiting_keychain_does_not_stop_drafts() {
    use std::time::{Duration, Instant};
    struct Slow(FakeKeychain);
    impl KeyStore for Slow {
        fn get(&self, id: &str) -> Result<SecretKey, api_store::secrets::KeyStoreError> {
            std::thread::sleep(Duration::from_secs(3)); // The dialog is open.
            self.0.get(id)
        }
        fn set(&self, id: &str, key: &SecretKey) -> Result<(), api_store::secrets::KeyStoreError> {
            self.0.set(id, key)
        }
        fn delete(&self, id: &str) -> Result<(), api_store::secrets::KeyStoreError> {
            self.0.delete(id)
        }
    }
    let (dir, store, workspace) = common::store();
    common::open_tab(&store, "t1", &workspace);
    let events = store.events();
    let facts = store.wait(|s| KeyFacts::read(&s.conn)).unwrap();
    let path = dir.path().to_owned();
    let start = Instant::now();
    let keys = std::thread::spawn(move || unlock(&path, &facts, &Slow(FakeKeychain::default())));
    store
        .put_draft(
            api_store::Draft {
                tab_id: "t1".into(),
                doc: "{}".into(),
                trust: api_store::Trust::Trusted,
            },
            start,
        )
        .unwrap();
    events
        .next_timeout(Duration::from_secs(2))
        .expect("draft saved while the keychain waits");
    assert!(start.elapsed() < Duration::from_secs(1) && !keys.is_finished());
    ready(keys.join().unwrap());
}

/// The real keychain of this Mac: make a key, read it at the next start, remove it.
///
/// Dialogs are switched off for this process first, so nothing can appear on the screen:
/// where macOS would ask the user, the call fails instead. The entry is made under a
/// service name of its own and is removed again, also when a check fails.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "writes one entry to the login keychain and removes it; run by hand"]
fn real_keychain_makes_reads_and_removes_a_key() {
    use api_store::secrets::{KeyStoreError, Keychain};
    use security_framework::os::macos::keychain::SecKeychain;

    let _no_dialogs = SecKeychain::disable_user_interaction().unwrap();
    assert!(!SecKeychain::user_interaction_allowed().unwrap());
    let service = format!("{}.test-{}", api_core::app::APP_ID, api_store::new_id());
    let keychain = Keychain::new(&service);
    let dir = folder();

    assert_eq!(
        keychain.get("no-such-id").map(drop),
        Err(KeyStoreError::NotFound)
    );
    let first = match unlock(dir.path(), &KeyFacts::default(), &keychain) {
        KeyState::Ready(secrets) => secrets,
        // A locked keychain cannot be tested without a person. Nothing was written.
        other => {
            println!("the login keychain did not give a key, nothing was tried: {other:?}");
            return;
        }
    };
    let row = first.seal(&Value::string("secret")).unwrap();
    let second = unlock(dir.path(), &KeyFacts::default(), &keychain);
    let same = matches!(&second, KeyState::Ready(s) if s.key_id() == first.key_id() && s.open(&row).is_ok());

    // Clean up before any assert, so that nothing stays behind.
    let deleted = keychain.delete(first.key_id());
    let gone = keychain.get(first.key_id()).map(drop) == Err(KeyStoreError::NotFound);
    let after = unlock(dir.path(), &KeyFacts::default(), &keychain);
    assert!(same, "the second start must find the same key");
    assert_eq!(deleted, Ok(()));
    assert!(gone, "the test entry is still in the keychain");
    assert!(
        matches!(after, KeyState::Lost(LostReason::NotInKeychain)),
        "a missing key must never be replaced by a new one: {after:?}"
    );
}
