//! Requests for the user's approval of one exact command, answered in the
//! window or in Slack (`cli::slack`):
//!
//! - `twapp approval run` asks, waits, and runs the command itself once it is
//!   approved, so what runs is what the user was shown;
//! - `twapp permission-hook`, Claude Code's `PermissionRequest` hook in the
//!   sessions twapp launches while `permission_dialogs` is on for their Slack
//!   route, asks the same way about a dialog that waits in the session. The
//!   dialog stays up meanwhile, and whichever answer comes first counts.
//!
//! An approval is for one request, command and directory, is used once, and
//! ends with the process that asks or at its expiry. The command run is the
//! one that process holds, never one read back from the file. Only the window
//! (`user`) and the route's owner in Slack (`slack`) approve; no `twapp`
//! command does. Like everything in a session directory, the file can be
//! written by whatever runs as the user, so this is how an agent asks, not a
//! wall around one that would not ask.

use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::Subcommand;
use regex::Regex;

use super::asks::{self, Ask, AskKind, AskStatus};

const POLL: Duration = Duration::from_secs(1);
const DEFAULT_MINUTES: u64 = 4 * 60;
const MOST_MINUTES: u64 = 24 * 60;
/// How long a dialog waits in the session before it is asked elsewhere, so
/// one answered at once at the Mac sends nothing.
const DIALOG_GRACE: Duration = Duration::from_secs(15);
const DIALOG_POLL: Duration = Duration::from_secs(3);
/// The hook's timeout, in seconds, past the request's own expiry.
const HOOK_TIMEOUT: u64 = DEFAULT_MINUTES * 60 + 120;
/// The tools whose dialogs are asked in Slack: the ones that run commands,
/// read the web, start, message or stop agents, run skills, and set
/// schedules, so a session does not wait on one while the user is away. Not
/// the file tools: their input is a file's contents, which must not leave the
/// machine, and without them there is nothing to judge. Not connector (MCP)
/// tools: one can spend money. Not the tools whose dialog is a question to
/// the user (AskUserQuestion, ExitPlanMode): allowing one answers nothing.
const DIALOG_TOOLS: [&str; 15] = [
    "Bash",
    "WebFetch",
    "WebSearch",
    "SendMessage",
    "Agent",
    "Task",
    "TaskStop",
    "Workflow",
    "Skill",
    "Monitor",
    "ScheduleWakeup",
    "CronCreate",
    "CronDelete",
    "EnterWorktree",
    "ExitWorktree",
];

/// Characters of a command in one block of a card, and blocks of it, at most.
const BLOCK_CHARS: usize = 2800;
const COMMAND_BLOCKS: usize = 4;
/// Lines and characters of a command its card shows at most; a longer one is
/// in the card's thread.
const CARD_LINES: usize = 8;
const CARD_CHARS: usize = 600;
/// What the card shows of a longer one.
const START_LINES: usize = 5;
const START_CHARS: usize = 400;
/// Characters of a Bash call's description that still make a title.
const TITLE_CHARS: usize = 120;

// --- What Slack may show ---------------------------------------------------------

/// What identifies the approval a card asks for: the request, its command and
/// its directory. A button carries it, so a click on a card showing another
/// command approves nothing.
pub fn key(ask: &Ask) -> String {
    use sha2::{Digest, Sha256};
    let text = format!("{}\n{}\n{}", ask.id, ask.cwd.as_deref().unwrap_or(""), ask.command.as_deref().unwrap_or(""));
    Sha256::digest(text.as_bytes()).iter().take(16).map(|b| format!("{:02x}", b)).collect()
}

/// Whether the text seems to hold a password, token or key. It errs towards
/// yes: the request then waits in the window.
fn looks_secret(text: &str) -> bool {
    static PATTERNS: std::sync::OnceLock<Vec<Regex>> = std::sync::OnceLock::new();
    let patterns = PATTERNS.get_or_init(|| {
        [
            r"\b(gh[pousr]_[A-Za-z0-9]{20,}|github_pat_\w{20,}|glpat-[\w-]{16,}|xox[a-z]-[\w-]{10,}|xapp-[\w-]{10,}|sk-[\w-]{16,}|AKIA[0-9A-Z]{16}|AIza[\w-]{30,}|eyJ[\w-]{10,}\.[\w-]{10,})",
            r"-----BEGIN [A-Z ]*PRIVATE KEY",
            r#"(?i)(password|passwd|passcode|secret|token|api[_-]?key|access[_-]?key|credential)s?["']?\s*[=:]\s*["']?[^\s"'$<{]{6,}"#,
            r#"(?i)--?(password|passwd|passcode|secret|token|api-?key)\s+["']?[^\s"'$-][^\s"']{5,}"#,
            r"(?i)(authorization:\s*[^\s$]|bearer\s+[\w.-]{12,})",
            r"://[^/\s:@$]*:[^/\s@$]{3,}@",
        ]
        .iter()
        .map(|p| Regex::new(p).expect("a fixed pattern"))
        .collect()
    });
    let random = |word: &str| word.len() >= 40 && word.chars().any(|c| c.is_ascii_uppercase()) && word.chars().any(|c| c.is_ascii_lowercase()) && word.chars().any(|c| c.is_ascii_digit());
    patterns.iter().any(|p| p.is_match(text)) || text.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '_' | '=' | '-'))).any(random)
}

/// Characters that would make a command look other than it is: controls, and
/// the ones that show nothing or reorder text.
fn misleads(text: &str) -> bool {
    text.chars().any(|c| {
        (c.is_control() && c != '\n' && c != '\t')
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
    })
}

