//! Turning Remote Control back on in a session that lost it to a login change
//! (`twapp remote-control restore`). Claude Code has no way to do that from
//! outside a running session, so the window types `/remote-control` there. It
//! types only that, only where a login change ended Remote Control
//! (`status::remote_control`), and only at an empty prompt, which it reads
//! from the terminal's screen: `HubSession::draft` starts out false in a new
//! window, whatever was typed before it opened.

use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::hub::{takes_messages, Hub};
use crate::cli::session::AgentProvider;
use crate::ptyd::client::{ClientEvent, PtydClient};
use crate::status::claude::ClaudeStatusFile;
use crate::status::remote_control::{standing, Standing};
use crate::status::{SessionStatus, State, StatusRoots};

pub const COMMAND: &str = "/remote-control";
/// How long the pasted command may take to show at the prompt.
const PASTE_WAIT: Duration = Duration::from_secs(3);
const STEP: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Outcome {
    /// It would be typed (a dry run).
    Ready,
    /// The command was entered. `from`: the transcript's length before it,
    /// where what came of it follows.
    Entered { pid: u32, transcript: PathBuf, from: u64 },
    /// Nothing was typed.
    Skipped { why: String },
    /// The command was typed and not entered.
    Stopped { why: String },
}

/// The window's own view of a session.
pub(super) struct View {
    /// The main tab's terminal, while it runs.
    pub pty: Option<u64>,
    pub status: SessionStatus,
    pub draft: bool,
}

/// What the terminal shows where Claude Code takes input.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Prompt {
    Empty,
    Text(String),
    /// No prompt is there: a dialog or a menu covers it, or the screen is not
    /// one this knows.
    Missing,
}

/// The input box: a line that starts with `❯` and a no-break space (a sent
/// prompt has a plain one) between two rules. An empty one may hold a grey
/// suggestion, which typing replaces and which leaves the cursor before it.
fn prompt_on(screen: &vt100::Screen) -> Prompt {
    let (rows, cols) = screen.size();
    let (rows, cols) = (rows.get(), cols.get());
    let cell = |row: u16, col: u16| screen.cell(row, col).map(|c| c.contents()).unwrap_or("");
    let ruled = |row: u16| cell(row, 0) == "─";
    let Some(row) = (1..rows).rev().find(|&r| cell(r, 0) == "❯" && cell(r, 1) == "\u{a0}" && ruled(r - 1)) else {
        return Prompt::Missing;
    };
    let line = |row: u16| screen.contents_between(row, 0, row, cols).replace('\u{a0}', " ");
    let mut text = line(row).trim_start_matches('❯').trim().to_string();
    if !ruled(row + 1) {
        // More than one line of input, or no box after all.
        let Some(end) = (row + 1..rows).find(|&r| ruled(r)) else { return Prompt::Missing };
        for r in row + 1..end {
            text = format!("{}\n{}", text, line(r).trim());
        }
        return Prompt::Text(text);
    }
    if text.is_empty() {
        return Prompt::Empty;
    }
    let suggested = (2..cols)
        .filter_map(|c| screen.cell(row, c))
        .filter(|c| !c.contents().trim().is_empty())
        .all(|c| c.dim() || c.fgcolor() != vt100::Color::Default);
    // A command being typed may be colored too.
    if suggested && !text.starts_with('/') && screen.cursor_position() == (row, 2) {
        return Prompt::Empty;
    }
    Prompt::Text(text)
}

/// A second reader of a session's terminal, which keeps its screen.
struct Screen {
    /// Dropping it ends the reading.
    _client: PtydClient,
    output: Receiver<Vec<u8>>,
    parser: vt100::Parser,
}

impl Screen {
    fn open(pty: u64, (rows, cols): (NonZeroU16, NonZeroU16)) -> Result<Self, String> {
        let client = PtydClient::connect(&crate::ptyd::default_socket_path()).map_err(|e| e.to_string())?;
        let (tx, output) = channel();
        client.set_event_handler(Box::new(move |event| {
            if let ClientEvent::Output { bytes, .. } | ClientEvent::Replay { bytes, .. } = event {
                let _ = tx.send(bytes);
            }
        }));
        client.attach(pty, true).map_err(|e| e.to_string())?;
        Ok(Self { _client: client, output, parser: vt100::Parser::new(rows, cols, 0) })
    }

    /// The prompt once the output pauses. A screen that keeps changing is
    /// read as it stands after a second.
    fn prompt(&mut self) -> Prompt {
        let until = Instant::now() + Duration::from_secs(1);
        while let Ok(bytes) = self.output.recv_timeout(STEP) {
            self.parser.process(&bytes);
            if Instant::now() > until {
                break;
            }
        }
        prompt_on(self.parser.screen())
    }
}

