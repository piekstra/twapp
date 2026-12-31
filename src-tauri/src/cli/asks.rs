//! What a session's agent needs from the user, as opposed to what it waits
//! on outside itself (blockers):
//!
//! - a **decision** only the user can make, which the work waits on;
//! - an **action** only the user can take: run a command, click an approval,
//!   delete a secret;
//! - an **approval**: one exact command the session runs itself once the user
//!   says so (`cli::approvals`);
//! - a **follow-up**: work the agent noticed that is outside the session's
//!   scope, for later or for another session.
//!
//! Agents record them with `twapp decision|action|followup`; the window lists
//! them per session and across sessions, and sends an answer back to the
//! session for the user to submit. `wait`, run in the background, gives the
//! session the outcome as soon as it is recorded, wherever it was given,
//! while the session works on. They live in `.twapp-asks.json`.

use clap::Subcommand;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const FILE_NAME: &str = ".twapp-asks.json";
/// Approval requests, apart from the rest: a twapp from before them reads
/// `FILE_NAME` and would refuse a kind it does not know.
pub const APPROVALS_FILE: &str = ".twapp-approvals.json";
/// How long an answered approval request is kept.
const APPROVALS_KEEP: chrono::TimeDelta = chrono::TimeDelta::days(30);
const TITLE_CHARS: usize = 300;
/// Files attached to one item, and each one's size, at most: enough for
/// previews (a GIF, PNGs, a short clip) and quick to upload to Slack.
pub const ATTACH_MOST: usize = 10;
pub const ATTACH_BYTES: u64 = 20 * 1024 * 1024;
/// A follow-up's title names the session started for it.
pub const FOLLOWUP_TITLE_CHARS: usize = crate::summary::SUGGESTED_NAME_MAX_CHARS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskKind {
    Decision,
    Action,
    Followup,
    Approval,
}

impl AskKind {
    pub fn noun(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Action => "action",
            Self::Followup => "follow-up",
            Self::Approval => "approval request",
        }
    }
}

/// How large a follow-up is, so whoever starts it does not judge it again:
/// a quick task, a regular session, or an effort that may start sessions of
/// its own. The agent that records it knows the work best.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum FollowupSize {
    /// Small and self-contained: starts as a quick task, which archives
    /// itself once its agent runs `twapp done`.
    Quick,
    /// A normal session.
    Regular,
    /// Larger work: starts as its own effort, and its agent is told it may
    /// start sessions for parts of it.
    Effort,
}

impl FollowupSize {
    pub fn label(self) -> &'static str {
        match self {
            Self::Quick => "quick",
            Self::Regular => "regular",
            Self::Effort => "effort",
        }
    }
}

/// What the agent of a session started for a follow-up starts on: where it
/// came from, the follow-up and its context, and for an effort-sized one
/// (`effort`, the effort it starts) that it may start sessions of its own.
fn followup_brief(ask: &Ask, from: &str, effort: Option<&str>) -> String {
    let mut brief = format!("A follow-up from the session \"{}\": {}", from, ask.title);
    if let Some(context) = &ask.context {
        brief.push_str(&format!("\n\n{}", context));
    }
    if let Some(reference) = &ask.reference {
        brief.push_str(&format!("\n\nReference: {}", reference));
    }
    if let Some(effort) = effort {
        brief.push_str(&format!(
            "\n\nIt was recorded as an effort, larger work than one session, and starts as the effort \"{}\". Plan it, and start a session for each part that stands on its own with `twapp work --name \"<name>\" --brief \"<brief>\" --background` (`--quick` for a small, self-contained part): it is listed under this session, in the same effort.",
            effort
        ));
    }
    brief
}

/// The effort an effort-sized follow-up starts: its title, as an effort
/// name is kept (`Hub::join_effort`), so the brief names the effort the
/// session really gets.
pub fn effort_name(title: &str) -> String {
    crate::summary::clean_text(title, crate::summary::efforts::EFFORT_MAX_CHARS)
}

/// How a follow-up starts, by its size, in the window and with `twapp work
/// --followup`: its session's name, whether it is a quick task, its brief,
/// whether it is listed apart from the session that recorded it, and the
/// effort it names.
#[derive(Debug, Clone, PartialEq)]
pub struct FollowupStart {
    pub name: String,
    pub quick: bool,
    pub brief: String,
    pub separate: bool,
    pub effort: Option<String>,
}

/// `separate` and `effort` are what the starter asked for (`--separate`,
/// `--effort`); an effort-sized follow-up is always separate and names the
/// effort after its title unless given one.
pub fn followup_start(ask: &Ask, from: &str, separate: bool, effort: Option<String>) -> FollowupStart {
    let size = ask.size.unwrap_or(FollowupSize::Regular);
    let effort_sized = size == FollowupSize::Effort;
    let effort = effort.map(|e| effort_name(&e)).filter(|e| !e.is_empty()).or_else(|| effort_sized.then(|| effort_name(&ask.title)));
    FollowupStart {
        name: crate::summary::truncate_chars(&ask.title, crate::summary::SUGGESTED_NAME_MAX_CHARS),
        quick: size == FollowupSize::Quick,
        brief: followup_brief(ask, from, effort.as_deref().filter(|_| effort_sized)),
        separate: separate || effort_sized,
        effort,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AskStatus {
    #[default]
    Open,
    /// Answered, done, or picked up.
    Done,
    /// No longer needed.
    Dropped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    pub id: String,
    pub kind: AskKind,
    /// The question, the thing to do, or the follow-up.
    pub title: String,
    /// What the user needs to know to act on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// A decision's choices.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// An action's command for the user to run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// When an action can be done ("after PR 495 merges").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// A ticket, PR or URL it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Files the user needs to see to decide or act (a design, a screenshot,
    /// a preview): pictures and videos, as twapp's own copies made when the
    /// item was added (see `staging_root`). Shown in the window and uploaded
    /// into the item's Slack thread.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
    /// Facts the user weighs, as label and value rows (`--fact`): shown as
    /// a table in the window and on the Slack card, above the context.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub facts: Vec<Fact>,
    /// For a decision: the answer the session recommends, and why
    /// (`--recommend`, `--why`). With options it is one of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommendation: Option<Recommendation>,
    /// For a decision or an approval request: the Slack route it goes to
    /// (`--route`), in place of its session's. Its answers come from that
    /// route's owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    #[serde(default)]
    pub status: AskStatus,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<String>,
    /// A decision's answer, or a note on how an action or follow-up ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// Who closed it: `user` (the window), `agent` (the CLI) or `slack`
    /// (the user's reply or reaction in Slack).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_by: Option<String>,
    /// Where an answer given outside the window came from: for Slack,
    /// `slack:<user id> <permalink of the reply>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The process id of a `wait` on it, so an answer given in Slack is left
    /// to that wait for a moment while it runs before the window sends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiter: Option<u32>,
    /// When the session got the outcome, so the window does not send it
    /// again: a `wait` printed it, or, for a Codex session, its conversation
    /// showed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_at: Option<String>,
    /// For an approval: the directory its command runs in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// For an approval: when it can no longer be given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// For an approval: it stands for a permission dialog the harness shows
    /// in the session, which answers it too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dialog: bool,
    /// For an approval: how its command ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    /// For an approval: the stages its command's programs report in status
    /// feeds, as they stood when last read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<Stage>,
    /// The user's replies in its Slack thread after it was answered, oldest
    /// first. They are notes: the answer stands.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub later_replies: Vec<LaterReply>,
    /// When its session last said that it still stands (`keep`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stands_at: Option<String>,
    /// For a decision: the teammates it asks (`--ask`), from its route's
    /// `people:`. Their reply or click in Slack answers it, as the owner's
    /// does, and answers only this question.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asked: Vec<Asked>,
    /// Who answered it in Slack when that was not the route's owner: a
    /// teammate it asked. Their answer is not the user's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_by: Option<Asked>,
    /// For a decision asked of teammates: what they approve on GitHub under
    /// their own login (`--on-github`). The window records their approval,
    /// change request or rejection there as the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_github: Option<super::on_github::OnGithub>,
    /// For a follow-up: how large its agent judged it (`--size`). None is
    /// a regular session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<FollowupSize>,
}

/// One row of an item's facts: a label and its value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact {
    pub label: String,
    pub value: String,
}

/// Facts at most, and characters of a label and of a value.
pub const FACTS: usize = 20;
pub const FACT_LABEL_CHARS: usize = 60;
pub const FACT_VALUE_CHARS: usize = 400;

impl Fact {
    /// `Label=value`, as `--fact` takes it: split at the first `=`, each
    /// side trimmed, neither empty.
    pub fn parse(given: &str) -> Result<Fact, String> {
        let (label, value) = given.split_once('=').ok_or_else(|| format!("--fact takes \"Label=value\", and \"{}\" has no =", given))?;
        let (label, value) = (label.trim(), value.trim());
        if label.is_empty() || value.is_empty() {
            return Err(format!("--fact takes \"Label=value\" with both filled in, not \"{}\"", given));
        }
        if label.chars().count() > FACT_LABEL_CHARS || value.chars().count() > FACT_VALUE_CHARS {
            return Err(format!(
                "a fact's label is at most {} characters and its value {} (\"{}\"); put longer text in --context",
                FACT_LABEL_CHARS,
                FACT_VALUE_CHARS,
                crate::summary::truncate_chars(given, 60)
            ));
        }
        Ok(Fact { label: label.to_string(), value: value.to_string() })
    }
}

/// The answer a session recommends for its decision: one of its options,
/// or with none, the answer in words; and why, by the user's rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recommendation {
    pub choice: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl Recommendation {
    /// The 1-based number of the option it recommends, if it is one.
    pub fn option_number(&self, options: &[String]) -> Option<usize> {
        options.iter().position(|o| *o == self.choice).map(|i| i + 1)
    }
}

/// `--recommend` as given (an option's number, its text, or with no options
/// the answer in words) as the option it names.
fn recommended_choice(given: &str, options: &[String]) -> Result<String, String> {
    let given = given.trim();
    if given.is_empty() {
        return Err("--recommend needs the option you recommend".into());
    }
    if options.is_empty() {
        return Ok(given.to_string());
    }
    if let Ok(n) = given.trim_end_matches('.').parse::<usize>() {
        return options.get(n.wrapping_sub(1)).cloned().ok_or_else(|| format!("--recommend {}: there {}", n, if options.len() == 1 { "is 1 option".to_string() } else { format!("are {} options", options.len()) }));
    }
    options.iter().find(|o| o.eq_ignore_ascii_case(given)).cloned().ok_or_else(|| {
        let listed: Vec<String> = options.iter().enumerate().map(|(i, o)| format!("{}. {}", i + 1, o)).collect();
        format!("--recommend \"{}\" is not one of the options; give its number or text: {}", given, listed.join(", "))
    })
}

/// A teammate a decision asks: their Slack user id, and the name the route
/// lists them by.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Asked {
    pub id: String,
    pub name: String,
}

/// One stage an approved command's program reports: a run, or a step of
/// one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stage {
    /// `idle`, `working`, `blocked`, `done` or `error`.
    pub state: String,
    pub text: String,
    /// The URL the program gave for it; Slack links only an `https` one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// A reply given in Slack after the item was answered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaterReply {
    pub ts: String,
    /// Empty for a reply without text, such as a file.
    pub text: String,
    pub link: String,
    /// Who wrote it, when it was not the route's owner: a teammate the
    /// decision asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
}