/// The command in pieces that fit a card's blocks, broken only between
/// lines; `None` when it does not fit whole.
pub fn pieces(command: &str) -> Option<Vec<String>> {
    let mut pieces: Vec<String> = Vec::new();
    for line in command.split('\n') {
        let length = line.chars().count();
        if length > BLOCK_CHARS {
            return None;
        }
        match pieces.last_mut().filter(|p| p.chars().count() + 1 + length <= BLOCK_CHARS) {
            Some(last) => {
                last.push('\n');
                last.push_str(line);
            }
            None => pieces.push(line.to_string()),
        }
    }
    (pieces.len() <= COMMAND_BLOCKS).then_some(pieces)
}

/// The start of a command too long for its card, and how much of it that is;
/// `None` for one the card shows whole.
pub fn start(command: &str) -> Option<(String, String)> {
    let (lines, chars) = (command.lines().count(), command.chars().count());
    if lines <= CARD_LINES && chars <= CARD_CHARS {
        return None;
    }
    let first = command.lines().take(START_LINES).collect::<Vec<_>>().join("\n");
    let cut: String = first.chars().take(START_CHARS).collect();
    let whole_lines = cut.len() == first.len();
    let part = if whole_lines && lines > START_LINES { format!("the first {} of {} lines", START_LINES, lines) } else { format!("the first {} of {} characters", cut.chars().count(), chars) };
    Some((format!("{}{}", cut, if whole_lines { "\n…" } else { "…" }), part))
}

/// Whether a stage a program reported may show in Slack: nothing in it
/// looks like a secret or hides characters.
pub fn stage_shows(stage: &asks::Stage) -> bool {
    [Some(stage.text.as_str()), stage.url.as_deref()].into_iter().flatten().all(|t| !looks_secret(t) && !misleads(t))
}

/// Why the request cannot be approved from Slack, when it cannot: its card
/// then says only that something waits in the window.
pub fn kept_back(ask: &Ask) -> Option<&'static str> {
    let command = ask.command.as_deref().unwrap_or("");
    let all = [Some(ask.title.as_str()), ask.context.as_deref(), ask.cwd.as_deref(), Some(command)];
    if command.trim().is_empty() {
        Some("it names no command")
    } else if all.iter().flatten().any(|t| looks_secret(t)) {
        Some("it may hold a password, token or key")
    } else if all.iter().flatten().any(|t| misleads(t)) {
        Some("it holds characters that do not show")
    } else if pieces(command).is_none() {
        Some("the command is too long to show in full")
    } else {
        None
    }
}

// --- Asking ----------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Outcome {
    Approved,
    Denied(Option<String>),
    /// Nobody answered it: why it ended.
    Ended(String),
}

struct Request {
    title: String,
    context: Option<String>,
    command: String,
    cwd: String,
    minutes: u64,
    dialog: bool,
    /// Pictures checked by `asks::attachment_paths`, copied for the request.
    attachments: Vec<String>,
    /// The Slack route to ask in, in place of the session's.
    route: Option<String>,
}

/// Record the request, held by this process: it ends when the process does.
fn ask_for(dir: &Path, request: Request) -> Result<Ask, String> {
    let now = chrono::Utc::now();
    asks::add_approval(dir, |id| {
        let attachments = if request.attachments.is_empty() { Vec::new() } else { asks::stage(dir, &id, &request.attachments)? };
        Ok(Ask {
        id,
        kind: AskKind::Approval,
        title: request.title,
        context: request.context.filter(|c| !c.trim().is_empty()),
        options: Vec::new(),
        command: Some(request.command),
        after: None,
        reference: None,
        attachments,
        facts: Vec::new(),
        recommendation: None,
        route: request.route,
        status: AskStatus::Open,
        created_at: now.to_rfc3339(),
        updated_at: None,
        closed_at: None,
        answer: None,
        closed_by: None,
        source: None,
        waiter: Some(std::process::id()),
        delivered_at: None,
        cwd: Some(request.cwd),
        expires_at: Some((now + chrono::Duration::minutes(request.minutes as i64)).to_rfc3339()),
        dialog: request.dialog,
        result: None,
        stages: Vec::new(),
        later_replies: Vec::new(),
        stands_at: None,
        asked: Vec::new(),
        answered_by: None,
        on_github: None,
        size: None,
        })
    })
}

/// End a request nobody answered.
fn end(dir: &Path, id: &str, why: &str) {
    let _ = asks::update(dir, id, |a| {
        if !a.is_open() {
            return Err("answered meanwhile".into());
        }
        a.close(AskStatus::Dropped, Some(why), "agent");
        Ok(())
    });
    super::hub_link::notify_changed();
}

/// Use the approval, once: it must be the request as this process made it,
/// approved by the user and not used before.
fn take(dir: &Path, asked: &Ask) -> Result<(), String> {
    asks::update(dir, &asked.id, |a| {
        let same = a.kind == AskKind::Approval && a.command == asked.command && a.cwd == asked.cwd;
        if !same {
            return Err("the request was changed after it was made".into());
        }
        if a.status != AskStatus::Done || !matches!(a.closed_by.as_deref(), Some("user" | "slack")) || a.answered_by.is_some() {
            return Err("the request is not approved".into());
        }
        if a.delivered_at.is_some() {
            return Err("the approval was used already".into());
        }
        a.delivered_at = Some(chrono::Utc::now().to_rfc3339());
        Ok(())
    })
    .map(|_| ())
}

