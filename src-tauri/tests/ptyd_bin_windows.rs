//! The real `mnemo-desktop-ptyd` on Windows, started by the app's own client (`src/pty.rs`) as
//! the app starts it: from a copy in the app dir, detached, over a named pipe. A pane's program
//! outlives the app that started it, the next app finds the same process with its screen, and
//! the daemon leaves when nothing is left for it to hold, or when its app was uninstalled.
//! `ptyd_bin.rs` is the same on macOS and Linux.

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use mnemo_desktop_lib::procs;
use mnemo_desktop_lib::pty::{Event, PaneId, PtyManager, SpawnOptions};

const BIN: &str = env!("CARGO_BIN_EXE_mnemo-desktop-ptyd");

/// A fresh app dir, with a space in its name: the daemon is started with its paths on a command
/// line, and they must come back whole.
fn scratch(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("mdp {tag}-{nanos:x}"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// What the app logs, shown with a test that fails: why it did not reach the daemon.
fn logs() {
    let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
}

fn app(socket: &Path) -> PtyManager {
    PtyManager::with_daemon(socket.to_path_buf(), PathBuf::from(BIN), None)
}

fn recorder() -> (Box<dyn Fn(Event) + Send + Sync>, mpsc::Receiver<Event>) {
    let (tx, rx) = mpsc::channel();
    (
        Box::new(move |e| {
            let _ = tx.send(e);
        }),
        rx,
    )
}

/// A pane running `script` in `cmd`, word by word: `cmd` does not read the quotes portable-pty
/// puts around a spaced argument.
fn cmd(m: &PtyManager, script: &str) -> (PaneId, mpsc::Receiver<Event>) {
    let (sink, rx) = recorder();
    let program = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into());
    let args = ["/d", "/c"].into_iter().chain(script.split(' ')).map(String::from).collect();
    let opts = SpawnOptions { program: Some(program), args, cwd: None, cols: 120, rows: 30, login: false };
    let id = m.spawn(opts, sink).expect("spawn");
    // A pseudoconsole asks where the cursor is before it starts; no terminal is drawn here.
    m.write(id, b"\x1b[1;1R").unwrap();
    (id, rx)
}

fn until(rx: &mpsc::Receiver<Event>, want: &str) -> String {
    let mut out = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && !String::from_utf8_lossy(&out).contains(want) {
        if let Ok(Event::Output(b)) = rx.recv_timeout(Duration::from_millis(50)) {
            out.extend(b);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn eventually(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !f() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Ends `pid` if a failed test left it running.
struct Reap(u32);

impl Drop for Reap {
    fn drop(&mut self) {
        if procs::alive(self.0) {
            let _ = std::process::Command::new("taskkill").args(["/F", "/T", "/PID", &self.0.to_string()]).output();
        }
    }
}

/// Set in the process that plays the first app: the socket it uses.
const FIRST_APP: &str = "MNEMO_TEST_FIRST_APP";

/// The first app, a process of its own: it opens a pane whose command runs on, says which, and
/// quits.
fn first_app(socket: &Path) {
    let m = app(socket);
    let (id, rx) = cmd(&m, "echo ready& ping -n 600 127.0.0.1");
    // `ping`'s own words are the system's language: only the address it names is the same in all.
    let out = until(&rx, "127.0.0.1");
    assert!(out.contains("ready") && out.contains("127.0.0.1"), "{out:?}");
    println!("pane {id} {}", m.pid(id).expect("a running shell"));
}

#[test]
fn a_pane_outlives_the_app_and_the_next_one_finds_the_same_process_with_its_screen() {
    logs();
    if let Some(socket) = std::env::var_os(FIRST_APP) {
        return first_app(Path::new(&socket));
    }
    let dir = scratch("keep");
    let socket = dir.join("ptyd.sock");
    let first = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_pane_outlives_the_app_and_the_next_one_finds_the_same_process_with_its_screen", "--nocapture"])
        .env(FIRST_APP, &socket)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&first.stdout);
    assert!(first.status.success(), "the first app: {said}{}", String::from_utf8_lossy(&first.stderr));
    let pane = said.lines().find_map(|l| l.strip_prefix("pane ")).unwrap_or_else(|| panic!("no pane in {said:?}"));
    let (id, shell) = pane.split_once(' ').map(|(a, b)| (a.parse::<PaneId>().unwrap(), b.trim().parse::<u32>().unwrap())).unwrap();

    // The app is gone. The daemon it started runs on, from its copy in the app dir and not from
    // beside the app, and so do the shell it holds and the command running in it.
    let daemon = procs::table().unwrap().parent(shell).expect("the shell's parent");
    let _reap = Reap(daemon);
    assert!(procs::alive(daemon) && procs::alive(shell));
    let image = PathBuf::from(procs::image_of(daemon).expect("the daemon's program"));
    let stages = std::fs::canonicalize(dir.join("ptyd")).unwrap();
    assert_eq!(image.parent().and_then(Path::parent).and_then(|p| std::fs::canonicalize(p).ok()), Some(stages), "{}", image.display());
    assert_eq!(image.file_name().unwrap(), "mnemo-desktop-ptyd.exe");
    let ping = procs::table().unwrap().children(&[shell]);
    assert!(!ping.is_empty() && ping.iter().all(|p| procs::alive(*p)), "the command the shell runs");
    // Its log is its own: it was started with no handle of the app's.
    assert!(dir.join("ptyd.log").is_file());

    // The next app finds the same pane, the same process, still running, and its screen.
    let second = app(&socket);
    let info = second.list().unwrap();
    assert_eq!(info.len(), 1, "{info:?}");
    assert!(info[0].alive && info[0].id == id && info[0].pid == shell, "{info:?}");
    let (sink, rx) = recorder();
    let snapshot = String::from_utf8_lossy(&second.attach(id, sink).unwrap()).into_owned();
    assert!(snapshot.contains("ready") && snapshot.contains("127.0.0.1"), "{snapshot:?}");
    assert!(until(&rx, "127.0.0.1").contains("127.0.0.1"), "and it is still printing");

    // Closed, the pane takes what ran in it along; with nothing left and nobody connected the
    // daemon goes, and takes its socket.
    second.kill(id);
    eventually("the pane to end", 30, || second.list().map(|l| l.is_empty()).unwrap_or(false));
    eventually("ping to end with its pane", 30, || ping.iter().all(|p| !procs::alive(*p)));
    drop(second);
    eventually("the daemon to leave", 30, || !procs::alive(daemon));
    assert!(!socket.exists());
    let _ = std::fs::remove_dir_all(dir);
}

/// An uninstall removes the app; a daemon of that app does not run on unseen with its shells.
#[test]
fn the_daemon_of_an_app_that_was_uninstalled_ends_its_terminals() {
    logs();
    let dir = scratch("gone");
    let socket = dir.join("ptyd.sock");
    let installed = dir.join("mnemo-desktop.exe");
    std::fs::write(&installed, "").unwrap();
    let mut daemon = std::process::Command::new(BIN)
        .arg("--socket")
        .arg(&socket)
        .arg("--app")
        .arg(&installed)
        .args(["--gone", "1"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let _reap = Reap(daemon.id());
    eventually("the daemon to answer", 30, || mnemo_desktop_lib::ipc::Stream::connect(&socket).is_ok());

    let m = app(&socket);
    let (id, rx) = cmd(&m, "echo up& ping -n 600 127.0.0.1");
    assert!(until(&rx, "up").contains("up"));
    let shell = m.pid(id).unwrap();
    assert_eq!(procs::table().unwrap().parent(shell), Some(daemon.id()));
    drop(m);

    // An app connected, or the app still installed: nothing ends.
    std::thread::sleep(Duration::from_millis(2_500));
    assert!(procs::alive(shell));
    std::fs::remove_file(&installed).unwrap();
    eventually("the daemon to leave", 30, || daemon.try_wait().unwrap().is_some());
    eventually("its shell to end", 30, || !procs::alive(shell));
    assert!(!socket.exists());
    let _ = std::fs::remove_dir_all(dir);
}

/// What the app after an update checks in CI (`MNEMO_DESKTOP_SMOKE=reattach`, #595), here over the
/// daemon: another app finds a shell the first one left at its prompt, while a third has taken its
/// output (the page, which adopts what it finds), writes to it and reads the answer.
#[test]
fn the_reattach_smoke_finds_a_shell_another_app_started_and_uses_it() {
    logs();
    let dir = scratch("reattach");
    let socket = dir.join("ptyd.sock");
    let first = app(&socket);
    let (sink, _rx) = recorder();
    let program = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into());
    let opts = SpawnOptions { program: Some(program), args: vec!["/d".into()], cwd: None, cols: 120, rows: 30, login: false };
    let id = first.spawn(opts, sink).unwrap();
    first.write(id, b"\x1b[1;1R").unwrap();
    let shell = first.pid(id).expect("a running shell");
    let daemon = procs::table().unwrap().parent(shell).expect("the shell's parent");
    let _reap = Reap(daemon);
    drop(first);

    let page = app(&socket);
    let (sink, _rx) = recorder();
    page.attach(id, sink).unwrap();
    let after = app(&socket);
    assert_eq!(mnemo_desktop_lib::upgrade_smoke::reattach(&after, id, Duration::from_secs(30)), Ok(shell));
    assert!(mnemo_desktop_lib::upgrade_smoke::reattach(&after, id + 1, Duration::from_secs(1)).unwrap_err().contains("not held"));

    after.kill(id);
    eventually("the pane to end", 30, || after.list().map(|l| l.is_empty()).unwrap_or(false));
    drop((page, after));
    eventually("the daemon to leave", 30, || !procs::alive(daemon));
    let _ = std::fs::remove_dir_all(dir);
}
