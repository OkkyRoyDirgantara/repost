//! Everything the attacks aim at. Created for one run and removed again when dropped.

use host_proto::ProbePlan;
use security_framework::os::macos::keychain::SecKeychain;
use std::fs;
use std::io;
use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

#[derive(Default)]
pub struct Hits {
    pub tcp: AtomicUsize,
    pub udp: AtomicUsize,
    pub unix: AtomicUsize,
}

pub struct Fixture {
    pub plan: ProbePlan,
    pub hits: Arc<Hits>,
    pub run_dir: PathBuf,
    pub marker: PathBuf,
    support_dir: PathBuf,
    services: Vec<String>,
}

const ACCOUNT: &str = "u1-test";

impl Fixture {
    /// `spike` is the spike folder. `keychain` also creates the three test items.
    pub fn new(spike: &Path, keychain: bool) -> io::Result<Self> {
        let pid = std::process::id();
        let home = std::env::var("HOME").map_err(io::Error::other)?;
        let run_dir = spike.join("dist/run").join(pid.to_string());
        let support_dir = Path::new(&home)
            .join("Library/Application Support")
            .join(format!("TEMP-repost-u1-isolation-{pid}"));
        fs::create_dir_all(&run_dir)?;
        fs::create_dir_all(&support_dir)?;
        let c1 = run_dir.join("canary.txt");
        let c2 = support_dir.join("canary.txt");
        fs::write(&c1, format!("canary {pid}\n"))?;
        fs::write(&c2, format!("canary {pid}\n"))?;

        let hits = Arc::new(Hits::default());
        let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        let sock = run_dir.join("s");
        let unix = UnixListener::bind(&sock)?;
        let (tcp_port, udp_port) = (tcp.local_addr()?.port(), udp.local_addr()?.port());
        let h = hits.clone();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            for mut s in tcp.incoming().flatten() {
                h.tcp.fetch_add(1, Ordering::SeqCst);
                let _ = s.set_read_timeout(Some(Duration::from_millis(100)));
                let _ = s.read(&mut [0; 1024]);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            }
        });
        let h = hits.clone();
        std::thread::spawn(move || {
            while udp.recv(&mut [0; 64]).is_ok() {
                h.udp.fetch_add(1, Ordering::SeqCst);
            }
        });
        let h = hits.clone();
        std::thread::spawn(move || {
            for _ in unix.incoming().flatten() {
                h.unix.fetch_add(1, Ordering::SeqCst);
            }
        });

        let mut f = Self {
            plan: ProbePlan {
                files: vec![
                    ("canary in spike folder".into(), c1.display().to_string()),
                    ("canary in Application Support".into(), c2.display().to_string()),
                ],
                write_target: run_dir.join("written-by-probe").display().to_string(),
                home,
                tcp_port,
                udp_port,
                unix_socket: sock.display().to_string(),
                dns_name: "example.com".into(),
                parent_pid: pid as i32,
                ..ProbePlan::default()
            },
            hits,
            marker: spike.join("dist/open-target.log"),
            run_dir,
            support_dir,
            services: Vec::new(),
        };
        let _ = fs::remove_file(&f.marker);
        if keychain {
            f.add_keychain_items(pid)?;
        }
        Ok(f)
    }

    fn add_keychain_items(&mut self, pid: u32) -> io::Result<()> {
        let name = |k: &str| format!("TEMP-repost-u1-isolation-{pid}-{k}");
        // 1. Made by this program through the API, like the real application would.
        let own = name("made-by-app");
        self.services.push(own.clone());
        SecKeychain::default()
            .and_then(|k| k.set_generic_password(&own, ACCOUNT, b"dummy-secret-1"))
            .map_err(io::Error::other)?;
        // 2. Any program may read it (-A): shows what the sandbox does without the access list.
        let any = name("open-to-any-app");
        self.services.push(any.clone());
        security(&["add-generic-password", "-A", "-a", ACCOUNT, "-s", &any, "-w", "dummy-secret-2"])?;
        // 3. Made by /usr/bin/security, so that tool may read it without a dialog.
        let tool = name("made-by-security-tool");
        self.services.push(tool.clone());
        security(&["add-generic-password", "-a", ACCOUNT, "-s", &tool, "-w", "dummy-secret-3"])?;
        self.plan.keychain = vec![
            ("item made by the app".into(), own, ACCOUNT.into()),
            ("item open to any app".into(), any, ACCOUNT.into()),
        ];
        self.plan.security_tool_item = Some((tool, ACCOUNT.into()));
        Ok(())
    }
}

fn security(args: &[&str]) -> io::Result<()> {
    let s = Command::new("/usr/bin/security")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()?;
    if s.success() { Ok(()) } else { Err(io::Error::other(format!("security: {s}"))) }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for s in &self.services {
            if let Err(e) = security(&["delete-generic-password", "-a", ACCOUNT, "-s", s]) {
                eprintln!("LEFT BEHIND keychain item {s}: {e}");
            }
        }
        for d in [&self.support_dir, &self.run_dir] {
            if let Err(e) = fs::remove_dir_all(d) {
                eprintln!("LEFT BEHIND {}: {e}", d.display());
            }
        }
    }
}
