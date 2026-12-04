//! How the app starts its terminal daemon on Windows (`client.rs`, `start`).
//!
//! **From a copy.** Windows lets nobody write over or delete a program while it runs, nor the
//! `conpty.dll` it loaded, nor the `OpenConsole.exe` each of its terminals runs on. Started from
//! the folder the app was installed in, the daemon would hold all three there for as long as a
//! terminal runs, and the installer, which writes every file of the app in place, would fail on
//! them. So the daemon runs from `ptyd/<name>/` in the app dir: itself and, when the app has
//! them beside it, `conpty.dll` and `x64/OpenConsole.exe`, laid out as they are beside the app
//! (`vendor/conpty/README.md`). The folder is named by what is in it: a build is copied once, and
//! a new build's goes beside the one the daemon of the build before runs from, which runs on. A
//! copy that no daemon runs is removed when the next one is made.
//!
//! **Detached.** `DETACHED_PROCESS`: no console, so no console window, and no Ctrl+C from the
//! one `tauri dev` ran in. `CREATE_BREAKAWAY_FROM_JOB`: out of a job the app was started in,
//! which may take everything in it along when it closes, wherever that job lets it out. And no
//! handle of the app's: std's `Command` hands a child every handle the app has that can be
//! inherited (the output pipes of whatever started the app), and a daemon holding one would keep
//! whoever reads it waiting for an end that does not come while a terminal runs.

use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where the copies live, in the folder of the daemon's socket (the app dir).
pub const STAGES: &str = "ptyd";

/// What runs with the daemon when the app has it beside itself: the pseudoconsole it ships.
const BESIDE: [&str; 2] = ["conpty.dll", "x64/OpenConsole.exe"];

/// How old a half-made copy (`.<name>.<pid>-…`) must be before another start takes it for one
/// that was cut short rather than one being made.
const HALF_MADE: Duration = Duration::from_secs(600);

/// A copy's files: each path relative to it, and what it holds. The daemon comes first.
type Files = Vec<(PathBuf, Vec<u8>)>;

/// The daemon at `bin` and what runs with it from beside it.
fn files_of(bin: &Path) -> io::Result<Files> {
    let name = bin.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("{} names no file", bin.display())))?;
    let mut files = vec![(PathBuf::from(name), std::fs::read(bin)?)];
    let dir = bin.parent().unwrap_or(Path::new(""));
    for rel in BESIDE {
        match std::fs::read(dir.join(rel)) {
            Ok(bytes) => files.push((PathBuf::from(rel), bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(files)
}

/// A copy's folder name: what is in it, hashed. Another build, or another `conpty.dll`, is
/// another folder.
fn name_of(files: &Files) -> String {
    let mut h = Sha256::new();
    for (rel, bytes) in files {
        h.update(rel.to_string_lossy().as_bytes());
        h.update([0]);
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    }
    h.finalize()[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `dir` holds each of `files`. A copy is renamed into place whole, so one that is there
/// was complete; this finds one that `prune` was cut short in, or that someone emptied.
fn holds(dir: &Path, files: &Files) -> bool {
    files.iter().all(|(rel, bytes)| std::fs::metadata(dir.join(rel)).is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64))
}

fn write_into(dir: &Path, files: &Files) -> io::Result<()> {
    for (rel, bytes) in files {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap_or(dir))?;
        std::fs::write(&path, bytes)?;
    }
    Ok(())
}

/// The daemon at `bin` copied into `stages`, with what runs beside it, and the path of the copy
/// to start. Copies no daemon runs from any more are removed.
pub fn stage(bin: &Path, stages: &Path) -> io::Result<PathBuf> {
    let files = files_of(bin)?;
    let name = name_of(&files);
    let dest = stages.join(&name);
    if !holds(&dest, &files) {
        std::fs::create_dir_all(stages)?;
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let half = stages.join(format!(".{name}.{}-{nanos:x}", std::process::id()));
        let made = write_into(&half, &files).and_then(|()| {
            if dest.exists() {
                std::fs::remove_dir_all(&dest)?;
            }
            std::fs::rename(&half, &dest)
        });
        if let Err(e) = made {
            let _ = std::fs::remove_dir_all(&half);
            // Another start made the same copy meanwhile.
            if !holds(&dest, &files) {
                return Err(e);
            }
        }
    }
    prune(stages, &name, &files[0].0);
    Ok(dest.join(&files[0].0))
}

/// Removes every copy in `stages` but `keep` whose daemon is not running. Its `program` goes
/// first, which Windows refuses while it runs: a copy a daemon runs from is left whole, never
/// without the `OpenConsole.exe` its next terminal needs.
fn prune(stages: &Path, keep: &str, program: &Path) {
    for entry in std::fs::read_dir(stages).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let path = entry.path();
        if name == keep || !path.is_dir() {
            continue;
        }
        let young = || entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().map_or(true, |age| age < HALF_MADE));
        if name.to_string_lossy().starts_with('.') && young() {
            continue;
        }
        match std::fs::remove_file(path.join(program)) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => continue,
        }
        let _ = std::fs::remove_dir_all(&path);
    }
}

