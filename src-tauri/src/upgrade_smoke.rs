//! `MNEMO_DESKTOP_SMOKE=reattach`: the app after an update finds a terminal the app before it
//! left running in the daemon, and uses it (#595).
//!
//! CI installs the build before this change (A), has its daemon run a shell, installs this build
//! (B) over the running app the way an update does, and starts B with this smoke and the pane's id
//! in `MNEMO_DESKTOP_SMOKE_PANE` (`scripts/upgrade-keeps-terminals.sh`). B's own client reaches
//! A's daemon here: a daemon B cannot speak to would be replaced, and the pane would be gone.
//!
//! The pane's screen is read from what `attach` hands back, not from its output alone: the page
//! B opens adopts the terminals it finds (`restore` in `src/layout/store.ts`) and takes the
//! output for itself when it does, while the snapshot is the daemon's screen whoever listens.

use crate::pty::{Event, PaneId, PtyManager};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The pane's id, from the run before the update.
pub const PANE: &str = "MNEMO_DESKTOP_SMOKE_PANE";

/// A line the pane's shell answers with a number its own echo of the line does not hold.
const ASK: &[u8] = if cfg!(windows) { b"set /a 6*7+1000000\r" } else { b"echo $((6*7+1000000))\n" };
const ANSWER: &str = "1000042";

/// Terminal `id` held and running, written to, and answering, within `within`: the pid of its
/// program, else what was found instead.
pub fn reattach(pty: &PtyManager, id: PaneId, within: Duration) -> Result<u32, String> {
    let held = pty.list()?;
    let Some(info) = held.iter().find(|i| i.id == id) else {
        return Err(format!("terminal {id} is not held: the daemon holds {:?}", held.iter().map(|i| i.id).collect::<Vec<_>>()));
    };
    if !info.alive {
        return Err(format!("terminal {id} is held, but its program (pid {}) has ended", info.pid));
    }
    let printed = Arc::new(Mutex::new(Vec::new()));
    let sink = || -> crate::pty::Sink {
        let printed = Arc::clone(&printed);
        Box::new(move |e| {
            if let Event::Output(b) = e {
                printed.lock().unwrap_or_else(|e| e.into_inner()).extend(b);
            }
        })
    };
    let mut screen = pty.attach(id, sink())?;
    pty.write(id, ASK)?;
    let deadline = Instant::now() + within;
    loop {
        let said = String::from_utf8_lossy(&printed.lock().unwrap_or_else(|e| e.into_inner())).into_owned();
        if said.contains(ANSWER) || String::from_utf8_lossy(&screen).contains(ANSWER) {
            return Ok(info.pid);
        }
        if Instant::now() >= deadline {
            return Err(format!("terminal {id} (pid {}) never answered {:?}: its screen {:?}, its output {said:?}", info.pid, String::from_utf8_lossy(ASK), String::from_utf8_lossy(&screen)));
        }
        std::thread::sleep(Duration::from_millis(250));
        screen = pty.attach(id, sink())?;
    }
}

/// The smoke: exits 0 when the pane in `MNEMO_DESKTOP_SMOKE_PANE` answers, 1 otherwise. The
/// process exits itself, as `smoke_snapshot` does (`mcp.rs`).
pub fn run<R: tauri::Runtime>(app: tauri::AppHandle<R>) {
    use tauri::Manager;
    std::thread::spawn(move || {
        let pty = &app.state::<crate::commands::PtyState>().0;
        let id = std::env::var(PANE).ok().and_then(|v| v.trim().parse::<PaneId>().ok());
        let result = match id {
            Some(id) => reattach(pty, id, Duration::from_secs(30)).map(|pid| format!("terminal {id} (pid {pid}) reattached, written to and read")),
            None => Err(format!("{PANE} names no terminal")),
        };
        match result {
            Ok(what) => {
                eprintln!("smoke: {what}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("smoke: reattach FAILED: {e}");
                std::process::exit(1);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pty::SpawnOptions;

    /// A shell waiting at its prompt, held here: the run before the update.
    fn shell(pty: &PtyManager) -> PaneId {
        let program = if cfg!(windows) { std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()) } else { "/bin/sh".into() };
        let args = if cfg!(windows) { vec!["/d".into()] } else { vec![] };
        let opts = SpawnOptions { program: Some(program), args, cwd: None, cols: 80, rows: 24, login: false };
        let id = pty.spawn(opts, Box::new(|_| {})).expect("spawn");
        if cfg!(windows) {
            // A pseudoconsole asks where the cursor is before it starts; no terminal is drawn here.
            pty.write(id, b"\x1b[1;1R").unwrap();
        }
        id
    }

    #[test]
    fn a_held_shell_is_found_written_to_and_read() {
        let pty = PtyManager::with_shell_dir(None);
        let id = shell(&pty);
        let pid = reattach(&pty, id, Duration::from_secs(30)).expect("reattached");
        assert_eq!(Some(pid), pty.pid(id));
        pty.kill(id);
    }

    #[test]
    fn a_terminal_not_held_or_ended_fails_and_says_so() {
        let pty = PtyManager::with_shell_dir(None);
        let e = reattach(&pty, 999, Duration::from_secs(1)).unwrap_err();
        assert!(e.contains("not held"), "{e}");
        let id = shell(&pty);
        pty.write(id, if cfg!(windows) { b"exit\r" } else { b"exit\n" }).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while pty.list().unwrap().iter().any(|i| i.id == id && i.alive) {
            assert!(Instant::now() < deadline, "the shell never ended");
            std::thread::sleep(Duration::from_millis(50));
        }
        let e = reattach(&pty, id, Duration::from_secs(1)).unwrap_err();
        assert!(e.contains("has ended"), "{e}");
    }

    #[test]
    fn a_shell_that_never_answers_fails_in_time() {
        let pty = PtyManager::with_shell_dir(None);
        // A program that reads nothing it is sent, and runs on.
        let (program, args): (String, Vec<String>) = if cfg!(windows) {
            // By its full path: under cargo the inherited `PATH` is too long for `cmd` to search.
            let ping = format!(r"{}\System32\PING.EXE", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()));
            (std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()), vec!["/d".into(), "/c".into(), ping, "-n".into(), "60".into(), "127.0.0.1".into(), ">nul".into()])
        } else {
            ("/bin/sleep".into(), vec!["60".into()])
        };
        let id = pty.spawn(SpawnOptions { program: Some(program), args, cwd: None, cols: 80, rows: 24, login: false }, Box::new(|_| {})).unwrap();
        if cfg!(windows) {
            pty.write(id, b"\x1b[1;1R").unwrap();
        }
        let started = Instant::now();
        let e = reattach(&pty, id, Duration::from_secs(2)).unwrap_err();
        assert!(e.contains("never answered"), "{e}");
        assert!(started.elapsed() < Duration::from_secs(10));
        pty.kill(id);
    }
}
