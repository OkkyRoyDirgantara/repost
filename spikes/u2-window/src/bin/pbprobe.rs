//! pbprobe write-iced|write-ours|read NAME: works only on the named pasteboard given.
#[cfg(target_os = "macos")]
fn main() {
    use u2_window::testkit;
    let args: Vec<String> = std::env::args().collect();
    let (Some(mode), Some(name)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: pbprobe write-iced|write-ours|read NAME");
        return;
    };
    const TEXT: &str = "→ é 漢";
    match mode.as_str() {
        "write-iced" => testkit::write_named(name, TEXT, true),
        "write-ours" => testkit::write_named(name, TEXT, false),
        _ => {
            for (kind, bytes) in testkit::dump_pasteboard(name) {
                let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
                println!("{kind}\t{hex}\t{:?}", String::from_utf8_lossy(&bytes));
            }
        }
    }
}
#[cfg(not(target_os = "macos"))]
fn main() {}