/// `arg` as the C runtime reads a command line back into arguments (and so std's `args`): in
/// double quotes when it has a space, a tab or a quote in it, or nothing at all; a quote inside
/// escaped, and the backslashes before a quote, its own or the closing one, doubled.
fn quote(arg: &OsStr, line: &mut Vec<u16>) {
    let (space, tab, dq, bs) = (u16::from(b' '), u16::from(b'\t'), u16::from(b'"'), u16::from(b'\\'));
    let units: Vec<u16> = arg.encode_wide().collect();
    if !units.is_empty() && !units.iter().any(|&c| c == space || c == tab || c == dq) {
        line.extend(units);
        return;
    }
    line.push(dq);
    let mut backslashes = 0;
    for c in units {
        if c == bs {
            backslashes += 1;
        } else {
            if c == dq {
                line.extend(std::iter::repeat(bs).take(backslashes + 1));
            }
            backslashes = 0;
        }
        line.push(c);
    }
    line.extend(std::iter::repeat(bs).take(backslashes));
    line.push(dq);
}

/// The command line that runs `program` with `args`, NUL-terminated.
fn command_line(program: &OsStr, args: &[&OsStr]) -> Vec<u16> {
    let mut line = Vec::new();
    for (i, arg) in std::iter::once(program).chain(args.iter().copied()).enumerate() {
        if i > 0 {
            line.push(u16::from(b' '));
        }
        quote(arg, &mut line);
    }
    line.push(0);
    line
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

/// Starts `program` with `args` in `cwd`, detached from the app (see above), and returns its
/// pid.
pub fn detached(program: &Path, args: &[&OsStr], cwd: &Path) -> io::Result<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED};
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOW,
    };
    let (exe, dir) = (wide(program.as_os_str()), wide(cwd.as_os_str()));
    let line = command_line(program.as_os_str(), args);
    let base = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    let mut flags = base | CREATE_BREAKAWAY_FROM_JOB;
    loop {
        let mut line = line.clone();
        // SAFETY: zeroed is a valid STARTUPINFOW and PROCESS_INFORMATION. No standard handles:
        // the daemon writes its own log, and a null handle is one std writes nothing to.
        let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        si.dwFlags = STARTF_USESTDHANDLES;
        let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: every string is NUL-terminated and outlives the call; `line` is writable, as
        // the call wants it; nothing is inherited (`bInheritHandles` 0).
        let ok = unsafe { CreateProcessW(exe.as_ptr(), line.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, flags, std::ptr::null(), dir.as_ptr(), &si, &mut pi) };
        if ok != 0 {
            // SAFETY: the two handles the call returned, closed once: the daemon is not waited for.
            unsafe {
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
            }
            return Ok(pi.dwProcessId);
        }
        let e = io::Error::last_os_error();
        // A job that lets nothing out: started in it, the daemon may end with the app.
        if flags != base && e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
            log::warn!("the terminal daemon cannot leave the job the app runs in: it may end when the app does");
            flags = base;
            continue;
        }
        return Err(e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(line: &[u16]) -> String {
        String::from_utf16(line.strip_suffix(&[0]).expect("NUL-terminated")).unwrap()
    }

    #[test]
    fn a_command_line_quotes_only_what_needs_it_as_the_c_runtime_reads_it() {
        let line = |args: &[&str]| text(&command_line(OsStr::new(r"C:\a\ptyd.exe"), &args.iter().map(OsStr::new).collect::<Vec<_>>()));
        assert_eq!(line(&["--socket", r"C:\Users\me\.mnemo-desktop\ptyd.sock"]), r"C:\a\ptyd.exe --socket C:\Users\me\.mnemo-desktop\ptyd.sock");
        assert_eq!(line(&[r"C:\Users\Jo Ann\x.sock"]), r#"C:\a\ptyd.exe "C:\Users\Jo Ann\x.sock""#);
        // A folder with a space, ending in a backslash: the closing quote is not escaped.
        assert_eq!(line(&[r"C:\Jo Ann\"]), r#"C:\a\ptyd.exe "C:\Jo Ann\\""#);
        assert_eq!(line(&[r#"a"b"#, r#"c\"d"#, ""]), r#"C:\a\ptyd.exe "a\"b" "c\\\"d" """#);
        assert_eq!(line(&["tab\there"]), "C:\\a\\ptyd.exe \"tab\there\"");
    }

    /// A program on disk standing in for the daemon: what `stage` copies is bytes.
    fn build(dir: &Path, conpty: bool) -> PathBuf {
        std::fs::create_dir_all(dir.join("x64")).unwrap();
        let bin = dir.join("mnemo-desktop-ptyd.exe");
        std::fs::write(&bin, b"daemon v1").unwrap();
        if conpty {
            std::fs::write(dir.join("conpty.dll"), b"conpty").unwrap();
            std::fs::write(dir.join("x64").join("OpenConsole.exe"), b"host").unwrap();
        }
        bin
    }

    fn stages_in(stages: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(stages).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_build_is_copied_once_with_its_pseudoconsole_laid_out_as_beside_the_app() {
        let root = crate::testutil::temp_dir("stage-once");
        let bin = build(&root.join("install"), true);
        let stages = root.join("app").join(STAGES);
        let exe = stage(&bin, &stages).unwrap();
        let dir = exe.parent().unwrap();
        assert_eq!(dir.parent().unwrap(), stages);
        assert_eq!(exe.file_name().unwrap(), "mnemo-desktop-ptyd.exe");
        assert_eq!(std::fs::read(&exe).unwrap(), b"daemon v1");
        assert_eq!(std::fs::read(dir.join("conpty.dll")).unwrap(), b"conpty");
        assert_eq!(std::fs::read(dir.join("x64").join("OpenConsole.exe")).unwrap(), b"host");
        // Again: the same copy, not written a second time, and no half-made one left behind.
        let before = std::fs::metadata(&exe).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(stage(&bin, &stages).unwrap(), exe);
        assert_eq!(std::fs::metadata(&exe).unwrap().modified().unwrap(), before);
        assert_eq!(stages_in(&stages).len(), 1, "{:?}", stages_in(&stages));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn without_a_pseudoconsole_beside_it_the_daemon_alone_is_copied() {
        let root = crate::testutil::temp_dir("stage-alone");
        let bin = build(&root.join("target"), false);
        let exe = stage(&bin, &root.join(STAGES)).unwrap();
        let dir = exe.parent().unwrap();
        assert!(exe.is_file());
        assert!(!dir.join("conpty.dll").exists() && !dir.join("x64").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn another_build_or_another_pseudoconsole_is_another_copy_and_the_last_one_is_removed() {
        let root = crate::testutil::temp_dir("stage-next");
        let install = root.join("install");
        let bin = build(&install, true);
        let stages = root.join(STAGES);
        let first = stage(&bin, &stages).unwrap();
        std::fs::write(&bin, b"daemon v2").unwrap();
        let second = stage(&bin, &stages).unwrap();
        assert_ne!(first.parent(), second.parent());
        assert!(!first.parent().unwrap().exists(), "no daemon ran from the first copy: it is gone");
        std::fs::write(install.join("conpty.dll"), b"conpty 2").unwrap();
        let third = stage(&bin, &stages).unwrap();
        assert_ne!(second.parent(), third.parent());
        assert_eq!(stages_in(&stages), vec![third.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned()]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_copy_cut_short_is_made_again_and_one_being_made_is_left_alone() {
        let root = crate::testutil::temp_dir("stage-short");
        let bin = build(&root.join("install"), true);
        let stages = root.join(STAGES);
        let exe = stage(&bin, &stages).unwrap();
        // A prune cut short after the program went, or someone emptied the folder.
        std::fs::remove_file(exe.parent().unwrap().join("x64").join("OpenConsole.exe")).unwrap();
        assert_eq!(stage(&bin, &stages).unwrap(), exe);
        assert!(exe.parent().unwrap().join("x64").join("OpenConsole.exe").is_file());
        // Another start's copy on its way: younger than `HALF_MADE`, so not touched.
        let making = stages.join(".0123456789abcdef.1-ff");
        std::fs::create_dir_all(&making).unwrap();
        std::fs::write(making.join("mnemo-desktop-ptyd.exe"), b"half").unwrap();
        stage(&bin, &stages).unwrap();
        assert!(making.join("mnemo-desktop-ptyd.exe").is_file());
        let _ = std::fs::remove_dir_all(root);
    }

    /// The program of a copy a daemon runs from cannot be deleted, so the copy is kept whole.
    #[test]
    fn a_copy_a_program_still_runs_from_is_kept_whole() {
        let root = crate::testutil::temp_dir("stage-running");
        let stages = root.join(STAGES);
        let busy = stages.join("0000000000000000");
        std::fs::create_dir_all(busy.join("x64")).unwrap();
        // A real program, running from the copy: Windows' own `ping`, waiting.
        let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        std::fs::copy(Path::new(&system).join("System32").join("PING.EXE"), busy.join("mnemo-desktop-ptyd.exe")).unwrap();
        std::fs::write(busy.join("x64").join("OpenConsole.exe"), b"host").unwrap();
        let mut running = crate::proc::command(busy.join("mnemo-desktop-ptyd.exe")).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let bin = build(&root.join("install"), true);
        let exe = stage(&bin, &stages).unwrap();
        assert!(busy.join("mnemo-desktop-ptyd.exe").is_file() && busy.join("x64").join("OpenConsole.exe").is_file(), "a running copy keeps every file");
        running.kill().unwrap();
        running.wait().unwrap();
        stage(&bin, &stages).unwrap();
        assert!(!busy.exists(), "once nothing runs from it, it goes");
        assert!(exe.is_file());
        let _ = std::fs::remove_dir_all(root);
    }
}
