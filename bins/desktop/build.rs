//! Puts the icon and the name into the program on Windows, where Explorer, the taskbar and the
//! task manager look for them. The icon comes from `tools/package/icon.mjs`.

#[cfg(windows)]
#[path = "../../crates/core/src/app.rs"]
#[allow(dead_code)] // Only the name is needed here.
mod app;

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=icon.ico");
    println!("cargo:rerun-if-changed=../../crates/core/src/app.rs");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        // `crates/app/src/platform/windows.rs` knows this number.
        .set_icon_with_id("icon.ico", "1")
        .set("ProductName", app::APP_NAME)
        .set("FileDescription", app::APP_NAME)
        .compile()?;
    Ok(())
}