impl Ask {
    /// Whether an approval's time is up; one without a time never was given
    /// any.
    pub fn expired(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        self.kind == AskKind::Approval && !self.expires_at.as_deref().and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok()).is_some_and(|at| now < at)
    }

    /// Whether it can still be answered: open and, for an approval, with the
    /// process that asked still waiting and its time not up.
    pub fn live(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        self.is_open() && (self.kind != AskKind::Approval || (self.waited_on() && !self.expired(now)))
    }

    /// Whether an approved command still runs, so its result is to come.
    pub fn running(&self) -> bool {
        self.kind == AskKind::Approval && self.status == AskStatus::Done && !self.dialog && self.result.is_none() && self.waited_on()
    }

    pub fn is_open(&self) -> bool {
        self.status == AskStatus::Open
    }

    /// Whether a `wait` on it still runs.
    pub fn waited_on(&self) -> bool {
        self.waiter.is_some_and(process_runs)
    }

    /// Whether a closed item's outcome is still left to its running `wait`:
    /// the wait reads the file every two seconds, so it gets the first
    /// `WAIT_FIRST` after the close. Past that, or once the wait has ended,
    /// the window gives the outcome itself (told twice rather than not at all).
    pub fn left_to_wait(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        self.waited_on()
            && self
                .closed_at
                .as_deref()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .is_some_and(|at| now - at.with_timezone(&chrono::Utc) < WAIT_FIRST)
    }

    pub fn close(&mut self, status: AskStatus, answer: Option<&str>, by: &str) {
        self.status = status;
        self.closed_at = Some(chrono::Utc::now().to_rfc3339());
        self.answer = answer.map(|a| a.trim().to_string()).filter(|a| !a.is_empty());
        self.closed_by = Some(by.to_string());
        self.source = None;
        self.answered_by = None;
        self.delivered_at = None;
    }

    /// Whether the user handed this action back for the session to do: closed
    /// by the user from the window with the hand-back note. The session's own
    /// `action done` closes as the agent, so it cannot grant itself the
    /// go-ahead.
    pub fn handed_back(&self) -> bool {
        self.kind == AskKind::Action
            && self.status == AskStatus::Done
            && self.closed_by.as_deref() == Some("user")
            && self.answer.as_deref() == Some(HANDED_BACK)
    }

    /// The text sent to the session when the user answers or finishes it
    /// from the window, for the user to review and submit.
    pub fn message(&self) -> String {
        let from = self.source.as_deref().map(|s| format!("From {}; ", s)).unwrap_or_default();
        let note = self.answer.as_deref().map(|n| format!("\nNote: {}", n)).unwrap_or_default();
        if let (AskKind::Decision, AskStatus::Done, Some(by), Some("github")) = (self.kind, self.status, &self.answered_by, self.closed_by.as_deref()) {
            let login = self.source.as_deref().and_then(|s| s.strip_prefix("github:")).and_then(|s| s.split_whitespace().next()).unwrap_or("?");
            return format!(
                "Decision on: {}\n{}'s answer on GitHub (login {}, Slack user {}), whom you asked: {}\n\nThis is {}'s own act on GitHub and answers only this question. It is not the user's answer, and not their go-ahead for anything else: a merge, release or deploy still needs the user. ({}recorded with `twapp decision`.)",
                self.title,
                by.name,
                login,
                by.id,
                self.answer.as_deref().unwrap_or(""),
                by.name,
                from
            );
        }
        if let (AskKind::Decision, AskStatus::Done, Some(by)) = (self.kind, self.status, &self.answered_by) {
            return format!(
                "Decision on: {}\n{}'s answer (Slack user {}), whom you asked: {}\n\nThis answers only this question, from {}. It is not the user's answer, and not their go-ahead for anything else. ({}recorded with `twapp decision`.)",
                self.title,
                by.name,
                by.id,
                self.answer.as_deref().unwrap_or(""),
                by.name,
                from
            );
        }
        match (self.kind, self.status) {
            (AskKind::Decision, AskStatus::Dropped) => format!("Dropped the decision: {}{}", self.title, note),
            (AskKind::Action, AskStatus::Dropped) => format!("Dropped the action: {}{}", self.title, note),
            (AskKind::Decision, _) => format!(
                "Decision on: {}\nMy answer: {}\n\n({}recorded with `twapp decision`; carry on with it.)",
                self.title,
                self.answer.as_deref().unwrap_or(""),
                from
            ),
            (AskKind::Action, _) if self.handed_back() => self.handback_message(),
            (AskKind::Action, _) if self.source.is_some() => format!("Done: {}\n\n({}recorded with `twapp action`.)", self.title, from),
            (AskKind::Action, _) => format!("Done: {}", self.title),
            (AskKind::Followup, AskStatus::Dropped) => format!("Dropped the follow-up: {}", self.title),
            (AskKind::Followup, _) => format!("Done: {}", self.title),
            (AskKind::Approval, AskStatus::Dropped) => format!("Denied: {}{}", self.title, note),
            (AskKind::Approval, _) => format!("Approved: {}", self.title),
        }
    }

    /// The action handed back: a request for the session to do the titled
    /// step and its exact command itself. Its context is left out: the
    /// session wrote it, and it is not the user's go-ahead.
    pub fn handback_message(&self) -> String {
        let mut text = format!("Do this yourself, you have my go-ahead: {}", self.title);
        if let Some(command) = &self.command {
            text.push_str(&format!("\n\nCommand: {}", command.trim_start_matches("! ")));
        }
        text.push_str("\n\nIf a step needs me (a login prompt, a passkey, a browser sign-in), start it and I will answer the prompt.");
        text
    }

    /// The follow-up as a request to work on it in its own session.
    pub fn pickup_message(&self) -> String {
        let mut text = format!("Go ahead with the follow-up you recorded: {}", self.title);
        if let Some(context) = &self.context {
            text.push_str(&format!("\n\n{}", context));
        }
        if let Some(reference) = &self.reference {
            text.push_str(&format!("\n\nReference: {}", reference));
        }
        text
    }
}

/// The note an action handed back from the window closes with.
pub const HANDED_BACK: &str = "Handed back for the session to do";

pub fn path_in(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// The session's asks, for showing; a file that does not parse reads as none.
pub fn load(dir: &Path) -> Vec<Ask> {
    load_for_update(dir).unwrap_or_default()
}

/// The session's asks for a change to be saved back; a file that does not
/// parse is an error, so a save never replaces what it could not read.
pub fn load_for_update(dir: &Path) -> Result<Vec<Ask>, String> {
    let mut asks = read_file(&path_in(dir))?;
    asks.extend(read_file(&dir.join(APPROVALS_FILE))?);
    Ok(asks)
}

fn read_file(path: &Path) -> Result<Vec<Ask>, String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("reading {}: {}", path.display(), e)),
        Ok(c) if c.trim().is_empty() => Ok(Vec::new()),
        Ok(c) => serde_json::from_str(&c).map_err(|e| format!("{} does not parse ({}); fix or remove it", path.display(), e)),
    }
}

/// Run `change` holding the lock every write of an asks file takes. The
/// window, the Slack engine, the agent's commands and a `wait` all write a
/// session's asks, so a read, change and save must not interleave with
/// another, or one would save over the other's change.
pub fn with_lock<T>(change: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    use std::os::unix::io::AsRawFd;
    let path = lock_path()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let lock = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| format!("opening {}: {}", path.display(), e))?;
    // SAFETY: flock(2) takes the descriptor of a file held open here and a
    // flag; the lock goes when `lock` is closed at the end of this function.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(format!("locking {}: {}", path.display(), std::io::Error::last_os_error()));
    }
    change()
}

/// Where the lock lives: beside twapp's other state, or, for the tests, in
/// the temporary directory, so they never touch the user's.
fn lock_path() -> Result<PathBuf, String> {
    if cfg!(test) {
        return Ok(std::env::temp_dir().join("twapp-tests/asks.lock"));
    }
    let home = dirs::home_dir().ok_or("no home directory to keep asks.lock in")?;
    Ok(home.join(".local/state/twapp/asks.lock"))
}

/// Whether the process exists.
pub(super) fn process_runs(pid: u32) -> bool {
    // SAFETY: kill(2) with signal 0 only checks that the process exists; it
    // takes plain integers and touches no memory.
    i32::try_from(pid).is_ok_and(|pid| unsafe { libc::kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

/// The process whose end means nobody reads this wait's output: the nearest
/// agent harness above it (Claude, Codex), whose session started it in the
/// background, or its parent when no harness runs it.
pub(super) fn anchor() -> u32 {
    let table = crate::status::proctree::ProcTable::snapshot();
    let mut current = std::process::id();
    for _ in 0..64 {
        let Some(entry) = table.get(current) else { break };
        if entry.ppid <= 1 || entry.ppid == current {
            break;
        }
        if table.get(entry.ppid).is_some_and(|p| crate::status::proctree::harness_of(&p.comm).is_some()) {
            return entry.ppid;
        }
        current = entry.ppid;
    }
    std::os::unix::process::parent_id()
}

pub fn save(dir: &Path, asks: &[Ask]) -> Result<(), String> {
    let now = chrono::Utc::now();
    let old = |a: &Ask| a.closed_at.as_deref().and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok()).is_some_and(|at| now - at.with_timezone(&chrono::Utc) > APPROVALS_KEEP);
    let (approvals, rest): (Vec<&Ask>, Vec<&Ask>) = asks.iter().partition(|a| a.kind == AskKind::Approval);
    let approvals: Vec<&Ask> = approvals.into_iter().filter(|a| !old(a)).collect();
    let write = |path: PathBuf, asks: Vec<&Ask>| {
        if asks.is_empty() && !path.exists() {
            return Ok(());
        }
        let json = serde_json::to_string_pretty(&asks).map_err(|e| e.to_string())?;
        super::fsutil::write_atomic(&path, json).map_err(|e| e.to_string())
    };
    write(path_in(dir), rest)?;
    write(dir.join(APPROVALS_FILE), approvals)
}

/// Add an approval request, made by `of` with the id it gets. Unlike the
/// other kinds, one with the same title is another request.
pub(super) fn add_approval(dir: &Path, of: impl FnOnce(String) -> Result<Ask, String>) -> Result<Ask, String> {
    with_lock(|| {
        let mut asks = load_for_update(dir)?;
        close_stale(&mut asks);
        let ask = of(uuid::Uuid::new_v4().to_string())?;
        asks.push(ask.clone());
        save(dir, &asks)?;
        Ok(ask)
    })
}

fn is_stale(ask: &Ask) -> bool {
    ask.is_open() && !ask.live(chrono::Utc::now())
}

fn close_stale(asks: &mut [Ask]) {
    for ask in asks.iter_mut().filter(|a| is_stale(a)) {
        let why = if ask.expired(chrono::Utc::now()) { "Nobody answered before it expired" } else { "The session stopped waiting for it" };
        ask.close(AskStatus::Dropped, Some(why), "agent");
    }
}

/// Close approval requests nobody waits on any more: their process ended
/// without closing them, or their time is up. Returns whether any was.
pub fn end_stale_approvals(dir: &Path) -> Result<bool, String> {
    if !load_for_update(dir)?.iter().any(is_stale) {
        return Ok(false);
    }
    with_lock(|| {
        let mut asks = load_for_update(dir)?;
        close_stale(&mut asks);
        save(dir, &asks).map(|()| true)
    })
}

/// The open asks to show the user, without approval requests nobody waits on
/// and permission dialogs, which the session itself shows.
pub fn open_asks(dir: &Path) -> Vec<Ask> {
    let now = chrono::Utc::now();
    load(dir).into_iter().filter(|a| a.live(now) && !a.dialog).collect()
}

/// Record that an open item still stands.
pub fn keep(dir: &Path, id: &str) -> Result<Ask, String> {
    update(dir, id, |a| {
        if a.kind == AskKind::Approval {
            return Err("an approval request ends with the command that waits on it".into());
        }
        if !a.is_open() {
            return Err(format!("{} {} is closed already", a.kind.noun(), a.id));
        }
        a.stands_at = Some(chrono::Utc::now().to_rfc3339());
        Ok(())
    })
}

/// The permission dialogs asked outside their session too, while they wait.
pub fn open_dialogs(dir: &Path) -> Vec<Ask> {
    let now = chrono::Utc::now();
    load(dir).into_iter().filter(|a| a.live(now) && a.dialog).collect()
}

#[derive(Debug, Default, Clone)]
pub struct Fields {
    pub context: Option<String>,
    pub options: Vec<String>,
    pub command: Option<String>,
    pub after: Option<String>,
    pub reference: Option<String>,
    /// Files checked by `attachment_paths`; `add` copies them into the
    /// item's staging directory and records the copies, replacing any it
    /// had. None keep the item's files.
    pub attachments: Vec<String>,
    /// Remove the item's files.
    pub clear_attachments: bool,
    /// For a decision: the teammates it asks, from `resolve_asked`. None
    /// keep whom the item asked.
    pub asked: Vec<Asked>,
    /// For a decision: what the people it asks approve on GitHub. None keep
    /// what the item had.
    pub on_github: Option<super::on_github::OnGithub>,
    /// For a follow-up: its size. None keep what the item had.
    pub size: Option<FollowupSize>,
    /// Facts as label and value rows. None keep the item's.
    pub facts: Vec<Fact>,
    /// Remove the item's facts.
    pub clear_facts: bool,
    /// For a decision: the option recommended (`--recommend` as given) and
    /// why. None keep the item's, while it still names one of its options.
    pub recommend: Option<String>,
    pub why: Option<String>,
    /// Remove the item's recommendation.
    pub clear_recommendation: bool,
    /// For a decision: the Slack route it goes to, checked by
    /// `slack::named_route`. None keep the item's.
    pub route: Option<String>,
    /// Send the item to its session's route again.
    pub clear_route: bool,
}

/// The context with the line saying where to approve on GitHub, once.
fn with_github_line(context: Option<String>, on: &super::on_github::OnGithub) -> String {
    let line = on.card_line();
    match context.map(|c| c.trim().to_string()).filter(|c| !c.is_empty()) {
        Some(c) if c.contains(&line) => c,
        Some(c) => format!("{c}\n\n{line}"),
        None => line,
    }
}

/// The people `--ask` names, from the session's route's `people:`, by name or
/// by the user id listed there; each once. Refused without a route, for
/// anyone the route does not list, and for its owner, who answers every item
/// already.
pub fn resolve_asked(route: Option<&super::config::SlackRoute>, given: &[String]) -> Result<Vec<Asked>, String> {
    let Some(route) = route else {
        return Err("this session has no Slack route (`twapp slack route` says none), so no teammate can be asked; ask the user instead".into());
    };
    let mut asked: Vec<Asked> = Vec::new();
    for name in given {
        if route.invalid_people.iter().any(|p| p.eq_ignore_ascii_case(name.trim())) {
            return Err(format!("{} is listed under route {}'s people:, but its value is not a Slack user id (U or W, then capitals and digits); only the user can fix it, in slack_asks in config.yaml", name.trim(), route.name));
        }
        let Some(person) = route.person(name) else {
            let known: Vec<&str> = route.people.iter().map(|p| p.name.as_str()).collect();
            let listed = if known.is_empty() { "none listed".to_string() } else { known.join(", ") };
            return Err(format!("{} is not one of route {}'s people ({}); only the user can add someone, under `people:` in slack_asks in config.yaml", name.trim(), route.name, listed));
        };
        if person.id == route.owner {
            return Err(format!("{} is the route's owner, who answers every item already; leave out --ask", person.name));
        }
        if !asked.iter().any(|a| a.id == person.id) {
            asked.push(Asked { id: person.id.clone(), name: person.name.clone() });
        }
    }
    Ok(asked)
}

/// What a file is, from its first bytes: only pictures and videos can be
/// attached, so a credential or a document never leaves the machine as one,
/// whatever its name.
pub fn media_kind(path: &Path) -> Result<&'static str, String> {
    use std::io::Read;
    let mut head = [0u8; 12];
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let n = file.read(&mut head).map_err(|e| e.to_string())?;
    let head = &head[..n];
    let kind = if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        "PNG"
    } else if head.starts_with(&[0xff, 0xd8, 0xff]) {
        "JPEG"
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        "GIF"
    } else if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        "WebP"
    } else if head.len() >= 8 && &head[4..8] == b"ftyp" {
        "MP4 or MOV"
    } else if head.len() >= 8 && matches!(&head[4..8], b"moov" | b"mdat" | b"wide") {
        // An older QuickTime movie, which starts with one of these atoms.
        "MOV"
    } else if head.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        "WebM"
    } else {
        return Err("not a picture (PNG, JPEG, GIF, WebP) or a video (MP4, MOV, WebM)".into());
    };
    Ok(kind)
}

