//! A terminal's screen and scrollback, kept beside its PTY (`host.rs`) so that a pane attaching
//! to a shell that kept running — the page reloaded, or the app quit and the daemon kept the
//! shell — is drawn as it was left, and not as an empty terminal.
//!
//! vt100 does the emulation. This adds what vt100 does not keep and a fresh xterm needs back:
//! the title, the folder the shell last reported (OSC 7, or OSC 9;9 on Windows), focus reporting
//! and the cursor shape.
//!
//! It also reads what the program says of itself with OSC 7501, the Program Status Protocol
//! (`Report`), and answers the probe that turns those reports on (`answers`). Claude Code asks
//! `ESC ] 7501 ; ? ST` once as it starts and reports only if a reply starting with `?` comes
//! back; it asks when it starts, which may be while no pane is attached, so the answer comes
//! from here, beside the PTY, and not from the pane's xterm.
//!
//! Measured on Claude Code 2.1.336 (2026-12-03, Windows 11, portable-pty 0.9 with the ConPTY
//! 1.24 the installer ships, the probe answered as here; `recorded_reports_read_as_states` replays
//! the bytes): a turn is `working` then `done`; a permission prompt is `blocked` with
//! `kind=permission` and `msg` "approve Bash: …"; an AskUserQuestion is `blocked` with
//! `kind=question` and `msg` "answer: …"; Esc on a prompt and Ctrl+C in a turn are `idle`; the
//! prompt left alone stays `done`; a subagent reports under an `id` of its own, ending with
//! `state=clear:id=…`, while the session's report goes on; `claude attach` asks too and is told
//! the background session's state at once; quitting or detaching is `state=clear`. Unanswered,
//! it sends nothing. Through the ConPTY in Windows itself the probe comes out but the answer
//! never reaches it, so a pane there never reports.
//!
//! Shared by the app and the daemon binary, which includes this file by path: it names nothing
//! outside `std` and its crates.

use super::wire::Report;
use base64::Engine as _;
use std::fmt::Write as _;

/// Lines kept above the screen. A cell costs 32 bytes, so a full 120-column scrollback is about
/// 19 MB; xterm keeps 10 000 lines of its own on the page.
pub const SCROLLBACK: usize = 5_000;

/// The answer to an OSC 7501 probe: it starts with `?`, which is all Claude Code looks for.
pub const PROBE_ANSWER: &[u8] = b"\x1b]7501;?\x1b\\";

/// What the program set that vt100 ignores.
#[derive(Default)]
struct Extras {
    title: Option<Vec<u8>>,
    cwd: Option<String>,
    focus: bool,
    cursor_shape: Option<u16>,
    /// The program's own OSC 7501 report, and whether it changed since `report_change` looked.
    report: Option<Report>,
    report_changed: bool,
    /// OSC 7501 probes not answered yet.
    probes: usize,
}

impl Extras {
    fn program_status(&mut self, data: &[u8]) {
        if data.starts_with(b"?") {
            self.probes += 1;
            return;
        }
        let Some(next) = parse_report(data) else { return };
        if self.report != next {
            self.report = next;
            self.report_changed = true;
        }
    }
}

impl vt100::Callbacks for Extras {
    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        self.title = Some(title.to_vec());
    }

    fn unhandled_osc(&mut self, _: &mut vt100::Screen, params: &[&[u8]]) {
        // vt100 splits on `;`, which neither base64 nor a report's own fields hold.
        if let [b"7501", rest @ ..] = params {
            return self.program_status(&rest.join(&b';'));
        }
        // vt100 splits on `;`, which a folder may hold.
        let path = match params {
            [b"7", rest @ ..] => parse_osc7(&rest.join(&b';')),
            [b"9", b"9", rest @ ..] => parse_osc9_9(&rest.join(&b';')),
            _ => None,
        };
        if let Some(path) = path {
            self.cwd = Some(path);
        }
    }

    fn unhandled_csi(&mut self, _: &mut vt100::Screen, i1: Option<u8>, _: Option<u8>, params: &[&[u16]], c: char) {
        match (i1, c) {
            (Some(b'?'), 'h' | 'l') if params.iter().any(|p| p.first() == Some(&1004)) => self.focus = c == 'h',
            // DECSCUSR: 0 is the terminal's default shape.
            (Some(b' '), 'q') => self.cursor_shape = params.first().and_then(|p| p.first()).copied().filter(|&n| n != 0),
            _ => {}
        }
    }
}

