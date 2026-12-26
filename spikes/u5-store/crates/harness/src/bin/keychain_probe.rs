//! What the macOS keychain answers. The first thing every command does is to
//! forbid dialogs for this process, so nothing can appear on the screen: where
//! macOS would ask the user, we get an error code instead. Only `ask-*` with
//! SPIKE_DIALOGS=yes leaves them on; scripts/keychain-dialog.sh uses that, and
//! only a person at the computer runs it.
//!
//! keychain_probe login                      the real flow in the login keychain, then removed
//! keychain_probe create|lock|unlock FILE    a keychain file of our own
//! keychain_probe add|get|set FILE NAME
//! keychain_probe ask-add|ask-get|ask-delete one entry in the login keychain
use security_framework::os::macos::keychain::{CreateOptions, KeychainSettings, SecKeychain};
use std::time::Instant;
use store::secrets::state::KeyFacts;
use store::secrets::{KeyState, KeyStore, KeyStoreError, Keychain, SecretKey, unlock};

/// Differs between two builds of the same source.
const BUILD: Option<&str> = option_env!("BUILD_MARK");
const PASSWORD: &str = "spike-only";
const ASK: &str = "spike-u5-dialog-test";

unsafe extern "C" {
    fn SecKeychainLock(keychain: *const std::ffi::c_void) -> i32;
    fn SecKeychainGetStatus(keychain: *const std::ffi::c_void, status: *mut u32) -> i32;
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dialogs = args[1].starts_with("ask-") && std::env::var("SPIKE_DIALOGS").is_ok_and(|v| v == "yes");
    let _no_dialogs = (!dialogs).then(|| SecKeychain::disable_user_interaction().expect("dialogs must be off before anything else"));
    assert_eq!(SecKeychain::user_interaction_allowed().unwrap(), dialogs);
    match args[1].as_str() {
        "login" => login(),
        "ask-add" => println!("add (build {}): {:?}", BUILD.unwrap_or("-"), Keychain::new(ASK).set("test", &SecretKey::random().unwrap())),
        "ask-get" => println!("get (build {}): {:?}", BUILD.unwrap_or("-"), Keychain::new(ASK).get("test").map(|_| "ok")),
        "ask-delete" => println!("delete: {:?}", Keychain::new(ASK).delete("test")),
        "create" => {
            // Apple's source: only a path with "/login.keychain" joins the search list.
            assert!(!args[2].contains("/login.keychain"));
            let mut keychain = CreateOptions::new().password(PASSWORD).prompt_user(false).create(&args[2]).unwrap();
            keychain.set_settings(&KeychainSettings::new()).unwrap();
            println!("created");
        }
        "lock" => println!("lock: {}", unsafe { SecKeychainLock(pointer(&open(&args[2]))) }),
        "unlock" => println!("unlock: {:?}", open(&args[2]).unlock(Some(PASSWORD)).map_err(|e| e.code())),
        "add" => println!("add: {:?}", open(&args[2]).add_generic_password("spike", &args[3], b"key").map_err(|e| e.code())),
        // What keyring's set_secret does: find, then change.
        "set" => println!("set: {:?}", open(&args[2]).set_generic_password("spike", &args[3], b"new").map_err(|e| e.code())),
        "get" => println!("get (build {}): {:?}", BUILD.unwrap_or("-"), open(&args[2]).find_generic_password("spike", &args[3]).map(|(p, _)| p.len()).map_err(|e| (e.code(), e.message()))),
        _ => panic!(),
    }
}

fn open(path: &str) -> SecKeychain {
    SecKeychain::open(path).unwrap()
}

fn pointer(keychain: &SecKeychain) -> *const std::ffi::c_void {
    use core_foundation::base::TCFType;
    keychain.as_concrete_TypeRef().cast_const().cast()
}

fn login() {
    let default = SecKeychain::default().unwrap();
    let mut status = 0u32;
    let code = unsafe { SecKeychainGetStatus(pointer(&default), &mut status) };
    println!("login keychain: code {code}, unlocked: {}", status & 1 == 1);
    if status & 1 == 0 {
        println!("locked, so nothing was tried");
        return;
    }
    let service = format!("spike-u5-{}", store::new_id());
    let keychain = Keychain::new(&service);
    let dir = harness::spike_dir().join("out/keys");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    println!("unknown id: {:?}", keychain.get("no-such-id").map(|_| ()));
    let t = Instant::now();
    let KeyState::Ready(first) = unlock(&dir, &KeyFacts::default(), &keychain) else { panic!("no key made") };
    println!("first start, key made and read back: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    let row = first.seal(&json_tree::Value::string("secret")).unwrap();
    let t = Instant::now();
    let second = unlock(&dir, &KeyFacts::default(), &keychain);
    println!("second start: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    let same = matches!(&second, KeyState::Ready(s) if s.key_id() == first.key_id() && s.open(&row).is_ok());

    // Clean up before any assert, so that nothing stays behind.
    println!("delete: {:?}", keychain.delete(first.key_id()));
    println!("after delete: {:?}", keychain.get(first.key_id()).map(|_| ()));
    let gone = keychain.get(first.key_id()).map(|_| ()) == Err(KeyStoreError::NotFound);
    println!("state now: {:?}", unlock(&dir, &KeyFacts::default(), &keychain));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(same && gone);
    println!("same key on second start: {same}, entry removed: {gone}");
}
