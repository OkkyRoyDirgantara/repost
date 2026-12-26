//! Opens web pages in the browser of the system.
//!
//! Only `http` and `https`: an address of an imported file must not start another program or
//! open a file.

use iced::Task;

/// Shown when the system could not do it.
pub const NO_BROWSER: &str = "The browser could not be opened";

/// True for an address that [`open`] takes.
pub fn is_web(url: &str) -> bool {
    let scheme = url.split_once("://").map(|(scheme, _)| scheme);
    let is_known = |scheme: &str| {
        ["http", "https"]
            .iter()
            .any(|web| scheme.eq_ignore_ascii_case(web))
    };
    scheme.is_some_and(is_known) && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Shows `url` in the browser. Answers whether the system took it.
pub fn open(url: String) -> Task<bool> {
    if !is_web(&url) {
        return Task::done(false);
    }
    #[cfg(feature = "testkit")]
    {
        opened().push(url);
        Task::done(true)
    }
    #[cfg(not(feature = "testkit"))]
    Task::future(async move {
        let started = tokio::task::spawn_blocking(move || start(&url)).await;
        started.is_ok_and(|done| done.is_ok_and(|status| status.success()))
    })
}

#[cfg(not(feature = "testkit"))]
fn start(url: &str) -> std::io::Result<std::process::ExitStatus> {
    use std::process::{Command, Stdio};
    let mut command = if cfg!(target_os = "macos") {
        Command::new("/usr/bin/open")
    } else if cfg!(target_os = "windows") {
        let mut command = Command::new("rundll32.exe");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else {
        Command::new("xdg-open")
    };
    command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
}

/// In a test no browser starts. These are the addresses that would have been opened.
#[cfg(feature = "testkit")]
pub fn opened() -> std::sync::MutexGuard<'static, Vec<String>> {
    static OPENED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    OPENED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_pages_are_opened() {
        assert!(is_web("https://a.test/x?y=1"));
        assert!(is_web("HTTP://127.0.0.1:80"));
        for other in [
            "file:///etc/passwd",
            "javascript://a",
            "a.test",
            "-a Calculator",
            "https://a b",
            "",
        ] {
            assert!(!is_web(other), "{other}");
        }
    }
}