/// `file://host/path` → the path, percent-decoded; `None` when it is not a file URL or not UTF-8.
/// On Windows the path is a drive's however it was spelled (`windows_path`). The same reading
/// as `src/terminal/osc7.ts`.
pub fn parse_osc7(data: &[u8]) -> Option<String> {
    osc7_on(data, cfg!(windows))
}

fn osc7_on(data: &[u8], windows: bool) -> Option<String> {
    let rest = data.strip_prefix(b"file://")?;
    let path = &rest[rest.iter().position(|&b| b == b'/')?..];
    let mut out = Vec::with_capacity(path.len());
    let mut i = 0;
    while i < path.len() {
        if path[i] == b'%' {
            let hex = std::str::from_utf8(path.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(path[i]);
            i += 1;
        }
    }
    let path = String::from_utf8(out).ok()?;
    Some(if windows { windows_path(&path) } else { path })
}

/// A Windows folder as a POSIX-spelled report names it, as `C:/rest`: a file URL's `/C:/rest`,
/// Git Bash's (MSYS) `/c/rest`, Cygwin's `/cygdrive/c/rest`. Anything else is kept as it came.
fn windows_path(path: &str) -> String {
    let p = path.strip_prefix("/cygdrive").filter(|r| r.starts_with('/')).unwrap_or(path);
    let b = p.as_bytes();
    let drive = |rest: &str| format!("{}:/{}", (b[1] as char).to_ascii_uppercase(), rest.trim_start_matches('/'));
    match b {
        [b'/', l, b':', ..] if l.is_ascii_alphabetic() => drive(&p[3..]),
        [b'/', l] if l.is_ascii_alphabetic() => drive(""),
        [b'/', l, b'/', ..] if l.is_ascii_alphabetic() => drive(&p[3..]),
        _ => path.to_string(),
    }
}

/// OSC 9;9's folder (ConEmu's, read by Windows Terminal; sent by cmd's and PowerShell's prompt
/// here, by WSL and starship there): the path as the shell spells it, maybe in double quotes.
/// The same reading as `src/terminal/osc7.ts`.
pub fn parse_osc9_9(data: &[u8]) -> Option<String> {
    let s = std::str::from_utf8(data).ok()?;
    let s = s.strip_prefix('"').and_then(|r| r.strip_suffix('"')).unwrap_or(s);
    (!s.is_empty()).then(|| s.to_string())
}

/// The states and kinds a report may carry; anything else is not read.
const STATES: [&str; 5] = ["idle", "working", "done", "blocked", "error"];
const KINDS: [&str; 3] = ["permission", "question", "auth"];

/// An OSC 7501 report after `7501;` (`state=working:app=claude-code[:id=…][:kind=…][:progress=…]
/// [:title=…][:msg=…]`, title and msg in base64) as the program's own: `Some(None)` when it says
/// `state=clear`, `None` when it is about one of the program's subagents (it has an `id`) or is
/// not a report this reads. A `kind` is kept only on `blocked`, which is the only state it goes
/// with.
pub fn parse_report(data: &[u8]) -> Option<Option<Report>> {
    let text = std::str::from_utf8(data).ok()?;
    let (mut state, mut kind, mut msg) = (None, None, None);
    for field in text.split(':') {
        match field.split_once('=') {
            Some(("state", v)) => state = Some(v),
            Some(("id", _)) => return None,
            Some(("kind", v)) => kind = KINDS.contains(&v).then_some(v),
            Some(("msg", v)) => msg = base64::engine::general_purpose::STANDARD.decode(v).ok().map(|b| String::from_utf8_lossy(&b).into_owned()),
            _ => {}
        }
    }
    match state? {
        "clear" => Some(None),
        s if STATES.contains(&s) => Some(Some(Report {
            state: s.to_string(),
            kind: kind.filter(|_| s == "blocked").map(str::to_string),
            msg: msg.filter(|m| !m.is_empty()),
        })),
        _ => None,
    }
}

pub struct Screen {
    vt: vt100::Parser<Extras>,
}

impl Screen {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self { vt: vt100::Parser::new_with_callbacks(rows.max(1), cols.max(1), SCROLLBACK, Extras::default()) }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.vt.process(bytes);
        // RIS (`reset`) puts every mode back; vt100 does its own, these are ours.
        if bytes.windows(2).any(|w| w == b"\x1bc") {
            let x = self.vt.callbacks_mut();
            x.focus = false;
            x.cursor_shape = None;
        }
    }

    /// A shorter screen keeps the cursor's row and the rows above it, as xterm does: the top rows
    /// scroll into the scrollback first. vt100 alone cuts the bottom rows off, which are the newest
    /// output, and a view drawn from this screen after a smaller one closed would come back
    /// without them (#423). A narrower one still cuts each screen row at the new width.
    pub fn resize(&mut self, rows: u16, cols: u16) {
        let rows = rows.max(1);
        let screen = self.vt.screen();
        let cursor = screen.cursor_position().0;
        // The alternate screen has no scrollback, and its program draws it again at the new size.
        if !screen.alternate_screen() && cursor >= rows {
            let up = cursor + 1 - rows;
            self.vt.process(format!("\x1b[{up}S\x1b[{up}A").as_bytes());
        }
        self.vt.screen_mut().set_size(rows, cols.max(1));
    }

    /// The folder the shell last reported, if it reports one.
    pub fn cwd(&self) -> Option<&str> {
        self.vt.callbacks().cwd.as_deref()
    }

    /// What is owed to the program, to write into its terminal: an answer to each OSC 7501
    /// probe fed since this was last asked. Empty when nothing is.
    pub fn answers(&mut self) -> Vec<u8> {
        PROBE_ANSWER.repeat(std::mem::take(&mut self.vt.callbacks_mut().probes))
    }

    /// The program's report, when it changed since this was last asked: `Some(None)` once it
    /// cleared it.
    pub fn report_change(&mut self) -> Option<Option<Report>> {
        let x = self.vt.callbacks_mut();
        std::mem::take(&mut x.report_changed).then(|| x.report.clone())
    }

    /// The program's report as it stands.
    pub fn report(&self) -> Option<&Report> {
        self.vt.callbacks().report.as_ref()
    }

    /// Bytes that draw this terminal again in an empty xterm: `CSI 8 ; rows ; cols t` first, the
    /// size it was drawn at (the pane sizes itself to it, then refits and reflows); the scrollback,
    /// each line in its colours, pushed above the screen; the screen, cursor and input modes
    /// (bracketed paste, application keys, mouse); then focus reporting, cursor shape, title and
    /// folder.
    ///
    /// A program on the alternate screen (vim, less) comes back on it, but the main screen and its
    /// scrollback do not: vt100 keeps them out of reach until the program leaves.
    pub fn snapshot(&mut self) -> Vec<u8> {
        let (rows, cols) = self.vt.screen().size();
        let mut out = format!("\x1b[8;{rows};{cols}t").into_bytes();
        if self.vt.screen().alternate_screen() {
            out.extend_from_slice(b"\x1b[?1049h");
        } else {
            self.write_scrollback(&mut out, rows, cols);
        }
        out.extend(self.vt.screen().state_formatted());
        let x = self.vt.callbacks();
        if x.focus {
            out.extend_from_slice(b"\x1b[?1004h");
        }
        let mut tail = String::new();
        if let Some(n) = x.cursor_shape {
            let _ = write!(tail, "\x1b[{n} q");
        }
        if let Some(title) = &x.title {
            let title: String = String::from_utf8_lossy(title).chars().filter(|c| !c.is_control()).collect();
            let _ = write!(tail, "\x1b]2;{title}\x07");
        }
        if let Some(cwd) = &x.cwd {
            let _ = write!(tail, "\x1b]7;file://{}\x07", percent_encode(cwd));
        }
        out.extend_from_slice(tail.as_bytes());
        out
    }

    /// Every scrollback line, oldest first, then enough line feeds that all of them scroll into
    /// xterm's history before the screen is drawn over the visible rows. A line vt100 wrapped goes
    /// on without a line break, so xterm reflows it as one line when the pane is resized.
    fn write_scrollback(&mut self, out: &mut Vec<u8>, rows: u16, cols: u16) {
        let screen = self.vt.screen_mut();
        screen.set_scrollback(usize::MAX);
        let total = screen.scrollback();
        let mut done = 0;
        while done < total {
            // Scrolled back by `total - done`, the view starts at scrollback line `done`.
            screen.set_scrollback(total - done);
            let take = (total - done).min(usize::from(rows));
            let lines: Vec<Vec<u8>> = screen.rows_formatted(0, cols).take(take).collect();
            for (i, line) in lines.into_iter().enumerate() {
                out.extend(line);
                // Each row is formatted from default attributes.
                out.extend_from_slice(b"\x1b[m");
                let last = done + i + 1 == total;
                if last || !screen.row_wrapped(i as u16) {
                    out.extend_from_slice(b"\r\n");
                }
            }
            done += take;
        }
        screen.set_scrollback(0);
        if total > 0 {
            out.extend(std::iter::repeat(b'\n').take(usize::from(rows) - 1));
        }
    }
}

