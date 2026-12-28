//! The start with its proof, seen from the application: a file and two ports that exist, and
//! that the new process must not reach.

use super::kernel;
use super::spawn::Helper;
use super::{Patience, Program, StartError};
use api_script_proto::frame::MAX_HANDSHAKE;
use api_script_proto::handshake::{EXIT_REFUSED, Hello, Locked, PROOFS, Refused, WINDOW_PROOFS};
use api_script_proto::{Frame, FrameError, Kind, write_frame};
#[cfg(unix)]
use std::fs::DirBuilder;
use std::fs::File;
use std::io;
use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The first start after an installation takes some hundred milliseconds, because the system
/// checks the program. Nothing that is healthy needs this long.
const START_LIMIT: Duration = Duration::from_secs(10);

const SYSTEM: &str = if cfg!(windows) { "Windows" } else { "macOS" };

struct Canary {
    folder: PathBuf,
    hello: Hello,
    tcp: TcpListener,
    udp: UdpSocket,
}

impl Canary {
    fn new() -> io::Result<Self> {
        let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        tcp.set_nonblocking(true)?;
        udp.set_nonblocking(true)?;
        let folder = std::env::temp_dir().join(format!("script-lock-{}", crate::uuid()));
        let file = folder.join("canary");
        let canary = file
            .to_str()
            .ok_or_else(|| io::Error::other("the temporary folder has an unreadable name"))?;
        let hello = Hello {
            canary: canary.to_owned(),
            tcp_port: tcp.local_addr()?.port(),
            udp_port: udp.local_addr()?.port(),
            application: std::process::id(),
        };
        // On Windows the temporary folder belongs to the user alone.
        #[cfg(windows)]
        std::fs::create_dir(&folder)?;
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut DirBuilder::new(), 0o700).create(&folder)?;
        // From here on `drop` removes the folder.
        let canary = Self {
            folder,
            hello,
            tcp,
            udp,
        };
        std::fs::write(&file, "This file must not be readable for scripts.\n")?;
        // The application itself can read it, so a refusal means the lock and nothing else.
        File::open(&file)?;
        Ok(canary)
    }

    /// What really arrived, whatever the process says.
    fn was_reached(&self) -> Option<&'static str> {
        if self.tcp.accept().is_ok() {
            return Some("TCP is not blocked");
        }
        if self.udp.recv(&mut [0; 16]).is_ok() {
            return Some("UDP is not blocked");
        }
        let files = std::fs::read_dir(&self.folder).map_or(0, Iterator::count);
        (files > 1).then_some("writing files is not blocked")
    }
}