/// Wait for the user's answer, or until `over` gives a reason to stop.
fn answer(dir: &Path, asked: &Ask, every: Duration, mut over: impl FnMut() -> Option<String>) -> Result<Outcome, String> {
    loop {
        let Some(now) = asks::load_for_update(dir)?.into_iter().find(|a| a.id == asked.id) else {
            return Ok(Outcome::Ended("the request was removed".into()));
        };
        match now.status {
            AskStatus::Done => {
                take(dir, asked)?;
                return Ok(Outcome::Approved);
            }
            AskStatus::Dropped if matches!(now.closed_by.as_deref(), Some("user" | "slack")) => return Ok(Outcome::Denied(now.answer)),
            AskStatus::Dropped => return Ok(Outcome::Ended(now.answer.unwrap_or_else(|| "the request was withdrawn".into()))),
            AskStatus::Open => {}
        }
        let why = if now.expired(chrono::Utc::now()) {
            Some("Nobody answered before it expired".to_string())
        } else {
            over()
        };
        if let Some(why) = why {
            end(dir, &asked.id, &why);
            // An answer given just before stands: read it on the next turn.
            if asks::load_for_update(dir)?.iter().any(|a| a.id == asked.id && a.is_open()) {
                return Ok(Outcome::Ended(why));
            }
            continue;
        }
        std::thread::sleep(every);
    }
}

// --- `twapp approval` --------------------------------------------------------------

/// Exit codes of `approval run` when the command did not run, apart from the
/// codes commands commonly end with.
const DENIED: i32 = 120;
const NOT_RUN: i32 = 121;

#[derive(Subcommand, Debug)]
pub enum ApprovalCommands {
    /// Ask the user to approve one command, wait, and run it once approved.
    /// Run it in the background: it prints the command's output and exits
    /// with its exit code. When nothing ran it exits 120 (denied) or 121 (not
    /// asked, expired, or the session ended).
    Run {
        /// What the user is asked to approve, in a few words
        title: String,
        /// The exact command, as one shell line or script. It runs in the
        /// current directory with your environment.
        #[arg(long)]
        command: String,
        /// What it changes, and what cannot be undone
        #[arg(long)]
        changes: String,
        /// Minutes until the request expires, at most 1440
        #[arg(long, visible_alias = "timeout", default_value_t = DEFAULT_MINUTES)]
        expires: u64,
        /// A picture that shows what it does: a change card, a plan, a
        /// before and after (repeat for each, as `decision add --attach`).
        /// The window and the Slack card show it with the command.
        #[arg(long = "attach")]
        attachments: Vec<String>,
        /// The Slack route to ask in, by its name in config.yaml, in place
        /// of the session's own; the Approve button of that route's owner
        /// approves it.
        #[arg(long)]
        route: Option<String>,
        /// The session to ask for (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// List open requests (with --all, answered ones too)
    List {
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
}

/// The session a command runs for: named, or the one whose terminal it runs
/// in, whatever directory it is in by now (`cli::session_dir`).
fn session_dir(dir: Option<String>) -> PathBuf {
    super::session_dir(dir.as_deref())
}

pub fn run_command(command: ApprovalCommands) -> i32 {
    match command {
        ApprovalCommands::Run {
            title,
            command,
            changes,
            expires,
            attachments,
            route,
            dir,
        } => run(&session_dir(dir), &title, &command, &changes, expires, &attachments, route.as_deref()).unwrap_or_else(|e| {
            eprintln!("Error: {}", e);
            NOT_RUN
        }),
        ApprovalCommands::List { all, json, dir } => {
            list(&session_dir(dir), all, json);
            0
        }
    }
}

fn list(dir: &Path, all: bool, json: bool) {
    let asks: Vec<Ask> = asks::load(dir)
        .into_iter()
        .filter(|a| a.kind == AskKind::Approval && !a.dialog && (all || a.live(chrono::Utc::now())))
        .collect();
    if json {
        println!("{}", serde_json::to_string_pretty(&asks).unwrap_or_default());
    } else if asks.is_empty() {
        println!("No approval requests{}.", if all { "" } else { " open" });
    } else {
        asks.iter().for_each(asks::print_ask);
    }
}

fn run(dir: &Path, title: &str, command: &str, changes: &str, minutes: u64, attachments: &[String], route: Option<&str>) -> Result<i32, String> {
    let (title, command, changes) = (title.trim(), command.trim(), changes.trim());
    if title.is_empty() || command.is_empty() || changes.is_empty() {
        return Err("an approval request needs a title, a --command and the --changes it makes".into());
    }
    if minutes == 0 || minutes > MOST_MINUTES {
        return Err(format!("--expires is between 1 and {} minutes", MOST_MINUTES));
    }
    let routes = super::config::get_slack_routes();
    let route = route.map(|name| super::slack::named_route(&routes, name)).transpose()?.map(|r| r.name);
    let to_slack = route.is_some() || super::slack::route_of_dir(&routes, dir, super::hosted_effort(dir).as_deref()).0.is_some();
    if let Some(hint) = super::slack::links::version_hint(to_slack, title, changes) {
        eprintln!("{}", hint);
    }
    // A window from before approvals would show the request nowhere.
    super::hub_link::prompting(&dir.to_string_lossy()).map_err(|e| format!("nobody can be asked: {}", e))?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let attachments = asks::attachment_paths(attachments, &cwd)?;
    let asked = ask_for(
        dir,
        Request {
            title: title.to_string(),
            context: Some(changes.to_string()),
            command: command.to_string(),
            cwd: cwd.to_string_lossy().to_string(),
            minutes,
            dialog: false,
            attachments,
            route,
        },
    )?;
    super::hub_link::notify_changed();
    eprintln!("Asked for approval ({}); waiting up to {} minutes.", asked.id, minutes);
    let harness = asks::anchor();
    let tell = |text: &str| tell(dir, &asked.id, text);
    let over = || (!asks::process_runs(harness)).then(|| "The session that asked has ended".to_string());
    match answer(dir, &asked, POLL, over)? {
        Outcome::Approved => {
            super::hub_link::notify_changed();
            println!("The user approved this command; running it:\n{}\n", command);
            let mut progress = Progress::new(std::env::var_os("STATUS_FEED_DIR").map(PathBuf::from));
            let (code, result) = execute(command, &cwd, |pid| {
                let procs = crate::status::proctree::ProcTable::snapshot;
                if let Some(stages) = progress.read(pid, procs, std::time::Instant::now(), false) {
                    // Kept as not written when this fails, so the next read tries again.
                    if asks::update(dir, &asked.id, |a| {
                        a.stages = stages;
                        Ok(())
                    })
                    .is_ok()
                    {
                        progress.written(std::time::Instant::now());
                    }
                }
            });
            let last = progress.last(crate::status::proctree::ProcTable::snapshot);
            let _ = asks::update(dir, &asked.id, |a| {
                a.result = Some(result.clone());
                if let Some(stages) = last {
                    a.stages = stages;
                }
                a.waiter = None;
                Ok(())
            });
            println!("\n{}.", result);
            tell(&format!("Approved and run: {}\n{}. Its output is in the background command that ran `twapp approval run`; read it there.", title, result));
            Ok(code)
        }
        Outcome::Denied(note) => {
            let said = match note {
                Some(note) => format!("The user denied it, so it was not run. They said: {}", note),
                None => "The user denied it, so it was not run.".to_string(),
            };
            println!("{}", said);
            tell(&format!("Approval request: {}\n{}", title, said));
            Ok(DENIED)
        }
        Outcome::Ended(why) => {
            tell(&format!("Approval request: {}\nNot run: {}", title, why));
            Err(format!("not run: {}", why))
        }
    }
}

/// In a Codex session the exit of a background command starts no turn, so
/// the window tells it how the request ended unless the agent reads it here.
fn tell(dir: &Path, id: &str, text: &str) {
    if !super::owed::is_codex(dir) {
        return;
    }
    match super::owed::owe(dir, super::owed::About::Approval { id: id.to_string() }, text) {
        Ok(owed) => println!("\n{}", owed.marker()),
        Err(e) => eprintln!("The window cannot tell the session how this ended: {}", e),
    }
}

fn shell() -> String {
    std::env::var("SHELL")
        .ok()
        .filter(|s| Path::new(s).is_absolute() && Path::new(s).is_file())
        .unwrap_or_else(|| "/bin/sh".into())
}

/// Run the command, its output going to this process's. Returns the exit
/// code and how it ended, in words.
/// Runs `command` in `cwd`, calling `running` with its process id about once
/// a second until it ends.
fn execute(command: &str, cwd: &Path, mut running: impl FnMut(u32)) -> (i32, String) {
    let mut child = match std::process::Command::new(shell()).arg("-c").arg(command).current_dir(cwd).stdin(std::process::Stdio::null()).spawn() {
        Ok(child) => child,
        Err(e) => return (1, format!("It could not be started: {}", e)),
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                running(child.id());
                std::thread::sleep(Duration::from_secs(1));
            }
            Err(e) => return (1, format!("Its end could not be read: {}", e)),
        }
    };
    match status.code() {
        Some(0) => (0, "It ran and succeeded".into()),
        Some(code) => (code, format!("It ran and failed with exit code {}", code)),
        None => (1, "It was stopped by a signal".into()),
    }
}