/// The size of the terminal a process runs in. The window's own record of it
/// is a default until the session is first shown.
fn terminal_size(pid: u32) -> Option<(NonZeroU16, NonZeroU16)> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let ps = std::process::Command::new("ps").args(["-o", "tty=", "-p", &pid.to_string()]).output().ok()?;
    let tty = String::from_utf8(ps.stdout).ok()?;
    let tty = tty.trim();
    if tty.is_empty() || tty.contains('?') {
        return None;
    }
    let file = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK).open(Path::new("/dev").join(tty)).ok()?;
    let mut size = libc::winsize { ws_row: 0, ws_col: 0, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: TIOCGWINSZ writes one `winsize` through the pointer, which is
    // to a live one, and `file` keeps the descriptor open over the call.
    let read = unsafe { libc::ioctl(file.as_raw_fd(), libc::TIOCGWINSZ, &mut size) };
    if read != 0 {
        return None;
    }
    Some((NonZeroU16::new(size.ws_row)?, NonZeroU16::new(size.ws_col)?))
}

/// Why nothing may be typed into the session now, apart from its screen.
fn busy(view: &SessionStatus, draft: bool, file: &ClaudeStatusFile) -> Option<String> {
    if view.state == State::NeedsApproval || file.status.as_deref() == Some("waiting") {
        let what = file.waiting_for.as_deref().or(view.detail.as_deref()).unwrap_or("a prompt");
        return Some(format!("it waits on the user ({})", what));
    }
    if draft {
        return Some("something is typed at its prompt and not sent".into());
    }
    // `shell`: only commands left in the background run. The transcript
    // decides then whether the turn ended.
    if !takes_messages(view) && view.state != State::Errored || !matches!(file.status.as_deref(), Some("idle" | "shell")) {
        return Some("a turn is running".into());
    }
    None
}

/// The session as `run` needs it.
trait Terminal {
    /// Why nothing may be typed now, apart from what the screen shows.
    fn busy(&mut self) -> Option<String>;
    fn prompt(&mut self) -> Prompt;
    /// Keep the window's own messages out; false when text is there already.
    fn claim(&mut self) -> bool;
    fn release(&mut self);
    fn paste(&mut self);
    /// Press Enter and let the window's messages in again; false when the
    /// user typed meanwhile, and then nothing is pressed.
    fn enter(&mut self) -> bool;
}

/// Type the command and enter it. `Ok(false)`: a dry run that would.
fn run(t: &mut dyn Terminal, dry_run: bool, wait: Duration) -> Result<bool, Outcome> {
    let skipped = |why: &str| Outcome::Skipped { why: why.to_string() };
    if let Some(why) = t.busy() {
        return Err(Outcome::Skipped { why });
    }
    match t.prompt() {
        Prompt::Empty => {}
        Prompt::Text(_) => return Err(skipped("something is typed at its prompt and not sent")),
        Prompt::Missing => return Err(skipped("its terminal shows no empty prompt; a menu may be open")),
    }
    if dry_run {
        return Ok(false);
    }
    if !t.claim() {
        return Err(skipped("something is typed at its prompt and not sent"));
    }
    // Reading the screen took a moment.
    if let Some(why) = t.busy() {
        t.release();
        return Err(Outcome::Skipped { why });
    }
    t.paste();
    // Enter sends whatever the prompt holds, so it must hold the command alone.
    let until = Instant::now() + wait;
    let mut shown = t.prompt();
    while shown != Prompt::Text(COMMAND.to_string()) && Instant::now() < until {
        std::thread::sleep(STEP);
        shown = t.prompt();
    }
    if shown != Prompt::Text(COMMAND.to_string()) {
        return Err(Outcome::Stopped {
            why: format!("{} was typed but the prompt does not show it alone, so it was not entered; look at its terminal", COMMAND),
        });
    }
    if let Some(why) = t.busy() {
        return Err(Outcome::Stopped { why: format!("{} was typed and not entered: {}", COMMAND, why) });
    }
    if !t.enter() {
        return Err(Outcome::Stopped { why: format!("{} was typed and not entered: the user typed there too; look at its terminal", COMMAND) });
    }
    Ok(true)
}

struct Hosted<'a> {
    hub: &'a Hub,
    key: &'a str,
    pid: u32,
    screen: Screen,
    claimed: bool,
}