impl Drop for Canary {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

pub(super) fn start(kind: Program, program: &Path) -> Result<Helper, StartError> {
    start_within(kind, program, START_LIMIT)
}

fn start_within(kind: Program, program: &Path, limit: Duration) -> Result<Helper, StartError> {
    let proofs = match kind {
        Program::ScriptHost => PROOFS,
        Program::WebHost => WINDOW_PROOFS,
    };
    let canary = Canary::new()?;
    let until = Instant::now() + limit;
    let mut helper = Helper::spawn(program, &[])?;
    let hello = serde_json::to_vec(&canary.hello).map_err(io::Error::from)?;
    if let Some(input) = &mut helper.stdin {
        // The pipe is empty and takes this without waiting. A process that already refused has
        // closed it, and says why in its answer.
        let _ = write_frame(input, Kind::Hello, &hello);
    }
    let answer = helper.read_frame_before(Patience::until(until), MAX_HANDSHAKE);
    if let Some(reason) = canary.was_reached() {
        return Err(StartError::NotLocked(reason.into()));
    }
    match answer {
        Ok(Frame {
            kind: Kind::Locked,
            payload,
        }) if serde_json::from_slice::<Locked>(&payload).is_ok_and(|l| l.refused == proofs) => {
            if let Some(what) = kernel::allowed(kind, &helper, Path::new(&canary.hello.canary)) {
                return Err(StartError::NotLocked(format!(
                    "{SYSTEM} does not confirm the lock ({what} is allowed)"
                )));
            }
            #[cfg(windows)]
            helper.forget_profile().map_err(|error| {
                StartError::NotLocked(format!("its folder could not be removed: {error}"))
            })?;
            Ok(helper)
        }
        Ok(Frame {
            kind: Kind::Refused,
            payload,
        }) => {
            let reason = serde_json::from_slice::<Refused>(&payload).map_or_else(
                |_| "no reason was given".to_owned(),
                |r| readable(&r.reason),
            );
            Err(StartError::NotLocked(reason))
        }
        Err(FrameError::Io(e)) if e.kind() == io::ErrorKind::TimedOut => Err(StartError::Io(e)),
        Err(FrameError::Eof) => Err(StartError::NotLocked(ended(&mut helper))),
        // Something else than our program.
        Ok(_) | Err(_) => Err(StartError::NotLocked(
            "the program did not prove its lock".into(),
        )),
    }
}

/// The process closed its output without a word. macOS does that to a program with a broken
/// signature.
fn ended(helper: &mut Helper) -> String {
    let until = Instant::now() + Duration::from_millis(500);
    while Instant::now() < until {
        match helper.try_wait() {
            Ok(Some(status)) if status.code() == Some(EXIT_REFUSED) => {
                return "the process refused to work".into();
            }
            Ok(Some(status)) => return format!("the process ended too early ({status})"),
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => break,
        }
    }
    "the process ended too early".into()
}

/// The text comes from the process, so it is cut and cleaned before anybody sees it.
fn readable(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(200).collect()
}

#[cfg(all(test, target_os = "macos"))]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn refusal(program: &str) -> String {
        refusal_within(program, Duration::from_millis(400))
    }

    fn refusal_within(program: &str, limit: Duration) -> String {
        match start_within(Program::ScriptHost, Path::new(program), limit) {
            Ok(_) => panic!("{program} was accepted"),
            Err(e) => e.to_string(),
        }
    }

    /// Programs of the system that know nothing about a lock. None of them gets further.
    #[test]
    fn other_programs_are_not_accepted() {
        // Sends back what it reads, so the answer is a well-formed frame of the wrong kind.
        assert!(refusal("/bin/cat").ends_with("the program did not prove its lock"));
        assert!(refusal("/usr/bin/yes").ends_with("the program did not prove its lock"));
        assert!(refusal("/usr/bin/true").contains("ended too early (exit status: 0)"));
        assert!(refusal("/no/such/program").contains("could not start"));
    }

    /// Says exactly what our program says, but has no lock, or one with a hole.
    #[test]
    fn a_program_that_lies_is_not_accepted() {
        let locked = Locked {
            refused: PROOFS,
            ..Locked::default()
        };
        let mut answer = Vec::new();
        let payload = serde_json::to_vec(&locked).unwrap();
        write_frame(&mut answer, Kind::Locked, &payload).unwrap();
        let folder = std::env::temp_dir().join(format!("liar-{}", crate::uuid()));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("answer"), answer).unwrap();
        let hole = |rule: &str| {
            format!("/usr/bin/sandbox-exec -p '(version 1)(allow default){rule}' /bin/cat -u")
        };
        let mut reasons = Vec::new();
        for (i, cat) in [
            "/bin/cat -u".to_owned(),
            hole(""),
            hole("(deny network*)(deny mach-lookup)"),
            hole("(deny file-read* (regex #\"/canary$\"))(deny file-write*)"),
        ]
        .into_iter()
        .enumerate()
        {
            let script = folder.join(format!("script-host-{i}"));
            let text = format!("#!/bin/sh\nexec {cat} '{}/answer' -\n", folder.display());
            std::fs::write(&script, text).unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
            reasons.push(refusal_within(
                script.to_str().unwrap(),
                Duration::from_secs(5),
            ));
        }
        std::fs::remove_dir_all(&folder).unwrap();
        for (i, reason) in reasons.iter().enumerate() {
            let what = if i == 0 { "everything" } else { "file-read*" };
            let end = format!("macOS does not confirm the lock ({what} is allowed)");
            assert!(reason.ends_with(&end), "{reason}");
        }
    }

    #[test]
    fn a_silent_program_is_stopped() {
        let folder = std::env::temp_dir().join(format!("silent-{}", crate::uuid()));
        std::fs::create_dir(&folder).unwrap();
        let (script, note) = (folder.join("silent"), folder.join("pid"));
        let text = format!(
            "#!/bin/sh\necho $$ > '{}'\nexec /bin/sleep 60\n",
            note.display()
        );
        std::fs::write(&script, text).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let reason = refusal(script.to_str().unwrap());
        let pid = std::fs::read_to_string(&note).unwrap_or_default();
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(reason.ends_with("it did not answer in time"), "{reason}");
        let ps = std::process::Command::new("/bin/ps")
            .args(["-p", pid.trim()])
            .output()
            .unwrap();
        assert!(!ps.status.success(), "process {pid} is still there");
    }
}
