//! Embeds Info.plist into the executable. App Sandbox needs a bundle identifier, also when the
//! helper runs straight from the cargo target folder and has no .app around it.
use std::{env, path::PathBuf};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let Some(dir) = env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from) else { return };
    let plist = dir.join("../../packaging/script-host-Info.plist");
    println!("cargo:rerun-if-changed={}", plist.display());
    println!(
        "cargo:rustc-link-arg-bin=script-host=-Wl,-sectcreate,__TEXT,__info_plist,{}",
        plist.display()
    );
}