/// How often an approved command's status feeds are read.
const PROGRESS_READ: Duration = Duration::from_secs(5);
/// How often its stages may change on the request, so a Slack card showing
/// them is edited no more often.
const PROGRESS_EDIT: Duration = Duration::from_secs(30);

/// The stages an approved command's programs report in the session's status
/// feeds (`STATUS_FEED_DIR`), read as it runs.
struct Progress {
    dir: Option<PathBuf>,
    reader: crate::status::feeds::FeedsReader,
    seen: std::collections::HashSet<String>,
    pid: Option<u32>,
    read_at: Option<std::time::Instant>,
    edited_at: Option<std::time::Instant>,
    /// The stages last read, and whether the request has them.
    stages: Vec<asks::Stage>,
    current: bool,
}

impl Progress {
    fn new(dir: Option<PathBuf>) -> Self {
        Progress { dir, reader: Default::default(), seen: Default::default(), pid: None, read_at: None, edited_at: None, stages: Vec::new(), current: true }
    }

    /// The stages to put on the request at `at`, reading the feeds once per
    /// `PROGRESS_READ` (`procs` gives the process table): when they differ
    /// from what the request has, at most once per `PROGRESS_EDIT` (the first
    /// change at once), or whenever they differ with `force`. Call `written`
    /// once the request has them.
    fn read(&mut self, pid: u32, procs: impl FnOnce() -> crate::status::proctree::ProcTable, at: std::time::Instant, force: bool) -> Option<Vec<asks::Stage>> {
        let dir = self.dir.clone()?;
        self.pid = Some(pid);
        if force || self.read_at.is_none_or(|t| at.duration_since(t) >= PROGRESS_READ) {
            self.read_at = Some(at);
            self.reader.read(&dir);
            let here = status_feed::Here::this_host(std::time::SystemTime::now().into());
            let stages = stages(&self.reader.runs_below(pid, &procs(), &here, &mut self.seen));
            if stages != self.stages {
                self.stages = stages;
                self.current = false;
            }
        }
        let due = force || self.edited_at.is_none_or(|t| at.duration_since(t) >= PROGRESS_EDIT);
        (!self.current && due).then(|| self.stages.clone())
    }

    fn written(&mut self, at: std::time::Instant) {
        self.current = true;
        self.edited_at = Some(at);
    }

    /// The stages as the command ended, when the request does not have them.
    fn last(&mut self, procs: impl FnOnce() -> crate::status::proctree::ProcTable) -> Option<Vec<asks::Stage>> {
        let pid = self.pid?;
        let stages = self.read(pid, procs, std::time::Instant::now(), true);
        self.current = true;
        stages
    }
}