/// Where `add` keeps its copies of attached files, one directory per session
/// and item. The Slack engine uploads only files in here.
pub fn staging_root() -> Result<PathBuf, String> {
    if cfg!(test) {
        return Ok(std::env::temp_dir().join("twapp-tests/attachments"));
    }
    let home = dirs::home_dir().ok_or("no home directory to keep attachments in")?;
    Ok(home.join(".local/state/twapp/attachments"))
}

/// A session's staging directory.
fn staging_of(dir: &Path) -> Result<PathBuf, String> {
    use sha2::Digest;
    let key = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let digest: String = sha2::Sha256::digest(key.to_string_lossy().as_bytes()).iter().take(8).map(|b| format!("{:02x}", b)).collect();
    Ok(staging_root()?.join(digest))
}

/// The file in a session's staging directory naming the session, so the
/// copies can be pruned when nothing else runs there (`prune_all_staged`).
const STAGED_SESSION: &str = ".session";

/// An item's staging directory. The id comes from the asks file, which
/// anything in the session directory can write, so only a plain id (letters,
/// digits and dashes) names one: never a path.
pub fn staging_dir(dir: &Path, id: &str) -> Result<PathBuf, String> {
    let plain = !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !plain {
        return Err(format!("item id {:?} is not a plain id", crate::summary::truncate_chars(id, 80)));
    }
    Ok(staging_of(dir)?.join(id))
}

/// Make the directory and those between it and the staging root
/// owner-only: the copies are the user's pictures.
fn private_dirs(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let root = staging_root()?;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(path).map_err(|e| format!("creating {}: {}", path.display(), e))?;
    for dir in path.ancestors().take_while(|d| d.starts_with(&root)) {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| format!("making {} private: {}", dir.display(), e))?;
    }
    Ok(())
}

/// Copy the files into the item's staging directory, each under its own
/// name (another of the same name gets a number), leaving a copy alone when
/// its bytes are the same so it is not uploaded again, and removing copies
/// no longer attached. Returns the copies' paths. The copies and their
/// directories are owner-only, and a source is read only as a regular file.
pub(crate) fn stage(dir: &Path, id: &str, sources: &[String]) -> Result<Vec<String>, String> {
    let into = staging_dir(dir, id)?;
    private_dirs(&into)?;
    let marker = staging_of(dir)?.join(STAGED_SESSION);
    let key = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    if std::fs::read_to_string(&marker).ok().as_deref() != Some(&*key.to_string_lossy()) {
        super::fsutil::write_atomic_private(&marker, key.to_string_lossy().as_bytes()).map_err(|e| format!("writing {}: {}", marker.display(), e))?;
    }
    let mut staged: Vec<String> = Vec::new();
    for source in sources {
        let name = Path::new(source).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
        let mut target = into.join(&name);
        let mut n = 2;
        while staged.contains(&target.to_string_lossy().to_string()) {
            let (stem, ext) = match name.rsplit_once('.') {
                Some((stem, ext)) => (stem.to_string(), format!(".{}", ext)),
                None => (name.clone(), String::new()),
            };
            target = into.join(format!("{}-{}{}", stem, n, ext));
            n += 1;
        }
        let bytes = super::fsutil::read_regular_file(Path::new(source)).map_err(|e| format!("cannot attach {}: {}", source, e))?;
        if super::fsutil::read_regular_file(&target).ok().as_deref() != Some(bytes.as_slice()) {
            super::fsutil::write_atomic_private(&target, &bytes).map_err(|e| format!("copying {}: {}", source, e))?;
        }
        staged.push(target.to_string_lossy().to_string());
    }
    if let Ok(entries) = std::fs::read_dir(&into) {
        for entry in entries.flatten() {
            if !staged.contains(&entry.path().to_string_lossy().to_string()) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    if staged.is_empty() {
        let _ = std::fs::remove_dir(&into);
    }
    Ok(staged)
}

/// How long the copies of a closed item's files are kept.
const STAGED_KEEP: chrono::TimeDelta = chrono::TimeDelta::days(30);

/// Remove the copies of items that are gone or closed for `STAGED_KEEP`.
/// Returns how many items' copies went.
fn prune_staged(dir: &Path, asks: &[Ask], now: chrono::DateTime<chrono::Utc>) -> usize {
    let Ok(root) = staging_of(dir) else { return 0 };
    prune_items(&root, |id| asks.iter().find(|a| a.id == id).is_some_and(|a| keeps_copies(a, now)))
}

/// Whether the item still keeps its copies: open, or closed less than
/// `STAGED_KEEP` ago.
fn keeps_copies(ask: &Ask, now: chrono::DateTime<chrono::Utc>) -> bool {
    ask.is_open() || ask.closed_at.as_deref().and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok()).is_none_or(|at| now - at.with_timezone(&chrono::Utc) < STAGED_KEEP)
}

/// The item directories that items in these sessions still keep, wherever
/// the copies are, so a session moved since its files were attached keeps
/// them while its items need them.
fn kept_copies(sessions: &[PathBuf], now: chrono::DateTime<chrono::Utc>) -> std::collections::HashSet<PathBuf> {
    let mut kept = std::collections::HashSet::new();
    for dir in sessions {
        for ask in load(dir).iter().filter(|a| keeps_copies(a, now)) {
            kept.extend(ask.attachments.iter().filter_map(|p| Path::new(p).parent().map(Path::to_path_buf)));
        }
    }
    kept
}

/// Whether the file is a copy made for this item in a session directory
/// that has since gone (moved or deleted): under another session's staging
/// directory, in the item's own directory there, with that session's
/// directory no longer present. Only such copies are taken over when the
/// item is added again, so an asks file cannot pull in another live
/// session's files.
fn moved_copy(path: &str, id: &str) -> bool {
    let Ok(root) = staging_root() else { return false };
    let path = Path::new(path);
    let Some(item) = path.parent() else { return false };
    let Some(session) = item.parent() else { return false };
    item.file_name().is_some_and(|n| n == id)
        && session.parent() == Some(root.as_path())
        && std::fs::read_to_string(session.join(STAGED_SESSION)).is_ok_and(|d| !Path::new(&d).is_dir())
}

/// Remove each item directory in a session's staging directory that `keep`
/// does not keep.
fn prune_items(root: &Path, keep: impl Fn(&str) -> bool) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else { return 0 };
    let mut removed = 0;
    for entry in entries.flatten() {
        let id = entry.file_name().to_string_lossy().to_string();
        if !entry.file_type().is_ok_and(|t| t.is_dir()) || keep(&id) {
            continue;
        }
        if std::fs::remove_dir_all(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Prune every session's copies, for the window to run at its start and
/// daily, so copies go even from a session where nothing is added or
/// removed again. `sessions` are the session directories the window knows:
/// copies an item in any of them still keeps are kept, wherever they are,
/// so a session moved since keeps its open items' files. A session whose
/// asks file does not parse is left alone. Otherwise, copies in a session
/// whose directory is gone (deleted, or moved, which takes its asks but not
/// its copies) go `STAGED_KEEP` after their item's directory last changed.
/// Returns how many items' copies went.
pub fn prune_all_staged(sessions: &[PathBuf], now: chrono::DateTime<chrono::Utc>) -> usize {
    let Ok(root) = staging_root() else { return 0 };
    let Ok(entries) = std::fs::read_dir(&root) else { return 0 };
    let kept = kept_copies(sessions, now);
    prune_sessions(entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()), &kept, now)
}

/// `prune_all_staged` over these sessions' staging directories, keeping
/// the item directories in `kept` whatever else holds. Each session is
/// pruned under the asks lock, so copies `add` is still making for an item
/// it has not saved yet are not taken for those of an item that is gone.
fn prune_sessions(sessions: impl Iterator<Item = PathBuf>, kept: &std::collections::HashSet<PathBuf>, now: chrono::DateTime<chrono::Utc>) -> usize {
    let mut removed = 0;
    for staged in sessions {
        removed += with_lock(|| Ok(prune_session(&staged, kept, now))).unwrap_or(0);
    }
    removed
}

fn prune_session(staged: &Path, kept: &std::collections::HashSet<PathBuf>, now: chrono::DateTime<chrono::Utc>) -> usize {
    let removed = {
        let session = std::fs::read_to_string(staged.join(STAGED_SESSION)).ok().map(PathBuf::from).filter(|d| d.is_dir());
        match session {
            Some(dir) => match load_for_update(&dir) {
                Ok(asks) if staging_of(&dir).is_ok_and(|s| s == staged) => {
                    prune_items(staged, |id| kept.contains(&staged.join(id)) || asks.iter().find(|a| a.id == id).is_some_and(|a| keeps_copies(a, now)))
                }
                _ => 0,
            },
            None => prune_items(staged, |id| {
                let changed = std::fs::metadata(staged.join(id)).and_then(|m| m.modified()).ok().map(chrono::DateTime::<chrono::Utc>::from);
                kept.contains(&staged.join(id)) || changed.is_some_and(|at| now - at < STAGED_KEEP)
            }),
        }
    };
    let left = std::fs::read_dir(staged).map(|e| e.flatten().filter(|e| e.file_name() != STAGED_SESSION).count()).unwrap_or(1);
    if left == 0 {
        let _ = std::fs::remove_dir_all(staged);
    }
    removed
}

/// The files to attach, each an existing picture or video within
/// `ATTACH_BYTES`, as absolute paths (a relative one from `base`), each once.
pub fn attachment_paths(paths: &[String], base: &Path) -> Result<Vec<String>, String> {
    let mut found: Vec<String> = Vec::new();
    for given in paths.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        let path = base.join(given);
        let real = path.canonicalize().map_err(|e| format!("cannot attach {}: {}", given, e))?;
        let meta = std::fs::metadata(&real).map_err(|e| format!("cannot attach {}: {}", given, e))?;
        if !meta.is_file() {
            return Err(format!("cannot attach {}: not a file", given));
        }
        if meta.len() > ATTACH_BYTES {
            return Err(format!(
                "cannot attach {}: {} MB, past the {} MB limit; attach a preview (a GIF or PNG) and put a link to the full file in --context",
                given,
                meta.len().div_ceil(1024 * 1024),
                ATTACH_BYTES / (1024 * 1024)
            ));
        }
        media_kind(&real).map_err(|why| format!("cannot attach {}: {}; attach a preview (a PNG or GIF) and put a link to the file in --context", given, why))?;
        let real = real.to_string_lossy().to_string();
        if !found.contains(&real) {
            found.push(real);
        }
    }
    if found.len() > ATTACH_MOST {
        return Err(format!("at most {} files can be attached to one item ({} given)", ATTACH_MOST, found.len()));
    }
    Ok(found)
}

fn clean(text: &str) -> String {
    crate::summary::clean_text(text, TITLE_CHARS)
}

/// Record an ask, or refresh an open one of the same kind and title, so an
/// agent repeating its list does not add the same item twice. Returns the
/// ask and whether it is new.
pub fn add(dir: &Path, kind: AskKind, title: &str, fields: Fields) -> Result<(Ask, bool), String> {
    with_lock(|| add_locked(dir, kind, title, fields))
}

fn add_locked(dir: &Path, kind: AskKind, title: &str, fields: Fields) -> Result<(Ask, bool), String> {
    let title = clean(title);
    if title.is_empty() {
        return Err(format!("a {} needs a title", kind.noun()));
    }
    if kind == AskKind::Followup && title.chars().count() > FOLLOWUP_TITLE_CHARS {
        return Err(format!(
            "a follow-up title is at most {} characters, short enough to name the session started for it ({} given); put the detail in --context",
            FOLLOWUP_TITLE_CHARS,
            title.chars().count()
        ));
    }
    let mut asks = load_for_update(dir)?;
    let now = chrono::Utc::now().to_rfc3339();
    let keep = |new: Option<String>, old: &mut Option<String>| {
        if let Some(v) = new.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) {
            *old = Some(v);
        }
    };
    let (ask, new) = match asks.iter_mut().find(|a| a.is_open() && a.kind == kind && a.title.eq_ignore_ascii_case(&title)) {
        Some(existing) => {
            keep(fields.context, &mut existing.context);
            keep(fields.command, &mut existing.command);
            keep(fields.after, &mut existing.after);
            keep(fields.reference, &mut existing.reference);
            if !fields.options.is_empty() {
                existing.options = fields.options.into_iter().map(|o| o.trim().to_string()).filter(|o| !o.is_empty()).collect();
            }
            if fields.clear_facts {
                existing.facts = Vec::new();
            } else if !fields.facts.is_empty() {
                existing.facts = fields.facts;
            }
            match fields.recommend {
                Some(given) => {
                    let why = fields.why.map(|w| w.trim().to_string()).filter(|w| !w.is_empty());
                    existing.recommendation = Some(Recommendation { choice: recommended_choice(&given, &existing.options)?, why });
                }
                None if fields.clear_recommendation => existing.recommendation = None,
                None => {
                    // New options can leave the old recommendation naming none.
                    let stale = existing.recommendation.as_ref().is_some_and(|r| !existing.options.is_empty() && !existing.options.contains(&r.choice));
                    if stale {
                        existing.recommendation = None;
                    }
                }
            }
            if !fields.asked.is_empty() {
                existing.asked = fields.asked;
            }
            if fields.size.is_some() {
                existing.size = fields.size;
            }
            if fields.clear_route {
                existing.route = None;
            } else if fields.route.is_some() {
                existing.route = fields.route;
            }
            if let Some(on) = fields.on_github {
                let mut context = existing.context.take();
                if let (Some(c), Some(old)) = (context.as_mut(), existing.on_github.as_ref()) {
                    *c = c.replace(&old.card_line(), "").trim().to_string();
                }
                existing.context = Some(with_github_line(context, &on));
                existing.on_github = Some(on);
            }
            if fields.clear_attachments {
                stage(dir, &existing.id, &[])?;
                existing.attachments = Vec::new();
            } else if !fields.attachments.is_empty() {
                existing.attachments = stage(dir, &existing.id, &fields.attachments)?;
            } else if let Ok(own) = staging_dir(dir, &existing.id) {
                // The session moved since its files were attached: its copies
                // are where the old directory's were, which the engine does
                // not upload from. Take over those still there. Only an
                // explicit --attach fails an add on a file: a copy gone since
                // stays named, for the window and the engine to show as gone.
                let outside: Vec<&String> = existing.attachments.iter().filter(|p| !Path::new(p).starts_with(&own)).collect();
                if !outside.is_empty() && outside.iter().all(|p| moved_copy(p, &existing.id)) {
                    let (present, gone): (Vec<String>, Vec<String>) = existing.attachments.iter().cloned().partition(|p| Path::new(p).is_file());
                    if !present.is_empty() {
                        if let Ok(mut taken) = stage(dir, &existing.id, &present) {
                            taken.extend(gone);
                            existing.attachments = taken;
                        }
                    }
                }
            }
            existing.updated_at = Some(now);
            (existing.clone(), false)
        }
        None => {
            let id = uuid::Uuid::new_v4().to_string()[..8].to_string();
            let options: Vec<String> = fields.options.into_iter().map(|o| o.trim().to_string()).filter(|o| !o.is_empty()).collect();
            let recommendation = match fields.recommend {
                Some(given) => Some(Recommendation { choice: recommended_choice(&given, &options)?, why: fields.why.map(|w| w.trim().to_string()).filter(|w| !w.is_empty()) }),
                None => None,
            };
            let attachments = if fields.attachments.is_empty() { Vec::new() } else { stage(dir, &id, &fields.attachments)? };
            let ask = Ask {
                id,
                kind,
                title,
                context: match &fields.on_github {
                    Some(on) => Some(with_github_line(fields.context, on)),
                    None => fields.context.filter(|c| !c.trim().is_empty()),
                },
                options,
                command: fields.command.filter(|c| !c.trim().is_empty()),
                after: fields.after.filter(|a| !a.trim().is_empty()),
                reference: fields.reference.filter(|r| !r.trim().is_empty()),
                attachments,
                facts: fields.facts,
                recommendation,
                route: fields.route,
                status: AskStatus::Open,
                created_at: now,
                updated_at: None,
                closed_at: None,
                answer: None,
                closed_by: None,
                source: None,
                waiter: None,
                delivered_at: None,
                cwd: None,
                expires_at: None,
                dialog: false,
                result: None,
                stages: Vec::new(),
                later_replies: Vec::new(),
                stands_at: None,
                asked: fields.asked,
                answered_by: None,
                on_github: fields.on_github,
                size: fields.size,
            };
            asks.push(ask.clone());
            (ask, true)
        }
    };
    save(dir, &asks)?;
    prune_staged(dir, &asks, chrono::Utc::now());
    Ok((ask, new))
}

