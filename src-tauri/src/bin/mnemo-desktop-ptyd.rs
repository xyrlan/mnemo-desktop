//! `mnemo-desktop-ptyd --socket <path> [--app <path>]`: the daemon that holds the app's
//! terminals, so that quitting or reloading the app leaves every shell — and the `claude` in it —
//! running, and the next launch attaches each pane to its shell again, screen and scrollback
//! included (see `src/pty.rs`).
//!
//! The app starts it when nothing answers on the socket in its app dir. It leaves the app's
//! session, so neither a quit nor a Ctrl-C in the terminal that ran `tauri dev` reaches it; it
//! ends when no terminal is left running and no app has been connected for `IDLE`, when an app
//! asks it to (`Shutdown`, from an app of another protocol version), or when its socket is
//! removed from under it (its app dir was deleted).
//!
//! On Windows the socket is a named pipe (`src/ipc.rs`), and the app starts the daemon detached
//! and from a copy in its app dir (`src/pty/stage.rs`), naming itself with `--app`. Given that,
//! the daemon also ends once the app has been uninstalled: when that program has been missing,
//! with no app connected, for `GONE`.
//!
//! Like the other helpers it links nothing of the app: `src/ipc.rs` and
//! `src/pty/{wire,screen,host,server}.rs` are included by path.

#[allow(dead_code)]
#[path = "../ipc.rs"]
mod ipc;

#[allow(dead_code)]
#[path = "../pty/wire.rs"]
mod wire;

#[allow(dead_code)]
#[path = "../pty/screen.rs"]
mod screen;

#[allow(dead_code)]
#[path = "../pty/host.rs"]
mod host;

#[path = "../pty/server.rs"]
mod server;

fn main() {
    daemon::main()
}

mod daemon {
    use super::host::Host;
    use super::ipc;
    use super::server::Server;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// How long the daemon waits, with no terminal running and no app connected, before it ends.
    const IDLE: Duration = Duration::from_secs(5);
    const TICK: Duration = Duration::from_millis(500);
    /// How long the app named by `--app` may be missing, with no app connected, before the
    /// daemon takes it for uninstalled. An installer that removes the old app before it puts the
    /// new one in place (Tauri's, when asked to uninstall first) takes a few seconds, and the
    /// person may sit on one of its pages in between; `--gone <seconds>` sets another.
    pub(super) const GONE: Duration = Duration::from_secs(120);

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let Some(socket) = flag(&args, "--socket").map(PathBuf::from) else {
            eprintln!("usage: mnemo-desktop-ptyd --socket <path> [--app <path> [--gone <seconds>]]");
            std::process::exit(2);
        };
        let gone = flag(&args, "--gone").and_then(|s| s.parse().ok()).map_or(GONE, Duration::from_secs);
        let mut uninstalled = flag(&args, "--app").map(|app| Uninstalled::new(PathBuf::from(app), gone));
        #[cfg(unix)]
        init_log(env_logger::Target::Stderr);
        sys::leave_session();

        let _lock = match sys::take_lock(&socket) {
            Ok(Some(f)) => f,
            Ok(None) => {
                log::info!("another daemon holds {}, leaving it be", socket.display());
                return;
            }
            Err(e) => fail(&format!("lock beside {}: {e}", socket.display())),
        };
        // Started with no handle of the app's: it writes its own log, once it is the one daemon.
        #[cfg(windows)]
        init_log(std::fs::File::create(socket.with_file_name("ptyd.log")).map_or(env_logger::Target::Stderr, |f| env_logger::Target::Pipe(Box::new(f))));
        if ipc::Stream::connect(&socket).is_ok() {
            log::info!("a daemon already answers on {}", socket.display());
            return;
        }
        let listener = sys::bind(&socket).unwrap_or_else(|e| fail(&format!("bind {}: {e}", socket.display())));
        let mark = sys::Mark::of(&socket);
        log::info!("pid {} serving {} (protocol {})", std::process::id(), socket.display(), super::wire::VERSION);

        let host = Arc::new(Host::new(first_id()));
        let gone_socket = socket.clone();
        let server = Server::new(Arc::clone(&host), move || {
            let _ = std::fs::remove_file(&gone_socket);
            std::process::exit(0);
        });
        let accepting = Arc::clone(&server);
        std::thread::spawn(move || accepting.accept(listener));