/// A path as OSC 7 carries it: bytes outside the unreserved set and `/` as `%XX`.
fn percent_encode(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for &b in path.as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What an xterm of the same size shows after the snapshot: a vt100 standing in for it.
    fn replay(snapshot: &[u8], rows: u16, cols: u16) -> vt100::Parser {
        let mut p = vt100::Parser::new(rows, cols, 10_000);
        p.process(snapshot);
        p
    }

    /// Every line of `p`, history first, as text.
    fn all_lines(p: &mut vt100::Parser) -> Vec<String> {
        let screen = p.screen_mut();
        screen.set_scrollback(usize::MAX);
        let back = screen.scrollback();
        let (rows, cols) = screen.size();
        let mut out = Vec::new();
        let mut done = 0;
        while done < back {
            screen.set_scrollback(back - done);
            let take = (back - done).min(usize::from(rows));
            out.extend(screen.rows(0, cols).take(take));
            done += take;
        }
        screen.set_scrollback(0);
        out.extend(screen.rows(0, cols));
        out
    }

    #[test]
    fn the_screen_and_cursor_come_back() {
        let mut s = Screen::new(5, 20);
        s.feed(b"$ echo hi\r\nhi\r\n$ ");
        let snap = s.snapshot();
        assert!(snap.starts_with(b"\x1b[8;5;20t"), "{:?}", String::from_utf8_lossy(&snap));
        let p = replay(&snap, 5, 20);
        assert_eq!(p.screen().contents(), s.vt.screen().contents());
        assert!(p.screen().contents().starts_with("$ echo hi\nhi\n$"));
        assert_eq!(p.screen().cursor_position(), (2, 2));
    }

    #[test]
    fn scrollback_comes_back_above_the_screen_in_order() {
        let mut s = Screen::new(4, 10);
        for n in 1..=30 {
            s.feed(format!("line {n}\r\n").as_bytes());
        }
        let mut p = replay(&s.snapshot(), 4, 10);
        let lines = all_lines(&mut p);
        let text: Vec<&str> = lines.iter().map(|l| l.trim_end()).filter(|l| !l.is_empty()).collect();
        let want: Vec<String> = (1..=30).map(|n| format!("line {n}")).collect();
        assert_eq!(text, want);
        // The screen is the screen, not history pushed down: the last lines, cursor below them.
        assert_eq!(p.screen().contents(), "line 28\nline 29\nline 30");
        assert_eq!(p.screen().cursor_position(), (3, 0));
    }

    #[test]
    fn colours_in_scrollback_survive() {
        let mut s = Screen::new(3, 20);
        s.feed(b"\x1b[31mred\x1b[m plain\r\n");
        // A line that ends coloured does not colour the next.
        s.feed(b"\x1b[42mgreen to the end\r\n\x1b[mplain\r\n");
        for _ in 0..10 {
            s.feed(b"x\r\n");
        }
        let mut p = replay(&s.snapshot(), 3, 20);
        p.screen_mut().set_scrollback(usize::MAX);
        let top = p.screen().cell(0, 0).expect("a cell");
        assert_eq!(top.contents(), "r");
        assert_eq!(top.fgcolor(), vt100::Color::Idx(1));
        assert_eq!(p.screen().cell(0, 4).unwrap().fgcolor(), vt100::Color::Default);
        assert_eq!(p.screen().cell(1, 0).unwrap().bgcolor(), vt100::Color::Idx(2));
        assert_eq!(p.screen().cell(2, 0).unwrap().contents(), "p");
        assert_eq!(p.screen().cell(2, 0).unwrap().bgcolor(), vt100::Color::Default);
    }

    #[test]
    fn a_wrapped_line_in_scrollback_stays_one_line() {
        let mut s = Screen::new(3, 10);
        s.feed(b"abcdefghijklmnopqrstuvwxy\r\n");
        for _ in 0..6 {
            s.feed(b"-\r\n");
        }
        let snap = s.snapshot();
        let text = String::from_utf8_lossy(&snap);
        // No line break inside it: xterm keeps it as one line and reflows it.
        assert!(text.contains("abcdefghij\x1b[mklmnopqrst\x1b[muvwxy"), "{text:?}");
        let mut p = replay(&snap, 3, 10);
        p.screen_mut().set_scrollback(usize::MAX);
        assert!(p.screen().row_wrapped(0) && p.screen().row_wrapped(1) && !p.screen().row_wrapped(2));
    }

    #[test]
    fn nothing_scrolled_means_no_line_feeds_before_the_screen() {
        let mut s = Screen::new(5, 20);
        s.feed(b"one\r\n");
        let snap = s.snapshot();
        let after_size = &snap[b"\x1b[8;5;20t".len()..];
        assert!(!after_size.starts_with(b"\n"), "{:?}", String::from_utf8_lossy(&snap));
    }

    #[test]
    fn modes_title_and_folder_come_back() {
        let mut s = Screen::new(5, 20);
        s.feed(b"\x1b[?2004h\x1b[?1004h\x1b[5 q\x1b]0;claude\x07\x1b]7;file://mac/Users/me/a%20dir\x07");
        assert_eq!(s.cwd(), Some("/Users/me/a dir"));
        let snap = String::from_utf8_lossy(&s.snapshot()).into_owned();
        for want in ["\x1b[?2004h", "\x1b[?1004h", "\x1b[5 q", "\x1b]2;claude\x07", "\x1b]7;file:///Users/me/a%20dir\x07"] {
            assert!(snap.contains(want), "{want:?} missing from {snap:?}");
        }

        s.feed(b"\x1b[?1004l\x1b[0 q\x1b[?2004l");
        let snap = String::from_utf8_lossy(&s.snapshot()).into_owned();
        assert!(!snap.contains("\x1b[?1004h") && !snap.contains(" q") && !snap.contains("\x1b[?2004h"), "{snap:?}");
    }

    #[test]
    fn reset_turns_our_modes_off() {
        let mut s = Screen::new(5, 20);
        s.feed(b"\x1b[?1004h\x1b[3 q");
        s.feed(b"\x1bc");
        let snap = String::from_utf8_lossy(&s.snapshot()).into_owned();
        assert!(!snap.contains("\x1b[?1004h") && !snap.contains("\x1b[3 q"), "{snap:?}");
    }

    #[test]
    fn the_alternate_screen_comes_back_on_the_alternate_screen() {
        let mut s = Screen::new(4, 20);
        s.feed(b"shell\r\n\x1b[?1049h\x1b[H\x1b[2Jvim here");
        let snap = s.snapshot();
        let p = replay(&snap, 4, 20);
        assert!(p.screen().alternate_screen());
        assert_eq!(p.screen().contents(), "vim here");
    }

    #[test]
    fn a_resize_is_what_the_next_snapshot_says() {
        let mut s = Screen::new(5, 20);
        s.resize(30, 100);
        assert!(s.snapshot().starts_with(b"\x1b[8;30;100t"));
    }

    #[test]
    fn a_shorter_screen_keeps_the_newest_lines() {
        let mut s = Screen::new(10, 20);
        for n in 1..=9 {
            s.feed(format!("line {n}\r\n").as_bytes());
        }
        s.feed(b"$ newest");
        // Shown smaller (a popup, a drawer), then at the pane's size again.
        s.resize(4, 20);
        assert_eq!(s.vt.screen().contents(), "line 7\nline 8\nline 9\n$ newest");
        assert_eq!(s.vt.screen().cursor_position(), (3, 8));
        s.resize(10, 20);
        let mut p = replay(&s.snapshot(), 10, 20);
        let lines = all_lines(&mut p);
        let text: Vec<&str> = lines.iter().map(|l| l.trim_end()).filter(|l| !l.is_empty()).collect();
        let mut want: Vec<String> = (1..=9).map(|n| format!("line {n}")).collect();
        want.push("$ newest".into());
        assert_eq!(text, want);
        // The shell goes on where it was.
        s.feed(b"!");
        assert!(s.vt.screen().contents().ends_with("$ newest!"), "{:?}", s.vt.screen().contents());
    }

    #[test]
    fn a_shorter_screen_with_room_above_the_cursor_moves_nothing() {
        let mut s = Screen::new(10, 20);
        s.feed(b"$ ls\r\na b\r\n$ ");
        s.resize(4, 20);
        assert_eq!(s.vt.screen().contents(), "$ ls\na b\n$ ");
        assert_eq!(s.vt.screen().cursor_position(), (2, 2));
    }

    #[test]
    fn windows_reports_read_as_a_drive_in_every_spelling() {
        assert_eq!(osc7_on(b"file://pc/C:/Users/me/a%20b", true).as_deref(), Some("C:/Users/me/a b"));
        assert_eq!(osc7_on(b"file:///c:/x", true).as_deref(), Some("C:/x"));
        // Git Bash, as the bash integration sends `$PWD` there.
        assert_eq!(osc7_on(b"file://pc/c/Users/me/repo", true).as_deref(), Some("C:/Users/me/repo"));
        assert_eq!(osc7_on(b"file://pc/d", true).as_deref(), Some("D:/"));
        assert_eq!(osc7_on(b"file://pc/cygdrive/e/w", true).as_deref(), Some("E:/w"));
        // Not a drive: as it came. On macOS and Linux `/c/x` is a folder like any other.
        assert_eq!(osc7_on(b"file://pc/home/me", true).as_deref(), Some("/home/me"));
        assert_eq!(osc7_on(b"file://pc/c/Users", false).as_deref(), Some("/c/Users"));
        assert_eq!(osc7_on(b"file://pc/C:/x", false).as_deref(), Some("/C:/x"));

        assert_eq!(parse_osc9_9(br"C:\Users\me").as_deref(), Some(r"C:\Users\me"));
        assert_eq!(parse_osc9_9(br#""C:\Program Files""#).as_deref(), Some(r"C:\Program Files"));
        assert_eq!(parse_osc9_9(br"\\wsl.localhost\Ubuntu\home\me").as_deref(), Some(r"\\wsl.localhost\Ubuntu\home\me"));
        assert_eq!(parse_osc9_9(b""), None);
        assert_eq!(parse_osc9_9(br#""""#), None);
    }

    #[test]
    fn the_screen_keeps_the_folder_of_either_report() {
        let mut s = Screen::new(5, 40);
        s.feed(b"\x1b]9;9;C:\\a;b\x1b\\PS C:\\a;b> ");
        assert_eq!(s.cwd(), Some(r"C:\a;b"));
        s.feed(b"\x1b]7;file://h/tmp/x\x07");
        assert_eq!(s.cwd(), Some("/tmp/x"));
        // OSC 9 alone is a notification, not a folder.
        s.feed(b"\x1b]9;done\x07");
        assert_eq!(s.cwd(), Some("/tmp/x"));
    }

    /// A report as `state[/kind][: msg]`, `-` for none.
    fn said(r: Option<&Report>) -> String {
        let Some(r) = r else { return "-".into() };
        let kind = r.kind.as_ref().map(|k| format!("/{k}")).unwrap_or_default();
        let msg = r.msg.as_ref().map(|m| format!(": {m}")).unwrap_or_default();
        format!("{}{kind}{msg}", r.state)
    }

    /// Claude Code 2.1.336's OSC 7501, byte for byte as a pane got it on 2026-12-03 (the module
    /// doc says how), each with the report the pane holds after it.
    const RECORDED: &[(&[u8], &str)] = &[
        // Start: the probe, answered, then the session's first report.
        (b"\x1b]7501;?\x07", "-"),
        (b"\x1b]7501;state=idle:app=claude-code\x07", "idle"),
        // A turn.
        (b"\x1b]7501;state=working:app=claude-code\x07", "working"),
        (b"\x1b]7501;state=done:app=claude-code\x07", "done"),
        // An AskUserQuestion, answered.
        (b"\x1b]7501;state=working:app=claude-code\x07", "working"),
        (
            b"\x1b]7501;state=blocked:app=claude-code:kind=question:msg=YW5zd2VyOiBEbyB5b3UgcHJlZmVyIHJlZCBvciBibHVlPyAoUmVkIMK3IEJsdWUp\x07",
            "blocked/question: answer: Do you prefer red or blue? (Red \u{b7} Blue)",
        ),
        (b"\x1b]7501;state=working:app=claude-code\x07", "working"),
        (b"\x1b]7501;state=done:app=claude-code\x07", "done"),
        // Ctrl+C in a turn.
        (b"\x1b]7501;state=working:app=claude-code\x07", "working"),
        (b"\x1b]7501;state=idle:app=claude-code\x07", "idle"),
        // A subagent: its reports carry its id and are not the session's.
        (b"\x1b]7501;state=working:app=claude-code\x07", "working"),
        (b"\x1b]7501;state=working:app=claude-code:msg=UnVubmluZyBzbGVlcCAxMiBhbmQgcmVwbHlpbmc=\x07", "working: Running sleep 12 and replying"),
        (
            b"\x1b]7501;state=working:app=claude-code:id=a1bcec70a3badbaa4:title=UnVuIHNsZWVwIDEyIGFuZCByZXBseQ==\x07",
            "working: Running sleep 12 and replying",
        ),
        (b"\x1b]7501;state=working:app=claude-code\x07", "working"),
        (b"\x1b]7501;state=clear:id=a1bcec70a3badbaa4\x07", "working"),
        (b"\x1b]7501;state=done:app=claude-code\x07", "done"),
        // `/exit`.
        (b"\x1b]7501;state=working:app=claude-code\x07", "working"),
        (b"\x1b]7501;state=clear\x07", "-"),
        (b"\x1b]7501;state=clear\x07", "-"),
        // A permission prompt allowed, then one refused with Esc.
        (b"\x1b]7501;?\x07", "-"),
        (b"\x1b]7501;state=idle:app=claude-code\x07", "idle"),
        (b"\x1b]7501;state=working:app=claude-code\x07", "working"),
        (
            b"\x1b]7501;state=blocked:app=claude-code:kind=permission:msg=YXBwcm92ZSBCYXNoOiBlY2hvIHByb2JlLTc1MDEgPiBvdXQudHh0\x07",
            "blocked/permission: approve Bash: echo probe-7501 > out.txt",
        ),
        (b"\x1b]7501;state=working:app=claude-code\x07", "working"),
        (b"\x1b]7501;state=done:app=claude-code\x07", "done"),
        (b"\x1b]7501;state=working:app=claude-code\x07", "working"),
        (b"\x1b]7501;state=working:app=claude-code:msg=V3JpdGluZyBzZWNvbmQgaW50byBvdXQyLnR4dA==\x07", "working: Writing second into out2.txt"),
        (
            b"\x1b]7501;state=blocked:app=claude-code:kind=permission:msg=YXBwcm92ZSBCYXNoOiBlY2hvIHNlY29uZCA+IG91dDIudHh0\x07",
            "blocked/permission: approve Bash: echo second > out2.txt",
        ),
        (b"\x1b]7501;state=idle:app=claude-code\x07", "idle"),
        (b"\x1b]7501;state=clear\x07", "-"),
        // `claude attach` to a `--bg` session waiting on a question: told at once, then live.
        (b"\x1b]7501;?\x07", "-"),
        (b"\x1b]7501;state=clear\x07", "-"),
        (
            b"\x1b]7501;state=blocked:app=claude-code:kind=question:msg=YW5zd2VyOiBEbyB5b3UgcHJlZmVyIHJlZCBvciBibHVlPyAoUmVkIMK3IEJsdWUp\x07",
            "blocked/question: answer: Do you prefer red or blue? (Red \u{b7} Blue)",
        ),
        (
            b"\x1b]7501;state=blocked:app=claude-code:kind=question:msg=YW5zd2VyOiBEbyB5b3UgcHJlZmVyIHJlZCBvciBibHVlPyAoUmVkIMK3IEJsdWUp\x07",
            "blocked/question: answer: Do you prefer red or blue? (Red \u{b7} Blue)",
        ),
        (b"\x1b]7501;state=working:app=claude-code\x07", "working"),
        (b"\x1b]7501;state=done:app=claude-code\x07", "done"),
        // Detached.
        (b"\x1b]7501;state=clear\x07", "-"),
    ];

    #[test]
    fn recorded_reports_read_as_states() {
        let mut s = Screen::new(5, 40);
        let mut before = "-".to_string();
        for (i, (bytes, want)) in RECORDED.iter().enumerate() {
            s.feed(bytes);
            assert_eq!(said(s.report()), *want, "after #{i}, {:?}", String::from_utf8_lossy(bytes));
            let probe = bytes.starts_with(b"\x1b]7501;?");
            assert_eq!(s.answers(), if probe { PROBE_ANSWER.to_vec() } else { vec![] }, "answers after #{i}");
            // A change is told once, and only a change: a report said again is no news.
            let change = s.report_change();
            assert_eq!(change.is_some(), *want != before, "change after #{i}");
            assert_eq!(change.map(|r| said(r.as_ref())), (*want != before).then(|| want.to_string()));
            assert_eq!(s.report_change(), None, "told twice after #{i}");
            before = want.to_string();
        }
    }

    #[test]
    fn a_report_in_pieces_or_ended_by_st_reads_the_same() {
        let mut s = Screen::new(5, 40);
        for b in b"\x1b]7501;?\x1b\\x\x1b]7501;state=blocked:app=claude-code:kind=permission:msg=YXBwcm92ZSBCYXNoOiBscw==\x1b\\" {
            s.feed(&[*b]);
        }
        assert_eq!(said(s.report()), "blocked/permission: approve Bash: ls");
        assert_eq!(s.answers(), PROBE_ANSWER);
        // Two probes in one read are two answers.
        s.feed(b"\x1b]7501;?\x07\x1b]7501;?\x07");
        assert_eq!(s.answers(), [PROBE_ANSWER, PROBE_ANSWER].concat());
        assert!(s.answers().is_empty(), "answered once");
    }

    /// What every terminal that runs no reporting program sees: no report, nothing to answer.
    #[test]
    fn a_terminal_that_never_reports_has_no_report() {
        let mut s = Screen::new(5, 40);
        s.feed(b"$ ls\r\n\x1b]0;\xe2\x9c\xb3 Claude Code\x07\x1b]7;file://h/tmp\x07\x1b]9;done\x07\x1b]9;4;3;\x07\x1b]21337;indicator=;status=\x07a b\r\n$ ");
        assert_eq!(s.report(), None);
        assert_eq!(s.report_change(), None);
        assert!(s.answers().is_empty());
    }

    #[test]
    fn what_is_not_a_report_leaves_the_last_one() {
        let mut s = Screen::new(5, 40);
        s.feed(b"\x1b]7501;state=working:app=claude-code\x07");
        let _ = s.report_change();
        for junk in [
            &b"\x1b]7501;state=sleeping:app=claude-code\x07"[..],
            b"\x1b]7501;app=claude-code\x07",
            b"\x1b]7501;\x07",
            b"\x1b]7501;state=\x07",
            b"\x1b]7501;state=done:id=x\x07",
            b"\x1b]7501;state=d\xffone\x07",
        ] {
            s.feed(junk);
            assert_eq!(said(s.report()), "working", "{:?}", String::from_utf8_lossy(junk));
            assert_eq!(s.report_change(), None);
        }
        // A kind goes only with `blocked`, and only a known one; a msg that is no base64 is none.
        s.feed(b"\x1b]7501;state=working:kind=permission:msg=%%%\x07");
        assert_eq!(said(s.report()), "working");
        s.feed(b"\x1b]7501;state=blocked:kind=dialog:msg=\x07");
        assert_eq!(said(s.report()), "blocked");
        s.feed(b"\x1b]7501;state=blocked:app=claude-code:kind=auth:progress=40:title=eA==:msg=bG9naW4gcmVxdWlyZWQ=\x07");
        assert_eq!(said(s.report()), "blocked/auth: login required");
        s.feed(b"\x1b]7501;state=error:app=claude-code:msg=QVBJIEVycm9y\x07");
        assert_eq!(said(s.report()), "error: API Error");
        // A long msg (Claude Code sends up to 2048 characters) comes through whole.
        let long = "x".repeat(2048);
        let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &long);
        s.feed(format!("\x1b]7501;state=blocked:kind=question:msg={encoded}\x07").as_bytes());
        assert_eq!(s.report().and_then(|r| r.msg.clone()), Some(long));
    }

    #[test]
    fn osc7_reads_like_the_front_does() {
        assert_eq!(parse_osc7(b"file://host/a%20b/c").as_deref(), Some("/a%20b/c".replace("%20", " ").as_str()));
        // On Windows `/x` is drive X (`windows_reports_read_as_a_drive_in_every_spelling`).
        assert_eq!(osc7_on(b"file:///x", false).as_deref(), Some("/x"));
        assert_eq!(parse_osc7(b"file://host"), None);
        assert_eq!(parse_osc7(b"http://host/x"), None);
        assert_eq!(parse_osc7(b"file://h/%zz"), None);
        assert_eq!(parse_osc7(b"file://h/%C3%A9"), Some("/é".into()));
        // A folder with `;` in it comes through whole.
        let mut s = Screen::new(2, 10);
        s.feed(b"\x1b]7;file://h/a;b\x07");
        assert_eq!(s.cwd(), Some("/a;b"));
        assert_eq!(percent_encode("/a b;é"), "/a%20b%3B%C3%A9");
    }
}