/// A line per run and per step of it, the runs it started after it.
fn stages(runs: &[crate::status::feeds::FeedDetail]) -> Vec<asks::Stage> {
    fn of(run: &crate::status::feeds::FeedDetail, out: &mut Vec<asks::Stage>) {
        let link = |record: Option<&str>| run.links.iter().find(|l| l.record.as_deref() == record).map(|l| l.url.clone());
        // Unlike the window's run pill, the run's own end decides first, and a
        // run that stopped without one is an error: on an approval card it
        // means the approved command's program died.
        let state = match (&run.end, &run.root, run.condition) {
            (Some(end), _, _) => end.state.clone(),
            (None, Some(root), crate::status::feeds::FeedCondition::Running) => root.state.clone(),
            (None, _, crate::status::feeds::FeedCondition::Running) => "working".into(),
            _ => "error".into(),
        };
        let name = run.title.clone().unwrap_or_else(|| run.app.clone());
        out.push(asks::Stage { state, text: name, url: link(None) });
        for r in &run.records {
            // A record without a title by the last part of its id, as the window names it.
            let mut text = r.title.clone().or_else(|| r.id.as_deref().map(|id| id.rsplit('/').next().unwrap_or(id).to_string())).unwrap_or_default();
            if let (Some(p), "working") = (r.progress, r.state.as_str()) {
                text = format!("{} ({}%)", text, p);
            }
            out.push(asks::Stage { state: r.state.clone(), text, url: link(r.id.as_deref()) });
        }
        for child in &run.children {
            of(child, out);
        }
    }
    let mut out = Vec::new();
    for run in runs {
        of(run, &mut out);
    }
    out
}

// --- Claude Code's permission dialogs ------------------------------------------------

/// The settings twapp launches Claude with (`--settings`) while some route
/// takes permission dialogs: the hook, for this binary.
pub fn claude_settings(twapp: &Path) -> String {
    let command = format!("'{}' permission-hook", twapp.to_string_lossy().replace('\'', "'\\''"));
    serde_json::json!({"hooks": {"PermissionRequest": [{"matcher": DIALOG_TOOLS.join("|"), "hooks": [{"type": "command", "command": command, "timeout": HOOK_TIMEOUT}]}]}}).to_string()
}

/// The dialog as a request: for a Bash call the command and whatever else
/// the call sets, for another tool its whole input.
fn dialog_request(input: &serde_json::Value) -> Option<Request> {
    let tool = input["tool_name"].as_str().filter(|t| DIALOG_TOOLS.contains(t))?;
    let call = input["tool_input"].as_object()?;
    let (title, command, context) = match call.get("command").and_then(|c| c.as_str()).filter(|_| tool == "Bash") {
        Some(command) => {
            let described = call.get("description").and_then(|d| d.as_str()).map(str::trim).filter(|d| !d.is_empty());
            // What the command does says more than that there is one.
            let titled = described.filter(|d| !d.contains('\n') && d.chars().count() <= TITLE_CHARS);
            let mut notes: Vec<String> = described.filter(|_| titled.is_none()).map(str::to_string).into_iter().collect();
            notes.extend(call.iter().filter(|(k, _)| !matches!(k.as_str(), "command" | "description")).map(|(k, v)| format!("{}: {}", k, v)));
            (titled.map_or("Claude asks to run a command".to_string(), |d| format!("Claude asks: {}", d)), command.to_string(), notes.join("\n"))
        }
        None => (format!("Claude asks to use {}", tool), serde_json::to_string_pretty(call).ok()?, String::new()),
    };
    Some(Request {
        title,
        context: Some(context),
        command,
        cwd: input["cwd"].as_str().unwrap_or_default().to_string(),
        minutes: DEFAULT_MINUTES,
        dialog: true,
        attachments: Vec::new(),
        route: None,
    })
}

/// What the hook prints for an answer; nothing leaves the dialog to the
/// session.
fn decision(outcome: &Outcome) -> Option<String> {
    let decision = match outcome {
        Outcome::Approved => serde_json::json!({"behavior": "allow"}),
        Outcome::Denied(note) => serde_json::json!({"behavior": "deny", "message": match note {
            Some(note) => format!("The user denied this and said: {}", note),
            None => "The user denied this.".to_string(),
        }}),
        Outcome::Ended(_) => return None,
    };
    Some(serde_json::json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": decision}}).to_string())
}

/// Claude Code's `PermissionRequest` hook. It always exits 0, and prints
/// nothing unless the user answered here, so any trouble leaves the dialog as
/// it was.
pub fn run_hook(takes_dialogs: impl FnOnce(&Path) -> bool) -> i32 {
    let mut text = String::new();
    if std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).is_err() {
        return 0;
    }
    let Some(session) = std::env::var("TWAPP_SESSION_KEY").ok().filter(|k| !k.is_empty()) else {
        return 0;
    };
    let dir = PathBuf::from(&session);
    let request = serde_json::from_str(&text).ok().and_then(|v| dialog_request(&v));
    let Some(request) = request.filter(|_| takes_dialogs(&dir)) else { return 0 };
    std::thread::sleep(DIALOG_GRACE);
    let mut gone = Gone::default();
    // A closed session has no prompt to look at, so its harness is watched too.
    let harness = asks::anchor();
    let mut over = move || {
        if !asks::process_runs(harness) {
            return Some("The session that asked has ended".to_string());
        }
        gone.after(super::hub_link::prompting(&session)).then(|| "Answered in the session".to_string())
    };
    // Still up after two looks a moment apart: ask.
    over();
    std::thread::sleep(DIALOG_POLL);
    if over().is_some() {
        return 0;
    }
    let Ok(asked) = ask_for(&dir, request) else { return 0 };
    super::hub_link::notify_changed();
    if let Some(line) = answer(&dir, &asked, DIALOG_POLL, over).ok().and_then(|o| decision(&o)) {
        println!("{}", line);
    }
    super::hub_link::notify_changed();
    0
}