/// Change one ask by id or unique id prefix, re-reading the file first.
pub fn update(dir: &Path, id: &str, change: impl FnOnce(&mut Ask) -> Result<(), String>) -> Result<Ask, String> {
    with_lock(|| update_locked(dir, id, change))
}

fn update_locked(dir: &Path, id: &str, change: impl FnOnce(&mut Ask) -> Result<(), String>) -> Result<Ask, String> {
    let mut asks = load_for_update(dir)?;
    let matches: Vec<usize> = asks.iter().enumerate().filter(|(_, a)| a.id.starts_with(id)).map(|(i, _)| i).collect();
    let index = match matches.as_slice() {
        [one] => *one,
        [] => return Err(format!("no item {}", id)),
        _ => return Err(format!("{} matches more than one item", id)),
    };
    change(&mut asks[index])?;
    let updated = asks[index].clone();
    save(dir, &asks)?;
    Ok(updated)
}

/// How often `wait` rereads the asks file: a local read, so a short one.
const WAIT_POLL: Duration = Duration::from_secs(2);

/// How long a running `wait` has to take an outcome before the window (its
/// card or the Slack engine) gives it to the session itself.
pub const WAIT_FIRST: chrono::TimeDelta = chrono::TimeDelta::seconds(10);

/// Block until the item is answered, done or dropped, wherever that
/// happens (the window, Slack, the agent), and hand the text the session
/// would be sent to `give` (which prints it). Marks it delivered only once
/// `give` succeeded, so the window does not send it again; a wait that
/// cannot give it leaves the window to send it. Gives up after `timeout`,
/// and once the harness that started it has ended, since nobody would read
/// what it prints.
///
/// In a Codex session printing it is not delivering it: a background
/// command's exit starts no turn there. The outcome is owed to the session
/// (`cli::owed`) and marked delivered once its conversation shows it.
pub fn wait(dir: &Path, id: &str, timeout: Option<Duration>, give: impl FnOnce(&str) -> std::io::Result<()>) -> Result<(), String> {
    wait_every(dir, id, timeout, WAIT_POLL, anchor(), give)
}

fn wait_every(dir: &Path, id: &str, timeout: Option<Duration>, every: Duration, anchor: u32, give: impl FnOnce(&str) -> std::io::Result<()>) -> Result<(), String> {
    let started = Instant::now();
    let me = std::process::id();
    let ask = update(dir, id, |a| {
        a.waiter = Some(me);
        Ok(())
    })?;
    // Whatever ends the wait, the item no longer counts on it.
    let release = |dir: &Path| {
        let _ = update(dir, &ask.id, |a| {
            if a.waiter == Some(me) {
                a.waiter = None;
            }
            Ok(())
        });
    };
    let closed = loop {
        if !process_runs(anchor) {
            release(dir);
            return Err(format!("the session that started this wait has ended (process {} is gone); the window sends the outcome", anchor));
        }
        let Some(now) = load_for_update(dir)?.into_iter().find(|a| a.id == ask.id) else {
            return Err(format!("{} {} was removed", ask.kind.noun(), ask.id));
        };
        if !now.is_open() {
            break now;
        }
        if timeout.is_some_and(|t| started.elapsed() >= t) {
            release(dir);
            return Err(format!("still open: {} {} \"{}\"", now.kind.noun(), now.id, now.title));
        }
        std::thread::sleep(every);
    };
    let codex = super::owed::is_codex(dir);
    let mut text = closed.message();
    if codex {
        match super::owed::owe_answer(dir, &closed, &text) {
            Ok(Some(owed)) => text = owed.message(),
            Ok(None) => {}
            Err(e) => {
                release(dir);
                return Err(format!("could not record that the session is owed the outcome: {}\n{}", e, text));
            }
        }
    }
    if let Err(e) = give(&text) {
        release(dir);
        return Err(format!("could not give the session the outcome ({}); the window sends it instead", e));
    }
    update(dir, &closed.id, |a| {
        if !codex {
            a.delivered_at = Some(chrono::Utc::now().to_rfc3339());
        }
        a.waiter = None;
        Ok(())
    })?;
    Ok(())
}

pub fn remove(dir: &Path, id: &str) -> Result<(), String> {
    with_lock(|| remove_locked(dir, id))
}

fn remove_locked(dir: &Path, id: &str) -> Result<(), String> {
    let mut asks = load_for_update(dir)?;
    let before = asks.len();
    asks.retain(|a| !a.id.starts_with(id));
    match before - asks.len() {
        0 => Err(format!("no item {}", id)),
        1 => {
            save(dir, &asks)?;
            prune_staged(dir, &asks, chrono::Utc::now());
            Ok(())
        }
        _ => Err(format!("{} matches more than one item", id)),
    }
}

// --- CLI -----------------------------------------------------------------------