        loop {
            std::thread::sleep(TICK);
            if !mark.still(&socket) {
                log::info!("{} is gone: ending every terminal", socket.display());
                host.kill_all();
                std::process::exit(0);
            }
            if let Some(u) = uninstalled.as_mut() {
                if u.tick(Instant::now(), server.clients()) {
                    log::info!("{} has been gone for {:?} with no app connected: uninstalled, ending every terminal", u.app.display(), u.gone);
                    end_all(&host);
                    let _ = std::fs::remove_file(&socket);
                    std::process::exit(0);
                }
            }
            if host.running() == 0 && server.clients() == 0 && server.quiet_for() >= IDLE {
                log::info!("no terminal and no app: leaving");
                let _ = std::fs::remove_file(&socket);
                std::process::exit(0);
            }
        }
    }

    fn init_log(target: env_logger::Target) {
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).format_timestamp_millis().target(target).init();
    }

    fn fail(msg: &str) -> ! {
        log::error!("{msg}");
        std::process::exit(1)
    }

    /// Kills every terminal and waits, a little, for them to be gone: on Windows a terminal's
    /// pseudoconsole is closed once its shell has ended (`host.rs`, `exit_of`), which tells what
    /// still runs on it to close too.
    fn end_all(host: &Host) {
        host.kill_all();
        let deadline = Instant::now() + Duration::from_secs(3);
        while host.running() > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The value after `name` in `args`; `None` when it is missing or empty.
    pub(super) fn flag(args: &[String], name: &str) -> Option<String> {
        let at = args.iter().position(|a| a == name)?;
        args.get(at + 1).filter(|v| !v.is_empty()).cloned()
    }

    /// Ids of this daemon start in a block of their own (by the second it started): a pane the
    /// app still holds from a daemon that died never names a terminal of this one.
    pub(super) fn first_id() -> u32 {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        ((secs % 400_000) as u32) * 10_000 + 1
    }

    /// Whether the app the daemon was started for (`--app`) was uninstalled: its program missing,
    /// with no app connected, for `gone` on end. An app that connects, or a program that comes
    /// back (an installer that removed the old one first), starts the count again.
    pub(super) struct Uninstalled {
        pub(super) app: PathBuf,
        pub(super) gone: Duration,
        since: Option<Instant>,
    }

    impl Uninstalled {
        pub(super) fn new(app: PathBuf, gone: Duration) -> Self {
            Self { app, gone, since: None }
        }

        pub(super) fn tick(&mut self, now: Instant, clients: usize) -> bool {
            let there = self.app.exists();
            self.tick_with(now, there, clients)
        }

        pub(super) fn tick_with(&mut self, now: Instant, there: bool, clients: usize) -> bool {
            if there || clients > 0 {
                self.since = None;
                return false;
            }
            now.saturating_duration_since(*self.since.get_or_insert(now)) >= self.gone
        }
    }

    #[cfg(unix)]
    mod sys {
        use super::ipc;
        use std::os::unix::fs::MetadataExt;
        use std::os::unix::io::AsRawFd;
        use std::path::{Path, PathBuf};

        /// Out of the app's session and process group: signals meant for the app stay there.
        pub fn leave_session() {
            unsafe { libc::setsid() };
        }

        /// An exclusive lock on `<socket>.lock`, held for the daemon's life, so two daemons
        /// started at once never both take the socket. `None`: another daemon has it.
        pub fn take_lock(socket: &Path) -> std::io::Result<Option<std::fs::File>> {
            let mut name = socket.as_os_str().to_owned();
            name.push(".lock");
            let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(PathBuf::from(name))?;
            if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                return Ok(Some(f));
            }
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
                Ok(None)
            } else {
                Err(e)
            }
        }

        /// Only this user may connect: whoever can, can type into every shell.
        pub fn bind(socket: &Path) -> std::io::Result<ipc::Listener> {
            let old = unsafe { libc::umask(0o077) };
            let listener = ipc::Listener::bind(socket);
            unsafe { libc::umask(old) };
            listener
        }

        /// The socket this daemon bound, by inode.
        pub struct Mark(u64);

        impl Mark {
            pub fn of(socket: &Path) -> Mark {
                Mark(std::fs::metadata(socket).map(|m| m.ino()).unwrap_or(0))
            }

            /// Whether `socket` is still the one this daemon bound.
            pub fn still(&self, socket: &Path) -> bool {
                std::fs::metadata(socket).map(|m| m.ino()).ok() == Some(self.0)
            }
        }
    }

    #[cfg(windows)]
    mod sys {
        use super::ipc;
        use std::os::windows::fs::OpenOptionsExt;
        use std::path::{Path, PathBuf};
        use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_DELETE;

        /// The app started it detached, in no console and no job it could leave (`pty/stage.rs`).
        pub fn leave_session() {}

        /// `<socket>.lock`, opened for writing and shared with no other writer, for the daemon's
        /// life: a second daemon cannot open it. Shared for deletion, so that the app dir can
        /// still be removed from under the daemon, which then ends (`Mark`). `None`: another
        /// daemon has it.
        pub fn take_lock(socket: &Path) -> std::io::Result<Option<std::fs::File>> {
            let mut name = socket.as_os_str().to_owned();
            name.push(".lock");
            match std::fs::OpenOptions::new().create(true).truncate(false).write(true).share_mode(FILE_SHARE_DELETE).open(PathBuf::from(name)) {
                Ok(f) => Ok(Some(f)),
                Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => Ok(None),
                Err(e) => Err(e),
            }
        }

        /// A pipe only this user, on this machine, may open (`ipc.rs`).
        pub fn bind(socket: &Path) -> std::io::Result<ipc::Listener> {
            ipc::Listener::bind(socket)
        }

        /// The socket this daemon bound: the pipe name its file holds.
        pub struct Mark(Vec<u8>);

        impl Mark {
            pub fn of(socket: &Path) -> Mark {
                Mark(std::fs::read(socket).unwrap_or_default())
            }

            /// Whether `socket` still names this daemon's pipe. A file that cannot be read just
            /// now (another program has it open) still does: only a file that is gone, or names
            /// another pipe, does not.
            pub fn still(&self, socket: &Path) -> bool {
                match std::fs::read(socket) {
                    Ok(now) => now == self.0,
                    Err(e) => e.kind() != std::io::ErrorKind::NotFound,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::daemon::{first_id, flag, Uninstalled, GONE};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_socket_and_the_app_come_from_their_flags() {
        assert_eq!(flag(&args(&["--socket", "/x/ptyd.sock"]), "--socket"), Some("/x/ptyd.sock".into()));
        assert_eq!(flag(&args(&["-v", "--socket", "/y"]), "--socket"), Some("/y".into()));
        assert_eq!(flag(&args(&["--socket"]), "--socket"), None);
        assert_eq!(flag(&args(&["--socket", ""]), "--socket"), None);
        assert_eq!(flag(&args(&[]), "--socket"), None);
        let both = args(&["--socket", r"C:\a\ptyd.sock", "--app", r"C:\Jo Ann\mnemo-desktop.exe"]);
        assert_eq!(flag(&both, "--app"), Some(r"C:\Jo Ann\mnemo-desktop.exe".into()));
        assert_eq!(flag(&both, "--gone"), None);
    }

    #[test]
    fn ids_start_in_a_block_that_fits_a_pane_id() {
        let first = first_id();
        assert_eq!(first % 10_000, 1);
        assert!(first.checked_add(9_999).is_some());
    }

    #[test]
    fn the_app_counts_as_uninstalled_once_missing_for_long_enough_with_nobody_connected() {
        let t = Instant::now();
        let at = |s: u64| t + Duration::from_secs(s);
        let mut u = Uninstalled::new(PathBuf::from("app"), GONE);
        assert!(!u.tick_with(at(0), true, 0), "there");
        assert!(!u.tick_with(at(1), false, 0), "just gone");
        assert!(!u.tick_with(at(1 + 119), false, 0));
        assert!(u.tick_with(at(1 + 120), false, 0), "gone for GONE");

        // An installer that removed it and put it back, in time: the count starts again.
        let mut u = Uninstalled::new(PathBuf::from("app"), GONE);
        assert!(!u.tick_with(at(0), false, 0));
        assert!(!u.tick_with(at(100), true, 0));
        assert!(!u.tick_with(at(110), false, 0));
        assert!(!u.tick_with(at(200), false, 0));
        assert!(u.tick_with(at(230), false, 0));

        // An app connected is an app, wherever it runs from.
        let mut u = Uninstalled::new(PathBuf::from("app"), GONE);
        assert!(!u.tick_with(at(0), false, 1));
        assert!(!u.tick_with(at(500), false, 1));
        assert!(!u.tick_with(at(501), false, 0), "the count starts when the last one leaves");
        assert!(u.tick_with(at(621), false, 0));
    }

    #[test]
    fn the_app_is_looked_for_on_disk() {
        let dir = std::env::temp_dir().join(format!("ptyd-app-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let app = dir.join("mnemo-desktop.exe");
        std::fs::write(&app, "").unwrap();
        let mut u = Uninstalled::new(app.clone(), Duration::ZERO);
        assert!(!u.tick(Instant::now(), 0), "installed");
        std::fs::remove_file(&app).unwrap();
        assert!(u.tick(Instant::now(), 0), "uninstalled");
        let _ = std::fs::remove_dir_all(dir);
    }
}