/// Whether the dialog is gone from the session. The window's view of a
/// session can blink, so it takes two looks in a row that find no prompt; a
/// window that does not answer says nothing either way.
#[derive(Default)]
struct Gone(u32);

impl Gone {
    fn after(&mut self, prompting: Result<bool, String>) -> bool {
        match prompting {
            Ok(false) => self.0 += 1,
            _ => self.0 = 0,
        }
        self.0 >= 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("twapp-approvals-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn an_approval_keeps_a_copy_of_its_pictures() {
        let d = dir();
        let png = d.join("plan.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
        let files = asks::attachment_paths(&[png.to_string_lossy().to_string()], &d).unwrap();
        let routed = ask_for(&d, Request { route: Some("brand-b".into()), ..request("make routed") }).unwrap();
        assert_eq!(routed.route.as_deref(), Some("brand-b"), "--route is kept on the request");
        let asked = ask_for(&d, Request { attachments: files, ..request("make release") }).unwrap();
        let root = asks::staging_dir(&d, &asked.id).unwrap();
        assert_eq!(asked.attachments.len(), 1);
        assert!(Path::new(&asked.attachments[0]).starts_with(&root), "{:?}", asked.attachments);
        assert_eq!(std::fs::read(&asked.attachments[0]).unwrap(), std::fs::read(&png).unwrap());

        let gone = Request { attachments: vec![d.join("missing.png").to_string_lossy().to_string()], ..request("make other") };
        assert!(ask_for(&d, gone).is_err());
        assert!(asks::load(&d).iter().all(|a| a.command.as_deref() != Some("make other")), "nothing is asked when a picture cannot be copied");
    }

    fn request(command: &str) -> Request {
        Request {
            title: "Push the tag".into(),
            context: Some("Publishes v1.2.0".into()),
            command: command.into(),
            cwd: "/work/app".into(),
            minutes: 5,
            dialog: false,
            attachments: Vec::new(),
            route: None,
        }
    }

    fn close(dir: &Path, id: &str, status: AskStatus, note: Option<&str>, by: &str) {
        asks::update(dir, id, |a| {
            a.close(status, note, by);
            Ok(())
        })
        .unwrap();
    }

    fn outcome(dir: &Path, asked: &Ask) -> Result<Outcome, String> {
        answer(dir, asked, Duration::from_millis(5), || None)
    }

    #[test]
    fn how_a_request_ended_is_owed_to_a_codex_session_only() {
        let dir = crate::cli::owed::codex_session();
        tell(&dir, "ab12cd34", "Approved and run: Publish");
        let owed = crate::cli::owed::load(&dir).unwrap();
        assert_eq!((owed.len(), owed[0].text.as_str()), (1, "Approved and run: Publish"));
        crate::cli::owed::settle(&dir, &[owed[0].id.clone()]).unwrap();
        std::fs::write(dir.join(".twapp-session.json"), r#"{"session_id":"a","name":"pictures","ticket_key":null,"last_resumed":null}"#).unwrap();
        tell(&dir, "ab12cd34", "Approved and run: Publish");
        assert!(crate::cli::owed::load(&dir).unwrap().is_empty(), "Claude Code reads it when the command ends");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_approval_is_used_once_and_only_for_the_request_made() {
        let d = dir();
        let asked = ask_for(&d, request("git push origin v1.2.0")).unwrap();
        close(&d, &asked.id, AskStatus::Done, None, "slack");
        assert_eq!(outcome(&d, &asked), Ok(Outcome::Approved));
        assert!(outcome(&d, &asked).unwrap_err().contains("used already"));

        let asked = ask_for(&d, request("git push origin v1.2.0")).unwrap();
        asks::update(&d, &asked.id, |a| {
            a.command = Some("git push origin v9".into());
            Ok(())
        })
        .unwrap();
        close(&d, &asked.id, AskStatus::Done, None, "user");
        assert!(outcome(&d, &asked).unwrap_err().contains("changed"));

        let asked = ask_for(&d, request("git push origin v1.2.0")).unwrap();
        close(&d, &asked.id, AskStatus::Done, None, "agent");
        assert!(outcome(&d, &asked).unwrap_err().contains("not approved"), "the agent's commands approve nothing");

        let asked = ask_for(&d, request("git push origin v1.2.0")).unwrap();
        close(&d, &asked.id, AskStatus::Done, None, "slack");
        asks::update(&d, &asked.id, |a| {
            a.answered_by = Some(asks::Asked { id: "U0DANA0001".into(), name: "Dana".into() });
            Ok(())
        })
        .unwrap();
        assert!(outcome(&d, &asked).unwrap_err().contains("not approved"), "a teammate's answer approves no command");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_denial_carries_what_the_user_said_and_an_unanswered_request_ends() {
        let d = dir();
        let asked = ask_for(&d, request("make release")).unwrap();
        close(&d, &asked.id, AskStatus::Dropped, Some("bump the minor instead"), "slack");
        assert_eq!(outcome(&d, &asked), Ok(Outcome::Denied(Some("bump the minor instead".into()))));

        let asked = ask_for(
            &d,
            Request {
                minutes: 0,
                ..request("make release")
            },
        )
        .unwrap();
        assert!(!asked.live(chrono::Utc::now()));
        assert!(matches!(outcome(&d, &asked), Ok(Outcome::Ended(why)) if why.contains("expired")));

        let asked = ask_for(&d, request("make release")).unwrap();
        let ended = answer(&d, &asked, Duration::from_millis(5), || Some("Answered in the session".into()));
        assert_eq!(ended, Ok(Outcome::Ended("Answered in the session".into())));
        let closed = asks::load(&d).into_iter().find(|a| a.id == asked.id).unwrap();
        assert_eq!((closed.status, closed.closed_by.as_deref()), (AskStatus::Dropped, Some("agent")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_request_whose_process_ended_is_closed_and_not_shown() {
        let d = dir();
        let asked = ask_for(&d, request("make release")).unwrap();
        assert_eq!(asks::open_asks(&d).len(), 1);
        asks::update(&d, &asked.id, |a| {
            a.waiter = Some(u32::MAX);
            Ok(())
        })
        .unwrap();
        assert!(asks::open_asks(&d).is_empty());
        assert!(asks::end_stale_approvals(&d).unwrap());
        assert!(!asks::end_stale_approvals(&d).unwrap());
        assert_eq!(asks::load(&d)[0].status, AskStatus::Dropped);

        let left = ask_for(&d, request("make release")).unwrap();
        asks::update(&d, &left.id, |a| {
            a.waiter = Some(u32::MAX);
            Ok(())
        })
        .unwrap();
        ask_for(&d, request("make release")).unwrap();
        let left = asks::load(&d).into_iter().find(|a| a.id == left.id).unwrap();
        assert_eq!(left.status, AskStatus::Dropped, "the next request closes it, without Slack");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn what_slack_must_not_show_is_kept_back() {
        let d = dir();
        let of = |command: &str| ask_for(&d, request(command)).unwrap();
        let fake = ["gh", "p_", "0123456789abcdefghijABCD"].concat();
        for command in [
            format!("tool push {}", fake),
            "curl -H 'Authorization: Basic abc' https://example.com".into(),
            "PASSWORD=hunter2hunter2 ./deploy".into(),
            "tool login --password correcthorse".into(),
            "git clone https://me:hunter2@example.com/app".into(),
        ] {
            assert_eq!(kept_back(&of(&command)), Some("it may hold a password, token or key"), "{}", command);
        }
        assert_eq!(kept_back(&of("rm -r build\u{202e}dliub")), Some("it holds characters that do not show"));
        assert_eq!(kept_back(&of(&"x ".repeat(2000))), Some("the command is too long to show in full"));
        for command in [
            "git push origin v1.2.0",
            "gh secret set TOKEN -R owner/app",
            "git merge 0123456789abcdef0123456789abcdef01234567",
            "TOKEN=$TOKEN make publish",
            "make a\nmake b",
        ] {
            assert_eq!(kept_back(&of(command)), None, "{}", command);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_long_command_is_shown_whole_or_not_at_all() {
        let lines: Vec<String> = (0..200).map(|i| format!("echo line {} {}", i, "x".repeat(20))).collect();
        let command = lines.join("\n");
        let shown = pieces(&command).unwrap();
        assert!(shown.len() > 1 && shown.iter().all(|p| p.chars().count() <= BLOCK_CHARS));
        assert_eq!(shown.join("\n"), command);
        assert_eq!(pieces(&vec!["y".repeat(2000); 5].join("\n")), None);
    }

    #[test]
    fn only_a_long_command_is_shortened_on_its_card() {
        assert_eq!(start(&["make"; CARD_LINES].join("\n")), None);
        let lines: Vec<String> = (1..=121).map(|i| format!("echo {}", i)).collect();
        assert_eq!(start(&lines.join("\n")), Some(("echo 1\necho 2\necho 3\necho 4\necho 5\n…".into(), "the first 5 of 121 lines".into())));
        let (shown, part) = start(&"é".repeat(700)).unwrap();
        assert_eq!((shown, part.as_str()), (format!("{}…", "é".repeat(400)), "the first 400 of 700 characters"));
    }

    #[test]
    fn the_key_changes_with_the_request_its_command_and_its_directory() {
        let d = dir();
        let ask = ask_for(&d, request("make release")).unwrap();
        for other in [
            Ask {
                command: Some("make clean".into()),
                ..ask.clone()
            },
            Ask {
                cwd: Some("/work/other".into()),
                ..ask.clone()
            },
            Ask { id: "other".into(), ..ask.clone() },
        ] {
            assert_ne!(key(&ask), key(&other));
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_dialog_becomes_a_request_and_its_answer_the_hooks_decision() {
        let hook: serde_json::Value = serde_json::from_str(include_str!("../../tests/fixtures/claude/permission-request.json")).unwrap();
        let bash = dialog_request(&hook).unwrap();
        assert_eq!((bash.command.as_str(), bash.cwd.as_str(), bash.dialog), ("git push origin v1.2.0", "/work/app", true));
        assert_eq!((bash.title.as_str(), bash.context.as_deref()), ("Claude asks: Push the release tag", Some("dangerouslyDisableSandbox: true")));
        let of = |tool: &str| {
            let mut other = hook.clone();
            other["tool_name"] = tool.into();
            dialog_request(&other)
        };
        assert!(of("WebFetch").unwrap().command.contains("\"dangerouslyDisableSandbox\": true"), "another tool's whole input is shown");
        assert!(of("Write").is_none() && of("Edit").is_none() && of("NotebookEdit").is_none(), "a file's contents never leave the machine");
        assert!(of("mcp__bank__transfer").is_none() && of("AskUserQuestion").is_none() && of("ExitPlanMode").is_none());

        let mut message = hook.clone();
        message["tool_name"] = "SendMessage".into();
        message["tool_input"] = serde_json::json!({"to": "a1", "summary": "Resume the pier", "message": "Finish the design."});
        let asked = dialog_request(&message).unwrap();
        assert_eq!((asked.title.as_str(), asked.context.as_deref()), ("Claude asks to use SendMessage", Some("")));
        for part in ["\"to\": \"a1\"", "Resume the pier", "Finish the design."] {
            assert!(asked.command.contains(part), "the whole message is shown: {}", asked.command);
        }
        let settings: serde_json::Value = serde_json::from_str(&claude_settings(Path::new("/bin/twapp"))).unwrap();
        let matcher = settings["hooks"]["PermissionRequest"][0]["matcher"].as_str().unwrap().to_string();
        assert!(matcher.split('|').any(|t| t == "SendMessage") && !matcher.contains("Edit") && !matcher.contains("mcp"), "{}", matcher);

        let said = |o: Outcome| decision(&o).map(|t| serde_json::from_str::<serde_json::Value>(&t).unwrap()["hookSpecificOutput"]["decision"].clone());
        assert_eq!(said(Outcome::Approved), Some(serde_json::json!({"behavior": "allow"})));
        assert_eq!(said(Outcome::Denied(Some("use main".into()))).unwrap()["message"], "The user denied this and said: use main");
        assert_eq!(said(Outcome::Ended("expired".into())), None);
    }

    #[test]
    fn a_dialog_is_gone_after_two_looks_that_find_none() {
        let mut gone = Gone::default();
        assert!(!gone.after(Ok(false)));
        assert!(!gone.after(Ok(true)));
        assert!(!gone.after(Ok(false)));
        assert!(!gone.after(Err("no window".into())));
        assert!(!gone.after(Ok(false)));
        assert!(gone.after(Ok(false)));
    }

    #[test]
    fn the_command_runs_in_its_directory_and_its_exit_code_is_told() {
        let d = dir();
        assert_eq!(execute("touch made && exit 3", &d, |_| {}), (3, "It ran and failed with exit code 3".into()));
        assert!(d.join("made").is_file());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_run_its_steps_and_the_runs_it_started_become_stages() {
        use crate::status::feeds::{FeedCondition, FeedDetail, FeedEnd, FeedLink, FeedRecord};
        let record = |id: &str, title: Option<&str>, state: &str, progress: Option<u8>| FeedRecord { id: Some(id.into()), title: title.map(str::to_string), state: state.into(), kind: None, progress, msg: None };
        let run = |title: &str, condition, end: Option<&str>, records, children| FeedDetail {
            run: title.into(),
            app: "shipit".into(),
            version: None,
            title: Some(title.into()),
            condition,
            root: None,
            records,
            links: vec![FeedLink { record: Some("api/build".into()), rel: None, label: "log".into(), url: "https://ci.example.com/7".into() }],
            actions: Vec::new(),
            notes: Vec::new(),
            end: end.map(|state| FeedEnd { state: state.into(), kind: None, exit: 0, msg: String::new() }),
            children,
        };
        let lost = run("Smoke test", FeedCondition::Lost, None, Vec::new(), Vec::new());
        let release = run(
            "Release api",
            FeedCondition::Running,
            None,
            vec![record("api/build", None, "working", Some(40)), record("api/gate", Some("prd gate"), "blocked", Some(10))],
            vec![lost],
        );
        let ended = run("Release web", FeedCondition::Ended, Some("done"), Vec::new(), Vec::new());
        let got: Vec<(String, String, Option<String>)> = stages(&[release, ended]).into_iter().map(|s| (s.state, s.text, s.url)).collect();
        let want = [
            ("working", "Release api", None),
            ("working", "build (40%)", Some("https://ci.example.com/7")),
            ("blocked", "prd gate", None),
            ("error", "Smoke test", None),
            ("done", "Release web", None),
        ];
        assert_eq!(got, want.map(|(a, b, c)| (a.to_string(), b.to_string(), c.map(str::to_string))));
    }

    #[test]
    fn a_running_command_is_told_its_process_and_its_stages_change_at_most_every_half_minute() {
        let d = std::env::temp_dir().join(format!("twapp-progress-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let mut pids = Vec::new();
        assert_eq!(execute("sleep 1.5", &d, |pid| pids.push(pid)).0, 0);
        assert!(!pids.is_empty() && pids.iter().all(|p| *p == pids[0]), "{:?}", pids);

        let feed = |name: &str| {
            let fixture = std::fs::read_to_string(format!("{}/tests/fixtures/approvals/progress-{}.jsonl", env!("CARGO_MANIFEST_DIR"), name)).unwrap();
            // Its process is this one, started before the run.
            fixture.replace("PID", &std::process::id().to_string()).replace("\"AT\"", &format!("\"{}\"", chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)))
        };
        let file = d.join("20990101T090000Z-shipit-1-r1.jsonl");
        std::fs::write(&file, feed("blocked")).unwrap();
        let me = std::process::id();
        let procs = crate::status::proctree::ProcTable::snapshot;
        let t0 = std::time::Instant::now();
        let after = |secs| t0 + Duration::from_secs(secs);
        let mut progress = Progress::new(Some(d.clone()));
        let first = progress.read(me, procs, t0, false).expect("the first stages at once");
        assert_eq!(first.iter().map(|s| (s.state.as_str(), s.text.as_str())).collect::<Vec<_>>(), vec![("working", "Release api"), ("blocked", "prd gate")]);
        // Not written yet (the request could not be changed): offered again.
        assert_eq!(progress.read(me, procs, after(1), false), Some(first.clone()));
        progress.written(after(1));
        // Unchanged: nothing to write.
        assert_eq!(progress.read(me, procs, after(6), false), None);
        // Changed within the half minute: held until it is up.
        std::fs::write(&file, feed("done")).unwrap();
        assert_eq!(progress.read(me, procs, after(12), false), None);
        let held = progress.read(me, procs, after(31), false).expect("given once the half minute is up");
        assert_eq!(held[1].state, "done");
        progress.written(after(31));
        assert_eq!(progress.last(procs), None, "the end changes nothing it has");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