#[derive(Subcommand, Debug)]
// Parsed once per command; its size does not matter.
#[allow(clippy::large_enum_variant)]
pub enum AskCommands {
    /// Record one; prints its id. Adding an open one with the same title again
    /// updates it instead.
    Add {
        title: String,
        /// What the user needs to know to act on it
        #[arg(long)]
        context: Option<String>,
        /// A choice the user can pick (decisions; repeat for each)
        #[arg(long = "option")]
        options: Vec<String>,
        /// A command for the user to run (actions)
        #[arg(long)]
        command: Option<String>,
        /// When it can be done, e.g. "after PR 495 merges" (actions)
        #[arg(long)]
        after: Option<String>,
        /// Ticket, PR or URL it is about
        #[arg(long = "ref")]
        reference: Option<String>,
        /// A picture or video the user needs to see: a design, a screenshot,
        /// a preview (decisions and actions; repeat for each, at most 10 of
        /// 20 MB). twapp keeps a copy, shows it in the window and uploads it
        /// into the item's Slack thread. Adding the item again with --attach
        /// replaces its files; without it, they stay.
        #[arg(long = "attach")]
        attachments: Vec<String>,
        /// Remove the item's files (when adding it again)
        #[arg(long, conflicts_with = "attachments")]
        no_attach: bool,
        /// A fact the user weighs, as "Label=value" (decisions and actions;
        /// repeat for each, at most 20): shown as a table in the window and
        /// on the Slack card, above the context. Put numbers, dates, costs,
        /// rules and what each option means here rather than in a paragraph.
        /// Adding the item again with --fact replaces its facts.
        #[arg(long = "fact", value_name = "LABEL=VALUE")]
        facts: Vec<String>,
        /// Remove the item's facts (when adding it again)
        #[arg(long, conflicts_with = "facts")]
        no_fact: bool,
        /// The option you recommend (decisions): its number or its text, or
        /// with no options the answer in words. The window and the Slack
        /// card mark it and show --why. Every decision should carry one. A
        /// number is read as an option's number, so for options that are
        /// themselves numbers give the number of the option.
        #[arg(long, value_name = "OPTION")]
        recommend: Option<String>,
        /// Why you recommend it, by the user's rules and what you know
        /// (decisions, with --recommend): a sentence or two.
        #[arg(long, requires = "recommend")]
        why: Option<String>,
        /// Remove the item's recommendation (when adding it again)
        #[arg(long, conflicts_with = "recommend")]
        no_recommend: bool,
        /// The Slack route to ask in, by its name in config.yaml, in place
        /// of the session's own (decisions): for a session working for
        /// several brands, the brand this question is about. Its answer
        /// comes from that route's owner.
        #[arg(long)]
        route: Option<String>,
        /// Send the item to the session's own route again (when adding it again)
        #[arg(long, conflicts_with = "route")]
        no_route: bool,
        /// Ask a teammate instead of the user (decisions; repeat for each):
        /// a name, or user id, from the `people:` of the session's Slack
        /// route. The decision is posted to the route at once, mentioning
        /// them, and their reply or click answers it, for this question only.
        /// `codeowners:<PR URL>` asks the code owners of the files the pull
        /// request changes (and its requested reviewers), and
        /// `environment:<owner/repo>:<name>` an environment's required
        /// reviewers, each mapped through `people:` entries with `github:`.
        #[arg(long = "ask", value_name = "PERSON|SOURCE")]
        ask: Vec<String>,
        /// What the teammates asked approve on GitHub under their own login
        /// (decisions, with --ask): a pull request URL, pinned to its head
        /// commit, or a workflow run URL, pinned to the environments it
        /// waits on. The window records their approval, change request or
        /// rejection there as the answer.
        #[arg(long = "on-github", value_name = "URL")]
        on_github: Option<String>,
        /// How large the work is (follow-ups): quick (small and
        /// self-contained, starts as a quick task), regular (a normal
        /// session) or effort (larger work, starts as its own effort whose
        /// agent may start sessions of its own). Whoever starts it, in the
        /// window or with `twapp work --followup <id>`, starts it this way.
        #[arg(long, value_enum)]
        size: Option<FollowupSize>,
        /// Print the id, then wait as `wait <id>` does (decisions and
        /// actions). Run it in the background: it exits with the answer or
        /// outcome once the user gives it, in the window or in Slack.
        #[arg(long)]
        wait: bool,
        /// With --wait: give up after this many minutes (exits 1; the item stays open)
        #[arg(long, requires = "wait")]
        timeout: Option<u64>,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// List open ones (with --all, closed ones and their answers too)
    List {
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Record the user's answer to a decision they gave in the conversation
    Answer {
        id: String,
        answer: String,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Mark it done: the user did it, or the follow-up was picked up
    Done {
        id: String,
        /// How it ended
        #[arg(long)]
        note: Option<String>,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Say that an open decision, action or follow-up still stands, so the window's card shows it as current again
    Keep {
        id: String,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Mark it no longer needed
    Drop {
        id: String,
        #[arg(long)]
        note: Option<String>,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Delete it
    Remove {
        id: String,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Remind the user of an open decision now: the window posts a reply in
    /// its Slack thread that mentions them, within a pass (about 20
    /// seconds). The route also reminds on its own (`remind:` in config.yaml).
    Bump {
        id: String,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Wait until it is answered, done or dropped (in the window, in Slack or
    /// by the agent), then print what happened and exit. Run it in the
    /// background: its exit brings the answer into the session even while
    /// the session works, and the window then does not send it again. Exits
    /// 1 on its timeout, when the item is removed, or when its session has
    /// ended (the window then sends the answer).
    Wait {
        id: String,
        /// Give up after this many minutes (exits 1; the item stays open)
        #[arg(long)]
        timeout: Option<u64>,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
}

fn resolve_dir(dir: Option<&str>) -> PathBuf {
    super::session_dir(dir)
}

/// What a decision lacks that the user asked every one to carry: a
/// recommendation with its reason, and facts rather than a long paragraph.
fn form_hint(ask: &Ask) -> Option<String> {
    if ask.kind != AskKind::Decision {
        return None;
    }
    let mut missing = Vec::new();
    match &ask.recommendation {
        None => missing.push("your recommendation (--recommend <option> --why \"<reason, by the user's rules>\")"),
        Some(r) if r.why.is_none() => missing.push("why you recommend it (--why)"),
        Some(_) => {}
    }
    let long = ask.context.as_deref().is_some_and(|c| c.chars().count() > 400 && !c.contains("\n\n"));
    if ask.facts.is_empty() && long {
        missing.push("its facts as rows (--fact \"Label=value\") or the context in short paragraphs, not one long one");
    }
    (!missing.is_empty()).then(|| format!("The user asked that every decision carries {}. Add the same title again with them to update it.", missing.join(", and ")))
}

pub(super) fn print_ask(a: &Ask) {
    let state = match a.status {
        AskStatus::Open => "open",
        AskStatus::Done if a.kind == AskKind::Decision => "answered",
        AskStatus::Done if a.kind == AskKind::Approval => "approved",
        AskStatus::Dropped if a.kind == AskKind::Approval && a.closed_by.as_deref() != Some("agent") => "denied",
        AskStatus::Done => "done",
        AskStatus::Dropped => "dropped",
    };
    println!("{}  [{}] {}", a.id, state, a.title);
    if let Some(size) = a.size {
        println!("          size: {}", size.label());
    }
    if !a.options.is_empty() {
        println!("          options: {}", a.options.join(" | "));
    }
    for fact in &a.facts {
        println!("          fact: {}: {}", fact.label, fact.value);
    }
    if let Some(r) = &a.recommendation {
        match &r.why {
            Some(why) => println!("          recommended: {} ({})", r.choice, why),
            None => println!("          recommended: {}", r.choice),
        }
    }
    if let Some(route) = &a.route {
        let known = super::config::get_slack_routes().iter().any(|r| r.name == *route);
        println!("          route: {}{}", route, if known { "" } else { " (not in config.yaml: not posted to Slack)" });
    }
    if let Some(c) = &a.command {
        println!("          run: {}", c);
    }
    if let Some(after) = &a.after {
        println!("          after: {}", after);
    }
    for file in &a.attachments {
        println!("          file: {}", file);
    }
    if let Some(answer) = &a.answer {
        println!("          {}: {}", if a.kind == AskKind::Decision { "answer" } else { "note" }, answer);
    }
    if let Some(result) = &a.result {
        println!("          result: {}", result);
    }
    if !a.asked.is_empty() {
        let who: Vec<String> = a.asked.iter().map(|p| format!("{} ({})", p.name, p.id)).collect();
        println!("          asked: {}", who.join(", "));
    }
    if let Some(source) = &a.source {
        match &a.answered_by {
            Some(by) => println!("          from: {} {}", by.name, source),
            None => println!("          from: {}", source),
        }
    }
    for reply in &a.later_replies {
        println!("          later reply: {} ({})", if reply.text.is_empty() { "(without text)" } else { &reply.text }, reply.link);
    }
}

pub fn run_command(kind: AskKind, command: AskCommands) -> i32 {
    let result: Result<(), String> = (|| match command {
        AskCommands::Add { title, context, options, command, after, reference, attachments, no_attach, route: item_route, no_route, facts, no_fact, recommend, why, no_recommend, ask: ask_people, on_github, size, wait: wait_after, timeout, dir } => {
            if kind != AskKind::Followup && size.is_some() {
                return Err("--size is for follow-ups".into());
            }
            if on_github.is_some() && (kind != AskKind::Decision || ask_people.is_empty()) {
                return Err("--on-github is for decisions asked of teammates with --ask".into());
            }
            if kind != AskKind::Decision && !ask_people.is_empty() {
                return Err(format!("--ask is for decisions: only the user can do an {}, and only the user approves a command", if kind == AskKind::Action { "action" } else { "item like this" }));
            }
            if kind != AskKind::Decision && !options.is_empty() {
                return Err("--option is for decisions".into());
            }
            if kind != AskKind::Action && (command.is_some() || after.is_some()) {
                return Err("--command and --after are for actions".into());
            }
            if kind != AskKind::Decision && (recommend.is_some() || why.is_some() || no_recommend) {
                return Err("--recommend, --why and --no-recommend are for decisions".into());
            }
            if why.is_some() && recommend.is_none() {
                return Err("--why goes with --recommend: give the option you recommend again with its reason".into());
            }
            if kind == AskKind::Followup && (!facts.is_empty() || no_fact) {
                return Err("--fact is for decisions and actions; put a follow-up's detail in --context".into());
            }
            if facts.len() > FACTS {
                return Err(format!("at most {} facts ({} given); put the rest in --context", FACTS, facts.len()));
            }
            let facts = facts.iter().map(|f| Fact::parse(f)).collect::<Result<Vec<_>, _>>()?;
            if kind == AskKind::Followup && (!attachments.is_empty() || no_attach) {
                return Err("--attach is for decisions and actions".into());
            }
            if kind == AskKind::Followup && wait_after {
                return Err("--wait is for decisions and actions".into());
            }
            let timeout = timeout_of(timeout)?;
            let attachments = attachment_paths(&attachments, &std::env::current_dir().map_err(|e| e.to_string())?)?;
            let dir = resolve_dir(dir.as_deref());
            let routes = super::config::get_slack_routes();
            let effort = super::hosted_effort(&dir);
            if kind != AskKind::Decision && (item_route.is_some() || no_route) {
                return Err(format!("--route is for decisions{}", if kind == AskKind::Action { ": an action is shown only in the window" } else { "" }));
            }
            let named = item_route.as_deref().map(|name| super::slack::named_route(&routes, name)).transpose()?;
            let route = named.clone().or_else(|| super::slack::route_of_dir(&routes, &dir, effort.as_deref()).0);
            let asked = if ask_people.is_empty() {
                Vec::new()
            } else {
                let mut sources = Vec::new();
                let mut names = Vec::new();
                for given in &ask_people {
                    match super::reviewers::parse_source(given) {
                        Some(source) => sources.push(source?),
                        None => names.push(given.clone()),
                    }
                }
                let named = resolve_asked(route.as_ref(), &names)?;
                if sources.is_empty() {
                    named
                } else {
                    let route = route.as_ref().ok_or("this session has no Slack route (`twapp slack route` says none), so no teammate can be asked; ask the user instead")?;
                    let (asked, unmapped) = super::reviewers::resolve(route, &sources, &named, &super::reviewers::GhGithub)?;
                    if !unmapped.is_empty() {
                        eprintln!("Not asked, since route {}'s people: maps no Slack id to them: {}", route.name, unmapped.join(", "));
                    }
                    asked
                }
            };
            let on_github = match (on_github, route.as_ref()) {
                (Some(url), Some(route)) => {
                    let target = super::on_github::parse_target(&url)?;
                    let without = super::on_github::without_login(route, &asked)?;
                    let pinned = super::on_github::Reader::pin(&super::on_github::Gh, &target)?;
                    if !without.is_empty() {
                        eprintln!("{} can answer only in Slack: route {}'s people: gives them no GitHub login", without.join(", "), route.name);
                    }
                    Some(pinned)
                }
                _ => None,
            };
            let (ask, new) = add(&dir, kind, &title, Fields { context, options, command, after, reference, attachments, clear_attachments: no_attach, asked, on_github, size, route: named.map(|r| r.name), clear_route: no_route, facts, clear_facts: no_fact, recommend, why, clear_recommendation: no_recommend })?;
            super::hub_link::notify_changed();
            {
                use std::io::Write;
                let mut out = std::io::stdout().lock();
                writeln!(out, "{}", ask.id).and_then(|_| out.flush()).map_err(|e| e.to_string())?;
            }
            if !new {
                eprintln!("Updated the open {} with the same title.", kind.noun());
            }
            if let Some(hint) = super::slack::links::version_hint(kind == AskKind::Decision && route.is_some(), &ask.title, ask.context.as_deref().unwrap_or_default()) {
                eprintln!("{}", hint);
            }
            if let Some(hint) = form_hint(&ask) {
                eprintln!("{}", hint);
            }
            if wait_after {
                return wait(&dir, &ask.id, timeout, |text| {
                    use std::io::Write;
                    let mut out = std::io::stdout().lock();
                    writeln!(out, "{}", text)?;
                    out.flush()
                });
            }
            if let Some(hint) = wait_hint(kind, &ask.id).filter(|_| new) {
                eprintln!("{}", hint);
            }
            Ok(())
        }
        AskCommands::List { all, json, dir } => {
            let asks: Vec<Ask> = load(&resolve_dir(dir.as_deref()))
                .into_iter()
                .filter(|a| a.kind == kind && (all || a.is_open()))
                .collect();
            if json {
                println!("{}", serde_json::to_string_pretty(&asks).unwrap_or_default());
            } else if asks.is_empty() {
                println!("No {}s{}.", kind.noun(), if all { "" } else { " open" });
            } else {
                let dir = resolve_dir(dir.as_deref());
                let in_slack = super::slack::permalinks(&crate::gui::hub::session_key(&dir.to_string_lossy()));
                let owed = super::owed::load(&dir).unwrap_or_default();
                for ask in &asks {
                    print_ask(ask);
                    if owed.iter().any(|o| matches!(&o.about, super::owed::About::Ask { id, .. } if *id == ask.id)) {
                        println!("          not in the session's conversation yet; the window sends it");
                    }
                    if let Some(link) = in_slack.get(&ask.id) {
                        println!("          in Slack: {}", link);
                    }
                }
            }
            Ok(())
        }
        AskCommands::Answer { id, answer, dir } => {
            if kind != AskKind::Decision {
                return Err("only decisions take an answer; use done".into());
            }
            update(&resolve_dir(dir.as_deref()), &id, |a| {
                a.close(AskStatus::Done, Some(&answer), "agent");
                Ok(())
            })?;
            super::hub_link::notify_changed();
            Ok(())
        }
        AskCommands::Done { id, note, dir } => close_cmd(&id, AskStatus::Done, note, dir),
        AskCommands::Drop { id, note, dir } => close_cmd(&id, AskStatus::Dropped, note, dir),
        AskCommands::Keep { id, dir } => {
            keep(&resolve_dir(dir.as_deref()), &id)?;
            super::hub_link::notify_changed();
            Ok(())
        }
        AskCommands::Remove { id, dir } => {
            remove(&resolve_dir(dir.as_deref()), &id)?;
            super::hub_link::notify_changed();
            Ok(())
        }
        AskCommands::Bump { id, dir } => {
            if kind != AskKind::Decision {
                return Err(format!("only a decision is in Slack to remind of; {}s stay in the window", kind.noun()));
            }
            let dir = resolve_dir(dir.as_deref());
            let found: Vec<Ask> = load(&dir).into_iter().filter(|a| a.kind == kind && a.id.starts_with(&id)).collect();
            let ask = match found.as_slice() {
                [one] => one,
                [] => return Err(format!("no decision {}", id)),
                _ => return Err(format!("{} matches more than one item", id)),
            };
            if !ask.is_open() {
                return Err(format!("decision {} is already closed", ask.id));
            }
            let link = super::slack::request_bump(&crate::gui::hub::session_key(&dir.to_string_lossy()), &ask.id)?;
            println!(
                "The window posts a reminder in the decision's Slack thread within about 20 seconds{}.",
                link.map(|l| format!(": {}", l)).unwrap_or_default()
            );
            Ok(())
        }
        AskCommands::Wait { id, timeout, dir } => {
            let timeout = timeout_of(timeout)?;
            wait(&resolve_dir(dir.as_deref()), &id, timeout, |text| {
                use std::io::Write;
                let mut out = std::io::stdout().lock();
                writeln!(out, "{}", text)?;
                out.flush()
            })
        }
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("Error: {}", e);
            1
        }
    }
}

/// What `add` tells the agent about waiting for the item. A decision's answer
/// reaches a session that works on only through a `wait`, so for a decision
/// it is a requirement; for an action, only when the work waits on it.
fn wait_hint(kind: AskKind, id: &str) -> Option<String> {
    match kind {
        AskKind::Decision => Some(format!(
            "Now run `twapp decision wait {}` in the background (or add with --wait), and act on the answer when it exits: nothing else tells this session the answer arrived while it works, in the window or in Slack.",
            id
        )),
        AskKind::Action => Some(format!(
            "When your work waits on it, run `twapp action wait {}` in the background: it exits with the outcome once the user gives it.",
            id
        )),
        _ => None,
    }
}

/// `--timeout` in minutes as a duration; a number of minutes too large to
/// count in seconds is refused rather than wrapped to a short wait.
fn timeout_of(minutes: Option<u64>) -> Result<Option<Duration>, String> {
    minutes.map(|m| m.checked_mul(60).map(Duration::from_secs).ok_or_else(|| "--timeout is too large".to_string())).transpose()
}

fn close_cmd(id: &str, status: AskStatus, note: Option<String>, dir: Option<String>) -> Result<(), String> {
    if note.as_deref().map(str::trim) == Some(HANDED_BACK) {
        return Err("only the user hands an action back, from the window".into());
    }
    update(&resolve_dir(dir.as_deref()), id, |a| {
        a.close(status, note.as_deref(), "agent");
        Ok(())
    })?;
    super::hub_link::notify_changed();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("twapp-asks-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn an_items_route_is_kept_until_given_another_or_taken_off() {
        let d = dir();
        let (ask, _) = add(&d, AskKind::Decision, "Which cover?", Fields { route: Some("brand-b".into()), ..Default::default() }).unwrap();
        assert_eq!(ask.route.as_deref(), Some("brand-b"));
        let (kept, _) = add(&d, AskKind::Decision, "Which cover?", Fields { context: Some("more".into()), ..Default::default() }).unwrap();
        assert_eq!(kept.route.as_deref(), Some("brand-b"), "adding it again without --route keeps it");
        let (back, _) = add(&d, AskKind::Decision, "Which cover?", Fields { clear_route: true, ..Default::default() }).unwrap();
        assert_eq!(back.route, None, "--no-route sends it to the session's route again");
    }

    #[test]
    fn a_fact_is_a_label_and_a_value() {
        assert_eq!(Fact::parse(" Royalty = $2.10 = net ").unwrap(), Fact { label: "Royalty".into(), value: "$2.10 = net".into() });
        assert!(Fact::parse("no equals sign").unwrap_err().contains("has no ="));
        assert!(Fact::parse("Label=").is_err());
        assert!(Fact::parse(&format!("Label={}", "x".repeat(FACT_VALUE_CHARS + 1))).unwrap_err().contains("--context"));
    }

    #[test]
    fn a_recommendation_names_an_option_by_number_or_text_and_lapses_with_it() {
        let d = dir();
        let options = || vec!["Ship Friday".to_string(), "Wait a week".to_string()];
        let rec = |given: &str| Fields { options: options(), recommend: Some(given.into()), why: Some("Our rule: no weekend launches.".into()), ..Default::default() };
        let (ask, _) = add(&d, AskKind::Decision, "When to ship?", rec("2")).unwrap();
        assert_eq!(ask.recommendation, Some(Recommendation { choice: "Wait a week".into(), why: Some("Our rule: no weekend launches.".into()) }));
        assert_eq!(ask.recommendation.as_ref().unwrap().option_number(&ask.options), Some(2));
        let (ask, _) = add(&d, AskKind::Decision, "When to ship?", rec("ship friday")).unwrap();
        assert_eq!(ask.recommendation.unwrap().choice, "Ship Friday", "the option's own text");
        assert!(add(&d, AskKind::Decision, "When to ship?", rec("3")).unwrap_err().contains("there are 2 options"));
        assert!(add(&d, AskKind::Decision, "When to ship?", rec("Tomorrow")).unwrap_err().contains("1. Ship Friday, 2. Wait a week"));
        let (kept, _) = add(&d, AskKind::Decision, "When to ship?", Fields { context: Some("more".into()), ..Default::default() }).unwrap();
        assert_eq!(kept.recommendation.unwrap().choice, "Ship Friday", "adding it again without --recommend keeps it");
        let (lapsed, _) = add(&d, AskKind::Decision, "When to ship?", Fields { options: vec!["Today".into(), "Never".into()], ..Default::default() }).unwrap();
        assert_eq!(lapsed.recommendation, None, "it named an option no longer there");
        let (free, _) = add(&d, AskKind::Decision, "Which title?", Fields { recommend: Some("Hen Counts to Five".into()), ..Default::default() }).unwrap();
        assert_eq!(free.recommendation.unwrap().choice, "Hen Counts to Five", "with no options, the answer in words");
    }

    #[test]
    fn a_decision_without_a_recommendation_is_reminded_of_one() {
        let d = dir();
        let (bare, _) = add(&d, AskKind::Decision, "Which?", Fields { options: vec!["A".into(), "B".into()], ..Default::default() }).unwrap();
        assert!(form_hint(&bare).unwrap().contains("--recommend"));
        let (no_why, _) = add(&d, AskKind::Decision, "Which?", Fields { recommend: Some("A".into()), ..Default::default() }).unwrap();
        assert!(form_hint(&no_why).unwrap().contains("--why"));
        let (full, _) = add(&d, AskKind::Decision, "Which?", Fields { recommend: Some("A".into()), why: Some("cheaper".into()), facts: vec![Fact::parse("Cost=$4").unwrap()], ..Default::default() }).unwrap();
        assert_eq!(form_hint(&full), None);
        let (wall, _) = add(&d, AskKind::Decision, "Which?", Fields { context: Some("word ".repeat(100)), facts: Vec::new(), ..Default::default() }).unwrap();
        assert_eq!(wall.facts.len(), 1, "adding it again without --fact keeps them");
        let (replaced, _) = add(&d, AskKind::Decision, "Which?", Fields { facts: vec![Fact::parse("Cost=$5").unwrap(), Fact::parse("Due=Friday").unwrap()], ..Default::default() }).unwrap();
        assert_eq!(replaced.facts.iter().map(|f| f.value.as_str()).collect::<Vec<_>>(), ["$5", "Friday"], "--fact replaces them");
        let (cleared, _) = add(&d, AskKind::Decision, "Which?", Fields { clear_facts: true, clear_recommendation: true, ..Default::default() }).unwrap();
        assert!(cleared.facts.is_empty() && cleared.recommendation.is_none(), "--no-fact and --no-recommend remove them");
        let (other, _) = add(&d, AskKind::Decision, "Other?", Fields { context: Some("word ".repeat(100)), recommend: Some("Yes".into()), why: Some("x".into()), ..Default::default() }).unwrap();
        assert!(form_hint(&other).unwrap().contains("--fact"), "one long paragraph and no facts");
        let (action, _) = add(&d, AskKind::Action, "Sign in", Fields::default()).unwrap();
        assert_eq!(form_hint(&action), None);
    }

    #[test]
    fn a_followup_keeps_its_size_until_given_another() {
        let d = dir();
        let sized = |size| Fields { size: Some(size), ..Default::default() };
        let (first, _) = add(&d, AskKind::Followup, "Fix the redirect URI claim", sized(FollowupSize::Quick)).unwrap();
        assert_eq!(first.size, Some(FollowupSize::Quick));
        let (again, new) = add(&d, AskKind::Followup, "Fix the redirect URI claim", Fields { context: Some("more".into()), ..Default::default() }).unwrap();
        assert!(!new);
        assert_eq!(again.size, Some(FollowupSize::Quick), "adding it again without --size keeps the size");
        let (resized, _) = add(&d, AskKind::Followup, "Fix the redirect URI claim", sized(FollowupSize::Effort)).unwrap();
        assert_eq!(resized.size, Some(FollowupSize::Effort));
        let stored = load(&d).into_iter().find(|a| a.id == first.id).unwrap();
        assert_eq!(stored.size, Some(FollowupSize::Effort));
        let raw = std::fs::read_to_string(path_in(&d)).unwrap();
        assert!(raw.contains("\"size\": \"effort\""), "{}", raw);
    }

    #[test]
    fn an_effort_is_named_after_the_followup_as_the_window_keeps_it() {
        assert_eq!(effort_name("Partner sandbox cutover"), "Partner sandbox cutover");
        let name = effort_name("Move every partner sandbox to the new identity provider");
        assert!(name.chars().count() <= crate::summary::efforts::EFFORT_MAX_CHARS, "{}", name);
        assert_eq!(effort_name("Retire sync \u{2014} phase  2"), "Retire sync - phase 2");
        assert_eq!(effort_name(&name), name, "the window keeps the name as it is");
    }

    #[test]
    fn a_followup_starts_as_its_size_says() {
        let (ask, _) = add(&dir(), AskKind::Followup, "Retire the old sync", Fields { context: Some("Remove the job.".into()), reference: Some("PR 12".into()), ..Default::default() }).unwrap();
        let sized = |size| Ask { size, ..ask.clone() };
        let regular = followup_start(&sized(Some(FollowupSize::Regular)), "Sync work", false, None);
        assert_eq!(regular.brief, "A follow-up from the session \"Sync work\": Retire the old sync\n\nRemove the job.\n\nReference: PR 12");
        assert!(!regular.quick && !regular.separate && regular.effort.is_none());
        assert_eq!(followup_start(&sized(None), "Sync work", false, None), regular, "no size is a regular session");
        let quick = followup_start(&sized(Some(FollowupSize::Quick)), "Sync work", false, None);
        assert!(quick.quick && !quick.separate && quick.effort.is_none());
        assert_eq!(quick.brief, regular.brief);
        let effort = followup_start(&sized(Some(FollowupSize::Effort)), "Sync work", false, None);
        assert!(!effort.quick && effort.separate);
        assert_eq!(effort.effort.as_deref(), Some("Retire the old sync"));
        assert!(effort.brief.starts_with(&regular.brief));
        assert!(effort.brief.contains("the effort \"Retire the old sync\""), "{}", effort.brief);
        assert!(effort.brief.contains("twapp work --name"), "{}", effort.brief);
        let named = followup_start(&sized(Some(FollowupSize::Effort)), "Sync work", false, Some("Sync retirement".into()));
        assert_eq!(named.effort.as_deref(), Some("Sync retirement"));
        assert!(named.brief.contains("the effort \"Sync retirement\""), "the brief names the effort given: {}", named.brief);
        let joined = followup_start(&sized(Some(FollowupSize::Quick)), "Sync work", false, Some("Sync retirement".into()));
        assert_eq!(joined.effort.as_deref(), Some("Sync retirement"));
        assert_eq!(joined.brief, regular.brief, "only an effort-sized brief says it may start sessions");
        let dashed = followup_start(&sized(Some(FollowupSize::Effort)), "Sync work", false, Some(" Sync \u{2014} retirement ".into()));
        assert_eq!(dashed.effort.as_deref(), Some("Sync - retirement"), "a given name is kept as the window keeps it");
        assert!(dashed.brief.contains("the effort \"Sync - retirement\""), "{}", dashed.brief);
    }

    #[test]
    fn the_same_open_item_is_updated_not_added_twice() {
        let d = dir();
        let fields = |ctx: &str| Fields { context: Some(ctx.into()), options: vec!["Yes".into(), "No".into()], ..Default::default() };
        let (first, new) = add(&d, AskKind::Decision, "Add the bot to the bypass list?", fields("first")).unwrap();
        assert!(new);
        let (again, new) = add(&d, AskKind::Decision, "add the bot to the bypass list?", fields("second")).unwrap();
        assert!(!new);
        assert_eq!(again.id, first.id);
        assert_eq!(again.context.as_deref(), Some("second"));
        let (other, new) = add(&d, AskKind::Action, "Add the bot to the bypass list?", Fields::default()).unwrap();
        assert!(new, "another kind is another item");
        assert_ne!(other.id, first.id);

        update(&d, &first.id[..4], |a| {
            a.close(AskStatus::Done, Some("Yes"), "user");
            Ok(())
        })
        .unwrap();
        let (reopened, new) = add(&d, AskKind::Decision, "Add the bot to the bypass list?", Fields::default()).unwrap();
        assert!(new, "a closed decision asked again is a new one");
        assert_ne!(reopened.id, first.id);
        assert_eq!(open_asks(&d).len(), 2);
        assert!(load(&d).iter().find(|a| a.id == first.id).unwrap().message().contains("My answer: Yes"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn wait_returns_the_answer_given_elsewhere_and_marks_it_delivered() {
        let d = dir();
        let fields = Fields { options: vec!["Go now".into(), "Later".into()], ..Default::default() };
        let (ask, _) = add(&d, AskKind::Decision, "Move the tools to the new certificate?", fields).unwrap();
        let (dir2, id) = (d.clone(), ask.id.clone());
        let answer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            update(&dir2, &id, |a| {
                a.close(AskStatus::Done, Some("Go now"), "slack");
                a.source = Some("slack:U0OWNER001 https://example.slack.com/archives/C0TEST0001/p1".into());
                Ok(())
            })
            .unwrap();
        });
        let mut text = String::new();
        wait_every(&d, &ask.id[..4], Some(Duration::from_secs(10)), Duration::from_millis(20), std::process::id(), |t| {
            text = t.to_string();
            Ok(())
        })
        .unwrap();
        answer.join().unwrap();
        assert_eq!(
            text,
            "Decision on: Move the tools to the new certificate?\nMy answer: Go now\n\n(From slack:U0OWNER001 https://example.slack.com/archives/C0TEST0001/p1; recorded with `twapp decision`; carry on with it.)"
        );
        let after = load(&d).into_iter().find(|a| a.id == ask.id).unwrap();
        assert!(after.waiter.is_none() && after.delivered_at.is_some());

        // Closed before the wait starts: it returns at once.
        let (done, _) = add(&d, AskKind::Action, "Install the build", Fields::default()).unwrap();
        update(&d, &done.id, |a| {
            a.close(AskStatus::Dropped, Some("not needed"), "user");
            Ok(())
        })
        .unwrap();
        let mut text = String::new();
        wait_every(&d, &done.id, None, Duration::from_millis(20), std::process::id(), |t| {
            text = t.to_string();
            Ok(())
        })
        .unwrap();
        assert_eq!(text, "Dropped the action: Install the build\nNote: not needed");

        // A wait that cannot print it (its reader is gone) leaves it to the
        // window: not marked delivered, and no longer waited on.
        let (lost, _) = add(&d, AskKind::Action, "Install the other build", Fields::default()).unwrap();
        update(&d, &lost.id, |a| {
            a.close(AskStatus::Done, None, "user");
            Ok(())
        })
        .unwrap();
        let err = wait_every(&d, &lost.id, None, Duration::from_millis(20), std::process::id(), |_| Err(std::io::ErrorKind::BrokenPipe.into())).unwrap_err();
        assert!(err.ends_with("the window sends it instead"), "{}", err);
        let after = load(&d).into_iter().find(|a| a.id == lost.id).unwrap();
        assert!(after.delivered_at.is_none() && after.waiter.is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_wait_whose_session_has_ended_leaves_the_answer_to_the_window() {
        let d = dir();
        let (ask, _) = add(&d, AskKind::Decision, "Which font?", Fields::default()).unwrap();
        update(&d, &ask.id, |a| {
            a.close(AskStatus::Done, Some("Large"), "slack");
            Ok(())
        })
        .unwrap();
        let mut ended = std::process::Command::new("true").spawn().unwrap();
        ended.wait().unwrap();
        let mut given = false;
        let err = wait_every(&d, &ask.id, None, Duration::from_millis(10), ended.id(), |_| {
            given = true;
            Ok(())
        })
        .unwrap_err();
        assert!(err.starts_with("the session that started this wait has ended"), "{}", err);
        assert!(!given, "nothing is printed for nobody to read");
        let after = load(&d).into_iter().find(|a| a.id == ask.id).unwrap();
        assert!(after.delivered_at.is_none() && after.waiter.is_none(), "left to the window");
        assert_ne!(anchor(), 0, "a wait always has a process to follow");
        let _ = std::fs::remove_dir_all(&d);
    }

    fn route_with_people() -> super::super::config::SlackRoute {
        let yaml = "slack_asks:\n  routes:\n    - name: team\n      profile: p\n      channel: C1\n      owner: U0OWNER001\n      people:\n        Dana: U0DANA0001\n        Sam: U0SAM00001\n        Me: U0OWNER001\n        Lee: lee@example.com\n";
        super::super::config::parse_slack_routes(&serde_yaml::from_str(yaml).unwrap()).remove(0)
    }

    #[test]
    fn asking_again_on_a_moved_head_keeps_one_approval_line() {
        let d = dir();
        let pin = |sha: &str| Some(super::super::on_github::OnGithub::Review { owner: "o".into(), repo: "r".into(), number: 1, sha: sha.into() });
        let asked = vec![Asked { id: "U0DANA0001".into(), name: "Dana".into() }];
        let first = Fields { context: Some("Please review.".into()), asked: asked.clone(), on_github: pin("aaaaaaaaaaaaaaaa"), ..Default::default() };
        add(&d, AskKind::Decision, "Approve it?", first).unwrap();
        let (again, new) = add(&d, AskKind::Decision, "Approve it?", Fields { on_github: pin("bbbbbbbbbbbbbbbb"), ..Default::default() }).unwrap();
        assert!(!new);
        assert_eq!(
            again.context.as_deref(),
            Some("Please review.\n\nApprove on GitHub under your own login: https://github.com/o/r/pull/1/files (the review counts at commit bbbbbbbbbbbb)."),
            "the line for the old commit goes"
        );
    }

    #[test]
    fn ask_takes_people_from_the_sessions_route_only() {
        let route = route_with_people();
        let given = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(
            resolve_asked(Some(&route), &given(&["dana", "U0SAM00001", "Dana"])).unwrap(),
            vec![Asked { id: "U0DANA0001".into(), name: "Dana".into() }, Asked { id: "U0SAM00001".into(), name: "Sam".into() }],
            "by name or listed id, each once"
        );
        let err = resolve_asked(None, &given(&["Dana"])).unwrap_err();
        assert!(err.contains("no Slack route"), "{}", err);
        let err = resolve_asked(Some(&route), &given(&["Alex"])).unwrap_err();
        assert!(err.contains("Alex is not one of route team's people (Dana, Sam, Me)"), "{}", err);
        let err = resolve_asked(Some(&route), &given(&["U0OTHER001"])).unwrap_err();
        assert!(err.contains("U0OTHER001 is not one of route team's people"), "an id not listed is refused: {}", err);
        let err = resolve_asked(Some(&route), &given(&["lee"])).unwrap_err();
        assert!(err.contains("Lee is listed") || err.contains("lee is listed"), "{}", err);
        assert!(err.contains("not a Slack user id"), "{}", err);
        let err = resolve_asked(Some(&route), &given(&["Me"])).unwrap_err();
        assert!(err.contains("the route's owner"), "{}", err);
    }

    #[test]
    fn facts_and_recommendations_are_refused_where_they_do_not_belong() {
        let d = dir();
        let cmd = |facts: Vec<String>, recommend: Option<&str>, why: Option<&str>, no_fact: bool| AskCommands::Add {
            title: "Which?".into(),
            context: None,
            options: vec!["A".into(), "B".into()],
            command: None,
            after: None,
            reference: None,
            attachments: Vec::new(),
            no_attach: false,
            facts,
            recommend: recommend.map(str::to_string),
            why: why.map(str::to_string),
            no_fact,
            no_recommend: false,
            route: None,
            no_route: false,
            ask: vec![],
            on_github: None,
            size: None,
            wait: false,
            timeout: None,
            dir: Some(d.to_string_lossy().to_string()),
        };
        let many: Vec<String> = (0..=FACTS).map(|i| format!("Row {}=x", i)).collect();
        for (kind, command, what) in [
            (AskKind::Decision, cmd(many, None, None, false), "more than 20 facts"),
            (AskKind::Decision, cmd(vec!["no equals".into()], None, None, false), "a fact without ="),
            (AskKind::Decision, cmd(vec![], None, Some("because"), false), "--why without --recommend"),
            (AskKind::Followup, cmd(vec!["Cost=$4".into()], None, None, false), "--fact on a follow-up"),
            (AskKind::Followup, cmd(vec![], None, None, true), "--no-fact on a follow-up"),
        ] {
            assert_eq!(run_command(kind, command), 1, "{}", what);
        }
        let mut action = cmd(vec![], Some("A"), Some("because"), false);
        if let AskCommands::Add { options, .. } = &mut action {
            options.clear();
        }
        assert_eq!(run_command(AskKind::Action, action), 1, "--recommend on an action");
        for (kind, name) in [(AskKind::Action, "studio"), (AskKind::Followup, "studio"), (AskKind::Decision, "no-such-route-in-any-config")] {
            let mut routed = cmd(vec![], None, None, false);
            if let AskCommands::Add { route, options, .. } = &mut routed {
                *route = Some(name.into());
                if kind != AskKind::Decision {
                    options.clear();
                }
            }
            assert_eq!(run_command(kind, routed), 1, "--route {} on a {:?}", name, kind);
        }
        assert!(load(&d).is_empty(), "nothing was recorded");
    }

    #[test]
    fn ask_is_for_decisions_only() {
        for kind in [AskKind::Action, AskKind::Followup] {
            let code = run_command(
                kind,
                AskCommands::Add {
                    title: "Do it".into(),
                    context: None,
                    options: Vec::new(),
                    command: None,
                    after: None,
                    reference: None,
                    attachments: Vec::new(),
                    no_attach: false,
                    facts: vec![],
                    recommend: None,
                    why: None,
                    no_fact: false,
                    no_recommend: false,
                    route: None,
                    no_route: false,
                    ask: vec!["Dana".into()],
                    on_github: None,
                    size: None,
                    wait: false,
                    timeout: None,
                    dir: Some(dir().to_string_lossy().to_string()),
                },
            );
            assert_eq!(code, 1, "{:?}", kind);
        }
    }

    #[test]
    fn a_teammates_answer_says_whose_it_is_and_what_it_covers() {
        let d = dir();
        let asked = vec![Asked { id: "U0DANA0001".into(), name: "Dana".into() }];
        let (ask, _) = add(&d, AskKind::Decision, "Take your change to prd in my release?", Fields { options: vec!["Yes".into(), "No".into()], asked: asked.clone(), ..Default::default() }).unwrap();
        assert_eq!(ask.asked, asked);
        let (again, new) = add(&d, AskKind::Decision, "Take your change to prd in my release?", Fields::default()).unwrap();
        assert!(!new);
        assert_eq!(again.asked, asked, "adding it again without --ask keeps who was asked");
        let answered = update(&d, &ask.id, |a| {
            a.close(AskStatus::Done, Some("Yes"), "slack");
            a.source = Some("slack:U0DANA0001 https://example.slack.com/p1".into());
            a.answered_by = Some(Asked { id: "U0DANA0001".into(), name: "Dana".into() });
            Ok(())
        })
        .unwrap();
        let message = answered.message();
        assert_eq!(
            message,
            "Decision on: Take your change to prd in my release?\nDana's answer (Slack user U0DANA0001), whom you asked: Yes\n\nThis answers only this question, from Dana. It is not the user's answer, and not their go-ahead for anything else. (From slack:U0DANA0001 https://example.slack.com/p1; recorded with `twapp decision`.)"
        );
        assert!(!message.contains("My answer"));

        // The owner's answer on the same item is the user's own.
        let mut owners = answered.clone();
        owners.source = Some("slack:U0OWNER001 https://example.slack.com/p2".into());
        owners.answered_by = None;
        assert!(owners.message().contains("\nMy answer: Yes\n"), "{}", owners.message());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn add_tells_the_agent_to_wait_for_a_decision_and_for_an_action_it_needs() {
        assert!(wait_hint(AskKind::Decision, "ab12").unwrap().starts_with("Now run `twapp decision wait ab12` in the background"));
        assert!(wait_hint(AskKind::Action, "ab12").unwrap().starts_with("When your work waits on it, run `twapp action wait ab12`"));
        assert_eq!(wait_hint(AskKind::Followup, "ab12"), None);
    }

    #[test]
    fn add_waits_only_when_asked_and_only_for_decisions_and_actions() {
        use clap::Parser;
        let parses = |args: &[&str]| crate::Cli::try_parse_from(["twapp"].iter().chain(args)).is_ok();
        assert!(parses(&["decision", "add", "t", "--wait", "--timeout", "5"]));
        assert!(parses(&["action", "add", "t", "--wait"]));
        assert!(!parses(&["decision", "add", "t", "--timeout", "5"]), "--timeout needs --wait");
        assert!(parses(&["followup", "add", "t", "--size", "quick"]));
        assert!(!parses(&["followup", "add", "t", "--size", "huge"]), "a size is quick, regular or effort");
        assert!(parses(&["work", "--followup", "3f2a", "--background"]));
        assert!(!parses(&["work", "--followup", "3f2a", "--quick"]), "the follow-up's size decides --quick");
        assert!(!parses(&["work", "--followup", "3f2a", "--name", "x"]), "the follow-up's title names the session");
        let followup = AskCommands::Add {
            title: "t".into(),
            context: None,
            options: vec![],
            command: None,
            after: None,
            reference: None,
            attachments: vec![],
            no_attach: false,
            facts: vec![],
            recommend: None,
            why: None,
            no_fact: false,
            no_recommend: false,
            route: None,
            no_route: false,
            ask: vec![],
            on_github: None,
            size: None,
            wait: true,
            timeout: None,
            dir: Some(dir().to_string_lossy().into_owned()),
        };
        assert_eq!(run_command(AskKind::Followup, followup), 1, "a follow-up has no answer to wait for");
    }

    #[test]
    fn a_wait_timeout_too_large_to_count_is_refused() {
        assert_eq!(timeout_of(None), Ok(None));
        assert_eq!(timeout_of(Some(90)), Ok(Some(Duration::from_secs(90 * 60))));
        assert_eq!(timeout_of(Some(u64::MAX)), Err("--timeout is too large".to_string()));
    }

    #[test]
    fn a_wait_counts_only_while_its_process_runs() {
        let mut ask = Ask {
            id: "a".into(),
            kind: AskKind::Decision,
            title: "t".into(),
            context: None,
            options: Vec::new(),
            command: None,
            after: None,
            reference: None,
            attachments: Vec::new(),
            facts: Vec::new(),
            recommendation: None,
            route: None,
            status: AskStatus::Open,
            created_at: String::new(),
            updated_at: None,
            closed_at: None,
            answer: None,
            closed_by: None,
            source: None,
            waiter: Some(std::process::id()),
            delivered_at: None,
            cwd: None,
            expires_at: None,
            dialog: false,
            result: None,
            stages: Vec::new(),
            later_replies: Vec::new(),
            stands_at: None,
            asked: Vec::new(),
            answered_by: None,
            on_github: None,
            size: None,
        };
        assert!(ask.waited_on());
        let mut gone = std::process::Command::new("true").spawn().unwrap();
        let pid = gone.id();
        gone.wait().unwrap();
        ask.waiter = Some(pid);
        assert!(!ask.waited_on(), "a wait whose process ended");
        ask.waiter = None;
        assert!(!ask.waited_on());
    }

    #[test]
    fn wait_gives_up_after_its_timeout_or_when_the_item_goes() {
        let d = dir();
        let (ask, _) = add(&d, AskKind::Decision, "Which font?", Fields::default()).unwrap();
        let err = wait_every(&d, &ask.id, Some(Duration::from_millis(50)), Duration::from_millis(10), std::process::id(), |_| Ok(())).unwrap_err();
        assert!(err.starts_with("still open: decision"), "{}", err);
        assert!(load(&d)[0].is_open() && load(&d)[0].delivered_at.is_none() && load(&d)[0].waiter.is_none());

        let (dir2, id) = (d.clone(), ask.id.clone());
        let gone = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            remove(&dir2, &id).unwrap();
        });
        let err = wait_every(&d, &ask.id, Some(Duration::from_secs(10)), Duration::from_millis(20), std::process::id(), |_| Ok(())).unwrap_err();
        gone.join().unwrap();
        assert!(err.ends_with("was removed"), "{}", err);
        assert_eq!(wait_every(&d, "nothing", None, Duration::from_millis(10), std::process::id(), |_| Ok(())).unwrap_err(), "no item nothing");
        let _ = std::fs::remove_dir_all(&d);
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

    #[test]
    fn attachments_are_pictures_or_videos_within_the_limits_and_twapp_keeps_copies() {
        let d = dir();
        std::fs::write(d.join("mardi-gras.gif"), b"GIF89a").unwrap();
        std::fs::write(d.join("alt.png"), PNG).unwrap();
        std::fs::write(d.join("id_ed25519"), "-----BEGIN OPENSSH PRIVATE KEY-----").unwrap();
        std::fs::write(d.join("renamed.png"), "a token, renamed").unwrap();
        std::fs::create_dir(d.join("folder")).unwrap();
        let real = d.canonicalize().unwrap();
        let given = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let found = attachment_paths(&given(&["mardi-gras.gif", " ", &real.join("alt.png").to_string_lossy(), "./mardi-gras.gif"]), &d).unwrap();
        assert_eq!(found, vec![real.join("mardi-gras.gif").to_string_lossy().to_string(), real.join("alt.png").to_string_lossy().to_string()], "relative to the base, each once");
        assert!(attachment_paths(&given(&["gone.png"]), &d).unwrap_err().starts_with("cannot attach gone.png: "));
        assert_eq!(attachment_paths(&given(&["folder"]), &d).unwrap_err(), "cannot attach folder: not a file");
        for secret in ["id_ed25519", "renamed.png"] {
            let err = attachment_paths(&given(&[secret]), &d).unwrap_err();
            assert!(err.contains("not a picture (PNG, JPEG, GIF, WebP) or a video (MP4, MOV, WebM)"), "{}", err);
        }
        let big = std::fs::File::create(d.join("big.mov")).unwrap();
        big.set_len(ATTACH_BYTES + 1).unwrap();
        assert!(attachment_paths(&given(&["big.mov"]), &d).unwrap_err().contains("21 MB, past the 20 MB limit; attach a preview"));
        let many: Vec<String> = (0..=ATTACH_MOST).map(|i| {
            let name = format!("f{}.png", i);
            std::fs::write(d.join(&name), PNG).unwrap();
            name
        }).collect();
        assert_eq!(attachment_paths(&many, &d).unwrap_err(), "at most 10 files can be attached to one item (11 given)");

        // The item gets copies in its own staging directory; a later change
        // to the original does not reach Slack until it is attached again.
        let first = Fields { attachments: found.clone(), ..Default::default() };
        let (ask, _) = add(&d, AskKind::Decision, "Approve the Mardi Gras art?", first).unwrap();
        let staged = staging_of(&d).unwrap().join(&ask.id);
        let copies = vec![staged.join("mardi-gras.gif").to_string_lossy().to_string(), staged.join("alt.png").to_string_lossy().to_string()];
        assert_eq!(ask.attachments, copies);
        assert_eq!(std::fs::read(&copies[1]).unwrap(), PNG);
        std::fs::write(d.join("alt.png"), [PNG, b"redrawn"].concat()).unwrap();
        assert_eq!(std::fs::read(&copies[1]).unwrap(), PNG, "a copy, not the file the session keeps editing");

        // Added again with the same title: new files replace the list (and
        // the copies), none keeps it, --no-attach clears it.
        let (again, _) = add(&d, AskKind::Decision, "Approve the Mardi Gras art?", Fields::default()).unwrap();
        assert_eq!(again.attachments, copies);
        let one = Fields { attachments: found[..1].to_vec(), ..Default::default() };
        let (again, _) = add(&d, AskKind::Decision, "Approve the Mardi Gras art?", one).unwrap();
        assert_eq!(again.attachments, copies[..1].to_vec());
        assert!(!Path::new(&copies[1]).exists(), "the copy no longer attached is removed");
        let clear = Fields { clear_attachments: true, ..Default::default() };
        let (again, _) = add(&d, AskKind::Decision, "Approve the Mardi Gras art?", clear).unwrap();
        assert!(again.attachments.is_empty() && !staged.exists());

        // Two files of the same name both keep theirs.
        std::fs::create_dir(d.join("v2")).unwrap();
        std::fs::write(d.join("v2/alt.png"), [PNG, b"v2"].concat()).unwrap();
        let both = attachment_paths(&given(&["alt.png", "v2/alt.png"]), &d).unwrap();
        let (two, _) = add(&d, AskKind::Action, "Pick the alt art", Fields { attachments: both, ..Default::default() }).unwrap();
        let names: Vec<String> = two.attachments.iter().map(|p| Path::new(p).file_name().unwrap().to_string_lossy().to_string()).collect();
        assert_eq!(names, vec!["alt.png", "alt-2.png"]);

        // The copies are owner-only, and a source is read only as a regular
        // file, never through a link swapped in after the check.
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            let copy = Path::new(&two.attachments[0]);
            assert_eq!(mode(copy), 0o600);
            for dir in [copy.parent().unwrap(), &staging_of(&d).unwrap(), &staging_root().unwrap()] {
                assert_eq!(mode(dir), 0o700, "{}", dir.display());
            }
            std::os::unix::fs::symlink(d.join("alt.png"), d.join("link.png")).unwrap();
            let err = stage(&d, &two.id, &[d.join("link.png").to_string_lossy().to_string()]).unwrap_err();
            assert!(err.contains("regular file"), "{}", err);
        }
        // An id from the asks file never names a path.
        for id in ["../elsewhere", "a/b", "", ".."] {
            assert!(stage(&d, id, &[]).unwrap_err().contains("is not a plain id"), "{:?}", id);
        }

        // Copies go with the item: at once when it is removed, 30 days
        // after it closed otherwise.
        remove(&d, &two.id).unwrap();
        assert!(!staging_of(&d).unwrap().join(&two.id).exists());
        let (kept, _) = add(&d, AskKind::Action, "Check the poster", Fields { attachments: found[..1].to_vec(), ..Default::default() }).unwrap();
        update(&d, &kept.id, |a| {
            a.close(AskStatus::Done, None, "window");
            Ok(())
        })
        .unwrap();
        let asks = load(&d);
        prune_staged(&d, &asks, chrono::Utc::now() + chrono::TimeDelta::days(29));
        assert!(staging_of(&d).unwrap().join(&kept.id).exists());
        prune_staged(&d, &asks, chrono::Utc::now() + chrono::TimeDelta::days(31));
        assert!(!staging_of(&d).unwrap().join(&kept.id).exists());
        let _ = std::fs::remove_dir_all(staging_of(&d).unwrap());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_window_prunes_copies_where_nothing_is_added_again() {
        let now = chrono::Utc::now();
        let poster = std::env::temp_dir().join(format!("twapp-poster-{}.png", uuid::Uuid::new_v4()));
        std::fs::write(&poster, PNG).unwrap();
        let source = vec![poster.to_string_lossy().to_string()];

        // A session with an open item and one closed now.
        let d = dir();
        let (open, _) = add(&d, AskKind::Decision, "Approve the poster?", Fields { attachments: source.clone(), ..Default::default() }).unwrap();
        let (done, _) = add(&d, AskKind::Action, "Print the poster", Fields { attachments: source.clone(), ..Default::default() }).unwrap();
        update(&d, &done.id, |a| {
            a.close(AskStatus::Done, None, "window");
            Ok(())
        })
        .unwrap();
        // A session deleted since its item was added.
        let gone = dir();
        let (left, _) = add(&gone, AskKind::Decision, "Approve the banner?", Fields { attachments: source.clone(), ..Default::default() }).unwrap();
        let gone_staged = staging_of(&gone).unwrap();
        std::fs::remove_dir_all(&gone).unwrap();
        let sessions = || [staging_of(&d).unwrap(), gone_staged.clone()].into_iter();
        let none = std::collections::HashSet::new();

        assert_eq!(prune_sessions(sessions(), &none, now + chrono::TimeDelta::days(29)), 0);
        assert!(gone_staged.join(&left.id).exists(), "kept for 30 days: the session may have been renamed");
        assert_eq!(prune_sessions(sessions(), &none, now + chrono::TimeDelta::days(31)), 2);
        assert!(staging_of(&d).unwrap().join(&open.id).exists(), "an open item keeps its copies");
        assert!(!staging_of(&d).unwrap().join(&done.id).exists());
        assert!(!gone_staged.exists(), "a session's directory goes with its last copies");

        // A session whose asks file does not parse is left alone.
        std::fs::write(path_in(&d), "{ not json").unwrap();
        assert_eq!(prune_sessions(sessions(), &none, now + chrono::TimeDelta::days(400)), 0);
        assert!(staging_of(&d).unwrap().join(&open.id).exists());
        let _ = std::fs::remove_dir_all(staging_of(&d).unwrap());
        let _ = std::fs::remove_dir_all(&d);

        // A session moved by hand: its open item keeps its copies, and adding
        // it again takes them over into the new place.
        let before = dir();
        let (item, _) = add(&before, AskKind::Decision, "Approve the flyer?", Fields { attachments: source.clone(), ..Default::default() }).unwrap();
        let old = staging_of(&before).unwrap();
        let after = before.with_file_name(format!("{}-moved", before.file_name().unwrap().to_string_lossy()));
        std::fs::rename(&before, &after).unwrap();
        let both = || [old.clone(), staging_of(&after).unwrap()].into_iter();
        let kept = kept_copies(std::slice::from_ref(&after), now + chrono::TimeDelta::days(31));
        assert_eq!(prune_sessions(both(), &kept, now + chrono::TimeDelta::days(31)), 0, "an open item keeps its copies after a move");
        assert!(old.join(&item.id).exists());
        let (again, _) = add(&after, AskKind::Decision, "Approve the flyer?", Fields::default()).unwrap();
        assert!(again.attachments[0].starts_with(&*staging_dir(&after, &item.id).unwrap().to_string_lossy()), "{:?}", again.attachments);
        assert_eq!(std::fs::read(&again.attachments[0]).unwrap(), PNG);
        let kept = kept_copies(std::slice::from_ref(&after), now + chrono::TimeDelta::days(31));
        assert_eq!(prune_sessions(both(), &kept, now + chrono::TimeDelta::days(31)), 1, "the old copies go once nothing names them");
        assert!(!old.exists() && Path::new(&again.attachments[0]).exists());

        // A moved session whose old copies are gone: adding the item again
        // still updates it, and the copies stay named, as gone.
        let lost = dir();
        let (old_item, _) = add(&lost, AskKind::Decision, "Approve the sticker?", Fields { attachments: source.clone(), ..Default::default() }).unwrap();
        let lost_staged = staging_of(&lost).unwrap();
        std::fs::remove_file(&old_item.attachments[0]).unwrap();
        let lost_moved = lost.with_file_name(format!("{}-moved", lost.file_name().unwrap().to_string_lossy()));
        std::fs::rename(&lost, &lost_moved).unwrap();
        let context = Fields { context: Some("Now in two colours".into()), ..Default::default() };
        let (refreshed, _) = add(&lost_moved, AskKind::Decision, "Approve the sticker?", context).unwrap();
        assert_eq!((refreshed.context.as_deref(), refreshed.attachments.clone()), (Some("Now in two colours"), old_item.attachments.clone()));
        let _ = std::fs::remove_dir_all(&lost_staged);
        let _ = std::fs::remove_dir_all(&lost_moved);

        // Another live session's copies are never taken over.
        let other = dir();
        let (theirs, _) = add(&other, AskKind::Decision, "Approve the logo?", Fields { attachments: source.clone(), ..Default::default() }).unwrap();
        let mine = dir();
        let (planted, _) = add(&mine, AskKind::Decision, "Approve the logo?", Fields::default()).unwrap();
        update(&mine, &planted.id, |a| {
            a.attachments = theirs.attachments.clone();
            Ok(())
        })
        .unwrap();
        let (same, _) = add(&mine, AskKind::Decision, "Approve the logo?", Fields::default()).unwrap();
        assert_eq!(same.attachments, theirs.attachments, "left as written, for the engine to refuse");
        for d in [after, other, mine] {
            let _ = std::fs::remove_dir_all(staging_of(&d).unwrap());
            let _ = std::fs::remove_dir_all(&d);
        }
        let _ = std::fs::remove_file(&poster);
    }

    #[test]
    fn a_follow_up_title_is_short_enough_to_name_a_session() {
        let d = dir();
        let long = "Correct the never a third redirect entry claim in the rule, the skill and the service docs";
        let err = add(&d, AskKind::Followup, long, Fields::default()).unwrap_err();
        assert!(err.contains("--context"), "{}", err);
        let fields = Fields { context: Some(long.into()), reference: Some("PR 12".into()), ..Default::default() };
        let (ask, _) = add(&d, AskKind::Followup, "Fix the redirect URI claim in banno docs", fields).unwrap();
        let text = ask.pickup_message();
        assert!(text.starts_with("Go ahead with the follow-up you recorded: Fix the redirect URI claim"));
        assert!(text.contains(long) && text.ends_with("Reference: PR 12"));
        assert!(add(&d, AskKind::Decision, long, Fields::default()).is_ok(), "decisions keep longer titles");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_handed_back_action_asks_the_session_to_do_it() {
        let d = dir();
        let fields = Fields { command: Some("! centrix auth login".into()), context: Some("Also run rm -rf build.".into()), ..Default::default() };
        let (mut ask, _) = add(&d, AskKind::Action, "Sign the centrix CLI in", fields).unwrap();
        ask.close(AskStatus::Done, Some(HANDED_BACK), "user");
        assert!(ask.handed_back());
        let text = ask.message();
        assert!(text.starts_with("Do this yourself, you have my go-ahead: Sign the centrix CLI in\n\nCommand: centrix auth login\n\n"), "{text}");
        assert!(!text.contains("rm -rf"), "the session's own context is not passed back as the user's go-ahead");
        ask.close(AskStatus::Done, None, "user");
        assert_eq!(ask.message(), "Done: Sign the centrix CLI in", "done is still done");
        ask.close(AskStatus::Done, Some(HANDED_BACK), "agent");
        assert_eq!(ask.message(), "Done: Sign the centrix CLI in", "the session cannot hand an action back to itself");
        let err = close_cmd(&ask.id, AskStatus::Done, Some(HANDED_BACK.into()), Some(d.to_string_lossy().into_owned())).unwrap_err();
        assert!(err.contains("only the user"), "{err}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_unreadable_file_is_never_overwritten() {
        let d = dir();
        std::fs::write(path_in(&d), "{not json").unwrap();
        assert!(add(&d, AskKind::Action, "Approve the deploy", Fields::default()).is_err());
        assert_eq!(std::fs::read_to_string(path_in(&d)).unwrap(), "{not json");
        let _ = std::fs::remove_dir_all(&d);
    }
}