/// The status file as it is now; the window's own reading is seconds old.
fn status_file(pid: u32) -> Option<ClaudeStatusFile> {
    let path = StatusRoots::from_home().claude_sessions.join(format!("{}.json", pid));
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

impl Terminal for Hosted<'_> {
    fn busy(&mut self) -> Option<String> {
        let Some(view) = self.hub.remote_control_view(self.key).filter(|v| v.pty.is_some()) else {
            return Some("its agent is not running".into());
        };
        let Some(file) = status_file(self.pid) else { return Some("its agent is not running".into()) };
        busy(&view.status, view.draft && !self.claimed, &file)
    }
    fn prompt(&mut self) -> Prompt {
        self.screen.prompt()
    }
    fn claim(&mut self) -> bool {
        self.claimed = self.hub.claim_input(self.key);
        self.claimed
    }
    fn release(&mut self) {
        self.hub.release_input(self.key);
        self.claimed = false;
    }
    fn paste(&mut self) {
        self.hub.paste_remote_control(self.key);
    }
    fn enter(&mut self) -> bool {
        self.claimed = false;
        self.hub.enter_claimed(self.key)
    }
}

/// Turn Remote Control back on in the session at `key`, or say why not.
pub(super) fn restore(hub: &Hub, key: &str, dry_run: bool, named: bool) -> Outcome {
    try_restore(hub, key, dry_run, named).unwrap_or_else(|why| Outcome::Skipped { why })
}

