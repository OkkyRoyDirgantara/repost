//! Shared by the tests of the process: a raw connection to the real program, and small tools.
#![allow(dead_code)] // Each test file uses a part of it.

use api_script_proto::handshake::{Hello, Refused};
use api_script_proto::{Frame, Kind, read_frame, write_frame};
use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// The program that cargo built for this test.
pub fn program() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_script-host"))
}

/// A new folder that is removed at the end, also when the test fails.
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("{name}-{}", api_scripts::uuid()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    pub fn file(&self, name: &str, content: &str) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, content).unwrap();
        path.to_str().unwrap().to_owned()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The program without the application around it, to send it anything.
pub struct Raw(pub Child);

impl Raw {
    pub fn start(mut command: Command) -> Self {
        command.env_clear();
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Self(command.spawn().unwrap())
    }

    pub fn send(&mut self, kind: Kind, payload: &[u8]) {
        // It may already have ended; the answer tells why.
        let _ = write_frame(self.0.stdin.as_mut().unwrap(), kind, payload);
    }

    pub fn read(&mut self) -> Option<Frame> {
        read_frame(self.0.stdout.as_mut().unwrap(), |_| 64 << 20).ok()
    }

    /// The reason of a refusal and the exit code.
    pub fn refusal(mut self) -> (String, Option<i32>) {
        let frame = self.read().expect("no answer");
        assert_eq!(
            frame.kind,
            Kind::Refused,
            "{}",
            String::from_utf8_lossy(&frame.payload)
        );
        let refused: Refused = serde_json::from_slice(&frame.payload).unwrap();
        assert!(self.read().is_none(), "something came after the refusal");
        (refused.reason, self.0.wait().unwrap().code())
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A canary and two ports, as the application makes them.
pub struct Target {
    pub folder: Folder,
    pub hello: Hello,
    pub tcp: TcpListener,
    pub udp: UdpSocket,
}

impl Target {
    pub fn new() -> Self {
        let folder = Folder::new("lock-target");
        let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        tcp.set_nonblocking(true).unwrap();
        udp.set_nonblocking(true).unwrap();
        let hello = Hello {
            canary: folder.file("canary", "x"),
            tcp_port: tcp.local_addr().unwrap().port(),
            udp_port: udp.local_addr().unwrap().port(),
        };
        Self {
            folder,
            hello,
            tcp,
            udp,
        }
    }

    pub fn hello(&self) -> Vec<u8> {
        serde_json::to_vec(&self.hello).unwrap()
    }
}

/// Is there a process with this number?
pub fn is_running(pid: i32) -> bool {
    let ps = Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output();
    ps.unwrap().status.success()
}