fn try_restore(hub: &Hub, key: &str, dry_run: bool, named: bool) -> Result<Outcome, String> {
    let view = hub.remote_control_view(key).ok_or("it is not open in the window")?;
    let session = crate::cli::session::read_session(Path::new(key)).map_err(|e| format!("its session file could not be read: {}", e))?;
    if session.provider.is_some_and(|p| p != AgentProvider::Claude) {
        return Err("it is not a Claude session".into());
    }
    let (Some(pty), Some(pid)) = (view.pty, view.status.harness_pid) else {
        return Err("its agent is not running".into());
    };
    let file = status_file(pid).ok_or("Claude Code's status file for it is missing")?;
    let transcript = view.status.transcript_path.as_ref().map(PathBuf::from).ok_or("its conversation file was not found")?;
    let unread = |e: std::io::Error| format!("its conversation file could not be read: {}", e);
    let (standing, from) = standing(&file, &transcript).map_err(unread)?;
    if let Some(why) = standing.refusal(named) {
        return Err(why.into());
    }
    // A fork's conversation starts with a copy of the other session's.
    if standing == Standing::LostBeforeRestart && session.forked_from.is_some() {
        return Err("it is a fork, so the Remote Control its conversation records may be the original session's".into());
    }
    let size = terminal_size(pid).ok_or("the size of its terminal could not be read")?;
    let screen = Screen::open(pty, size).map_err(|e| format!("its terminal could not be read: {}", e))?;
    let mut session = Hosted { hub, key, pid, screen, claimed: false };
    Ok(match run(&mut session, dry_run, PASTE_WAIT) {
        Ok(true) => {
            log::info!("entered {} in {}", COMMAND, key);
            Outcome::Entered { pid, transcript, from }
        }
        Ok(false) => Outcome::Ready,
        Err(outcome) => outcome,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    const WIDTH: usize = 40;

    /// What the prompt reads as on a screen with `input` in the input box,
    /// drawn as Claude Code 2.1.358 draws it, the cursor at `cursor`.
    fn read(input: &str, cursor: &str) -> Prompt {
        let rule = "─".repeat(WIDTH);
        screen(&format!("\x1b[90m❯ an earlier prompt\x1b[39m\r\n● Done.\r\n\r\n{rule}\r\n{input}\r\n{rule}\r\n  auto mode on{cursor}"))
    }

    fn screen(bytes: &str) -> Prompt {
        let size = |n: u16| NonZeroU16::new(n).unwrap();
        let mut parser = vt100::Parser::new(size(12), size(WIDTH as u16), 0);
        parser.process(bytes.as_bytes());
        prompt_on(parser.screen())
    }

    const AT_START: &str = "\x1b[5;3H";

    #[test]
    fn an_empty_prompt_is_told_from_a_draft() {
        assert_eq!(read("❯\u{a0}", AT_START), Prompt::Empty);
        assert_eq!(read("❯\u{a0}\x1b[38;5;240mTry\x1b[7G\"fix lint\"\x1b[39m", AT_START), Prompt::Empty, "a suggestion");
        assert_eq!(read("❯\u{a0}\x1b[2mrun the tests\x1b[22m", AT_START), Prompt::Empty, "a suggestion");

        let text = |t: &str| Prompt::Text(t.to_string());
        assert_eq!(read("❯\u{a0}half a thought", "\x1b[5;17H"), text("half a thought"));
        assert_eq!(read("❯\u{a0}half a thought", AT_START), text("half a thought"), "the cursor moved back to the start");
        assert_eq!(read("❯\u{a0}one\r\n  two", "\x1b[6;6H"), text("one\ntwo"));
        assert_eq!(read("❯\u{a0}\r\n  two", AT_START), text("\ntwo"), "an empty first line");
        assert_eq!(read("❯\u{a0}\x1b[34m/remote-control\x1b[39m", "\x1b[5;18H"), text("/remote-control"));
        assert_eq!(read("❯\u{a0}\x1b[34m/clear\x1b[39m", AT_START), text("/clear"));
        assert_eq!(read("❯\u{a0}\x1b[38;5;240mgrey\x1b[39m", "\x1b[5;7H"), text("grey"), "the cursor is past it");
    }

    #[test]
    fn a_dialog_or_another_mode_is_no_prompt() {
        let rule = "─".repeat(WIDTH);
        assert_eq!(screen(""), Prompt::Missing);
        assert_eq!(read("!\u{a0}", AT_START), Prompt::Missing, "shell mode");
        assert_eq!(screen(&format!("{rule}\r\n  Remote Control\r\n    Disconnect this session\r\n  ❯ Continue")), Prompt::Missing);
        assert_eq!(screen("❯ an earlier prompt\r\n● Working"), Prompt::Missing);
        assert_eq!(screen(&format!("{rule}\r\n❯\u{a0}")), Prompt::Missing, "half a box");
    }

    /// `TWAPP_LIVE_SCREEN=<file of terminal output> TWAPP_LIVE_SIZE=40x120
    /// cargo test live_prompt -- --ignored --nocapture` prints the prompt read
    /// from a recorded terminal.
    #[test]
    #[ignore]
    fn live_prompt() {
        let bytes = std::fs::read(std::env::var("TWAPP_LIVE_SCREEN").expect("TWAPP_LIVE_SCREEN")).unwrap();
        let size = std::env::var("TWAPP_LIVE_SIZE").expect("TWAPP_LIVE_SIZE");
        let (rows, cols) = size.split_once('x').expect("rows x columns");
        let mut parser = vt100::Parser::new(rows.parse().unwrap(), cols.parse().unwrap(), 0);
        parser.process(&bytes);
        println!("{:?}", prompt_on(parser.screen()));
    }

    fn file(json: &str) -> ClaudeStatusFile {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn only_a_session_between_turns_is_free() {
        let status = |state, detail: Option<&str>| SessionStatus { state, detail: detail.map(str::to_string), ..SessionStatus::suspended() };
        let idle = file(r#"{"pid":1,"status":"idle"}"#);
        let shell = file(r#"{"pid":1,"status":"shell"}"#);
        let running = file(r#"{"pid":1,"status":"busy"}"#);
        let waiting = file(r#"{"pid":1,"status":"waiting","waitingFor":"permission prompt"}"#);

        assert_eq!(busy(&status(State::YourTurn, None), false, &idle), None);
        assert_eq!(busy(&status(State::Errored, Some("limit")), false, &idle), None);
        assert_eq!(busy(&status(State::Working, Some("1 background command running")), false, &shell), None);

        let why = |s, draft, f| busy(&s, draft, f).unwrap();
        assert_eq!(why(status(State::Working, None), false, &running), "a turn is running");
        assert_eq!(why(status(State::Working, None), false, &shell), "a turn is running");
        assert_eq!(why(status(State::Starting, None), false, &idle), "a turn is running");
        assert_eq!(why(status(State::YourTurn, None), false, &running), "a turn is running", "a turn that began since the window looked");
        assert_eq!(why(status(State::YourTurn, None), false, &waiting), "it waits on the user (permission prompt)");
        assert_eq!(why(status(State::NeedsApproval, Some("dialog open")), false, &idle), "it waits on the user (dialog open)");
        assert_eq!(why(status(State::YourTurn, None), true, &idle), "something is typed at its prompt and not sent");
    }

    /// A session that answers each look with the next of what it was given,
    /// and with the last from then on.
    struct Fake {
        busy: VecDeque<Option<&'static str>>,
        prompts: VecDeque<Prompt>,
        drafted: bool,
        user_types: bool,
        did: Vec<&'static str>,
    }

    impl Fake {
        fn new(busy: &[Option<&'static str>], prompts: &[Prompt]) -> Self {
            Self { busy: busy.iter().copied().collect(), prompts: prompts.iter().cloned().collect(), drafted: false, user_types: false, did: Vec::new() }
        }
    }

    fn next<T: Clone>(q: &mut VecDeque<T>) -> T {
        if q.len() > 1 { q.pop_front().unwrap() } else { q[0].clone() }
    }

    impl Terminal for Fake {
        fn busy(&mut self) -> Option<String> {
            next(&mut self.busy).map(str::to_string)
        }
        fn prompt(&mut self) -> Prompt {
            next(&mut self.prompts)
        }
        fn claim(&mut self) -> bool {
            !std::mem::replace(&mut self.drafted, true)
        }
        fn release(&mut self) {
            self.drafted = false;
        }
        fn paste(&mut self) {
            self.did.push("paste");
        }
        fn enter(&mut self) -> bool {
            if self.user_types {
                return false;
            }
            self.did.push("enter");
            self.drafted = false;
            true
        }
    }

    fn command() -> Prompt {
        Prompt::Text(COMMAND.to_string())
    }

    #[test]
    fn the_command_is_entered_once_the_prompt_shows_it_alone() {
        let mut t = Fake::new(&[None], &[Prompt::Empty, Prompt::Empty, command()]);
        assert_eq!(run(&mut t, false, Duration::from_secs(5)), Ok(true));
        assert_eq!(t.did, ["paste", "enter"]);
        assert!(!t.drafted, "the window's messages go through again");
    }

    #[test]
    fn a_dry_run_types_nothing() {
        let mut t = Fake::new(&[None], &[Prompt::Empty]);
        assert_eq!(run(&mut t, true, Duration::ZERO), Ok(false));
        assert!(t.did.is_empty() && !t.drafted);
    }

    #[test]
    fn nothing_is_typed_unless_the_prompt_is_free() {
        let skipped = |t: &mut Fake| match run(t, false, Duration::ZERO) {
            Err(Outcome::Skipped { why }) => {
                assert!(t.did.is_empty(), "{:?} after {}", t.did, why);
                why
            }
            other => panic!("{:?}", other),
        };
        assert_eq!(skipped(&mut Fake::new(&[Some("a turn is running")], &[Prompt::Empty])), "a turn is running");
        assert_eq!(skipped(&mut Fake::new(&[None], &[Prompt::Text("draft".into())])), "something is typed at its prompt and not sent");
        assert_eq!(skipped(&mut Fake::new(&[None], &[Prompt::Missing])), "its terminal shows no empty prompt; a menu may be open");
        let mut typed = Fake::new(&[None], &[Prompt::Empty]);
        typed.drafted = true;
        assert_eq!(skipped(&mut typed), "something is typed at its prompt and not sent");
        assert!(typed.drafted, "the user's draft stays marked");
        let mut started = Fake::new(&[None, Some("a turn is running")], &[Prompt::Empty]);
        assert_eq!(skipped(&mut started), "a turn is running", "it started while the screen was read");
        assert!(!started.drafted);
    }

    #[test]
    fn enter_is_not_pressed_on_anything_but_the_command() {
        for prompt in [Prompt::Empty, Prompt::Missing, Prompt::Text("/remote-control and more".into())] {
            let mut t = Fake::new(&[None], &[Prompt::Empty, prompt]);
            assert!(matches!(run(&mut t, false, Duration::ZERO), Err(Outcome::Stopped { .. })));
            assert_eq!(t.did, ["paste"]);
            assert!(t.drafted, "the text may still be there");
        }
        let mut t = Fake::new(&[None, None, Some("it waits on the user (dialog open)")], &[Prompt::Empty, command()]);
        let Err(Outcome::Stopped { why }) = run(&mut t, false, Duration::ZERO) else { panic!() };
        assert!(why.ends_with("it waits on the user (dialog open)"), "{}", why);
        assert_eq!(t.did, ["paste"]);

        let mut t = Fake::new(&[None], &[Prompt::Empty, command()]);
        t.user_types = true;
        assert!(matches!(run(&mut t, false, Duration::ZERO), Err(Outcome::Stopped { .. })));
        assert_eq!(t.did, ["paste"]);
        assert!(t.drafted);
    }

    #[test]
    fn a_request_carries_no_text_to_type() {
        let request = r#"{"restore_remote_control":{"key":"/w/a","dry_run":false,"named":true}}"#;
        assert!(serde_json::from_str::<crate::gui::hub::HubRequest>(request).is_ok());
        assert_eq!(COMMAND, "/remote-control");
    }
}
