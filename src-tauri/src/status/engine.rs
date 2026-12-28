//! Combines the per-harness signals into one state per session.

use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use serde::{Deserialize, Serialize};

use super::claude::{self, ClaudeStatusFile, TranscriptTail};
use super::codex::{self, RolloutLocator, RolloutTail};
use super::feeds::{FeedsReader, Lookup};
use super::osc::{OscEvent, OscScanner};
use super::program::ProgramStatus;
use super::proctree::ProcTable;
use super::runs::{Liveness, Run, RunsReader};
use super::StatusRoots;
use crate::cli::session::AgentProvider;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Starting,
    Working,
    NeedsApproval,
    YourTurn,
    Errored,
    Shell,
    Exited,
    Suspended,
}

impl State {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Working => "working",
            Self::NeedsApproval => "needs_approval",
            Self::YourTurn => "your_turn",
            Self::Errored => "errored",
            Self::Shell => "shell",
            Self::Exited => "exited",
            Self::Suspended => "suspended",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionStatus {
    pub state: State,
    /// When the session entered `state` (RFC 3339).
    pub since: String,
    /// Why the session is in this state: the dialog it waits on, the error,
    /// or the notification the harness sent.
    pub detail: Option<String>,
    /// The harness's own title for the session.
    pub title: Option<String>,
    pub last_message: Option<String>,
    pub transcript_path: Option<String>,
    pub transcript_len: u64,
    pub harness_pid: Option<u32>,
    /// What each subagent still at work was started for (Claude forks and
    /// background agents).
    #[serde(default)]
    pub background_agents: Vec<String>,
    /// The commands the agent runs or ran lately (Claude's Bash calls and
    /// monitors), with what the programs they ran report in the session's
    /// status feeds, and the feed runs no command is known to have started;
    /// running ones first.
    #[serde(default)]
    pub runs: Vec<Run>,
}

impl SessionStatus {
    /// A status in `state` that began now.
    pub fn in_state_now(state: State) -> Self {
        Self::in_state(state, SystemTime::now())
    }

    fn in_state(state: State, at: SystemTime) -> Self {
        Self {
            state,
            since: rfc3339(at),
            detail: None,
            title: None,
            last_message: None,
            transcript_path: None,
            transcript_len: 0,
            harness_pid: None,
            background_agents: Vec::new(),
            runs: Vec::new(),
        }
    }

    pub fn suspended() -> Self {
        Self::in_state(State::Suspended, SystemTime::now())
    }

    pub fn starting() -> Self {
        Self::in_state(State::Starting, SystemTime::now())
    }
}

fn rfc3339(at: SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(at).to_rfc3339()
}

/// What the hub knows about a hosted session when it polls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionProbe {
    pub key: String,
    pub provider: AgentProvider,
    pub cwd: String,
    /// The login shell the PTY runs; the harness is below it.
    pub shell_pid: Option<u32>,
    pub provider_session_id: Option<String>,
    pub pty_alive: bool,
    /// Milliseconds since the PTY last produced output.
    pub idle_ms: u64,
}

/// Machine-wide inputs gathered once per poll tick and shared by every
/// session's tracker.
pub struct PollContext {
    pub procs: ProcTable,
    pub claude_files: Vec<ClaudeStatusFile>,
    pub now: SystemTime,
    pub roots: StatusRoots,
    /// Whether a process with this pid runs and started no later than the
    /// time given (`status_feed::alive`). The kernel's start time answers
    /// this rather than `procs`, which has none, since a pid is reused once
    /// its process exits.
    pub alive: fn(i64, chrono::DateTime<chrono::FixedOffset>) -> bool,
    /// The file a process has as standard output (`proctree::stdout_path`).
    pub stdout: fn(u32) -> Option<PathBuf>,
    /// A path as the kernel names it (`proctree::real_path`).
    pub real_path: fn(&Path) -> PathBuf,
    /// Reads a GitHub Actions run a command waits on (`gui::gh_runs::fetch`).
    pub gh_run: super::gh_runs::Fetch,
}

impl PollContext {
    pub fn gather(roots: &StatusRoots) -> Self {
        // Taken before the process table, so a program report made after
        // `now` is never judged by a table read before it reported.
        let now = SystemTime::now();
        Self {
            procs: ProcTable::snapshot(),
            claude_files: claude::read_status_files(&roots.claude_sessions),
            now,
            roots: roots.clone(),
            alive: status_feed::alive,
            stdout: super::proctree::stdout_path,
            real_path: super::proctree::real_path,
            gh_run: super::gh_runs::no_fetch,
        }
    }
}

/// The inputs `decide` works from, flattened so every state can be tested
/// from a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signals {
    pub provider: AgentProvider,
    pub pty_alive: bool,
    pub harness_alive: bool,
    /// The harness process has been seen at least once for this PTY.
    pub harness_seen: bool,
    /// Milliseconds since the tracker was created.
    pub age_ms: u64,
    pub idle_ms: u64,
    pub claude_status: Option<String>,
    pub claude_waiting_for: Option<String>,
    pub transcript_turn_complete: Option<bool>,
    pub transcript_error: Option<String>,
    pub transcript_interrupted: bool,
    pub rollout_in_turn: Option<bool>,
    pub rollout_aborted: bool,
    pub rollout_error: Option<String>,
    /// From the terminal title's spinner glyph; `None` before any title.
    pub title_busy: Option<bool>,
    /// A desktop notification the harness sent that has not been cleared.
    pub notify: Option<String>,
    /// Subagents still at work; a harness waiting on them is not waiting on
    /// the user.
    pub background_agents: usize,
    /// Commands and monitors the agent left running in the background.
    pub background_commands: usize,
    /// The harness's own OSC 7501 report that it waits on the user: its
    /// message, or what it waits for.
    pub program_blocked: Option<String>,
    /// The harness reports a working record over OSC 7501.
    pub program_working: bool,
}

impl Signals {
    pub fn new(provider: AgentProvider) -> Self {
        Self {
            provider,
            pty_alive: true,
            harness_alive: true,
            harness_seen: true,
            age_ms: 0,
            idle_ms: 0,
            claude_status: None,
            claude_waiting_for: None,
            transcript_turn_complete: None,
            transcript_error: None,
            transcript_interrupted: false,
            rollout_in_turn: None,
            rollout_aborted: false,
            rollout_error: None,
            title_busy: None,
            notify: None,
            background_agents: 0,
            background_commands: 0,
            program_blocked: None,
            program_working: false,
        }
    }
}

/// How long a new PTY may go without its harness appearing before the
/// session counts as a plain shell.
const STARTUP_GRACE_MS: u64 = 30_000;
/// Output this recent means the harness is drawing, when nothing better is
/// known.
const ACTIVE_OUTPUT_MS: u64 = 3_000;

pub fn decide(s: &Signals) -> (State, Option<String>) {
    if !s.pty_alive {
        return (State::Exited, None);
    }
    if !s.harness_alive {
        if s.harness_seen || s.age_ms >= STARTUP_GRACE_MS {
            return (State::Shell, None);
        }
        return (State::Starting, None);
    }
    match s.provider {
        AgentProvider::Claude => decide_claude(s),
        AgentProvider::Codex => decide_codex(s),
        AgentProvider::Antigravity => generic(s),
    }
}

/// The harness says over OSC 7501 that it waits on the user. A spinner in
/// the title means it moved on and the report is stale.
fn program_blocked(s: &Signals) -> Option<(State, Option<String>)> {
    let detail = s.program_blocked.as_ref()?;
    (s.title_busy != Some(true)).then(|| (State::NeedsApproval, Some(detail.clone())))
}

fn decide_claude(s: &Signals) -> (State, Option<String>) {
    if s.claude_status.as_deref() == Some("waiting") {
        return (
            State::NeedsApproval,
            Some(s.claude_waiting_for.clone().unwrap_or_else(|| "waiting".into())),
        );
    }
    // Ahead of the status file's busy and idle: Claude Code reports its
    // folder-trust prompt this way before it writes a status file at all.
    if let Some(blocked) = program_blocked(s) {
        return blocked;
    }
    match s.claude_status.as_deref() {
        // The turn ended and something it started still runs: the harness
        // goes on by itself when that ends, and takes a message until then.
        // `busy` covers its agents, `shell` its background commands.
        Some("busy" | "shell") if s.transcript_turn_complete == Some(true) && (s.background_agents > 0 || (s.claude_status.as_deref() == Some("shell") && s.background_commands > 0)) => {
            // As under `idle`: a turn that ended in an error waits on the user.
            if let Some(err) = &s.transcript_error {
                return (State::Errored, Some(err.clone()));
            }
            let detail = if s.background_agents > 0 { agents_detail(s.background_agents) } else { commands_detail(s.background_commands) };
            return (State::Working, Some(detail));
        }
        Some("busy") | Some("shell") => return (State::Working, None),
        Some("idle") => {
            if let Some(err) = &s.transcript_error {
                return (State::Errored, Some(err.clone()));
            }
            // The turn ended but agents it started are still working; the
            // harness resumes on its own when they report back.
            if s.background_agents > 0 {
                return (State::Working, Some(agents_detail(s.background_agents)));
            }
            return (State::YourTurn, interrupted(s.transcript_interrupted));
        }
        _ => {}
    }
    if s.transcript_turn_complete == Some(true) {
        if let Some(err) = &s.transcript_error {
            return (State::Errored, Some(err.clone()));
        }
    }
    if s.title_busy == Some(true) || s.program_working {
        return (State::Working, None);
    }
    if let Some(note) = &s.notify {
        return notification(note);
    }
    match s.transcript_turn_complete {
        Some(true) if s.background_agents > 0 => {
            (State::Working, Some(agents_detail(s.background_agents)))
        }
        Some(true) => (State::YourTurn, interrupted(s.transcript_interrupted)),
        Some(false) => (State::Working, None),
        None => generic(s),
    }
}

fn commands_detail(n: usize) -> String {
    if n == 1 {
        "1 background command running".to_string()
    } else {
        format!("{} background commands running", n)
    }
}

fn agents_detail(n: usize) -> String {
    if n == 1 {
        "1 background agent running".to_string()
    } else {
        format!("{} background agents running", n)
    }
}

fn decide_codex(s: &Signals) -> (State, Option<String>) {
    // Codex reports its approval prompts over OSC 7501, mid-turn and at
    // startup (its hooks prompt) alike.
    if let Some(blocked) = program_blocked(s) {
        return blocked;
    }
    match s.rollout_in_turn {
        Some(true) => {
            if s.title_busy != Some(true) {
                if let Some(note) = &s.notify {
                    // Codex only notifies mid-turn when it asks for approval.
                    return (State::NeedsApproval, Some(note.clone()));
                }
            }
            (State::Working, None)
        }
        Some(false) => {
            if let Some(err) = &s.rollout_error {
                return (State::Errored, Some(err.clone()));
            }
            (State::YourTurn, interrupted(s.rollout_aborted))
        }
        None => generic(s),
    }
}

/// The harness's OSC 7501 report, then the title spinner, then
/// notifications, then output activity.
fn generic(s: &Signals) -> (State, Option<String>) {
    if let Some(blocked) = program_blocked(s) {
        return blocked;
    }
    if s.title_busy == Some(true) || s.program_working {
        return (State::Working, None);
    }
    if let Some(note) = &s.notify {
        return notification(note);
    }
    if s.title_busy.is_none() && s.idle_ms < ACTIVE_OUTPUT_MS {
        return (State::Working, None);
    }
    (State::YourTurn, None)
}

fn notification(body: &str) -> (State, Option<String>) {
    let lower = body.to_lowercase();
    if lower.contains("permission") || lower.contains("approv") {
        (State::NeedsApproval, Some(body.to_string()))
    } else {
        (State::YourTurn, Some(body.to_string()))
    }
}

fn interrupted(yes: bool) -> Option<String> {
    yes.then(|| "interrupted".to_string())
}

/// Splits a harness title into (busy, text without the status glyph).
pub fn classify_title(title: &str) -> (bool, String) {
    let trimmed = title.trim();
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return (false, String::new());
    };
    let rest = chars.as_str().trim_start().to_string();
    match first {
        // Claude's working spinner.
        '◐' | '◑' | '◒' | '◓' => (true, rest),
        // Claude's idle and dialog glyph.
        '✳' => (false, rest),
        // Codex's braille spinner (U+2800 is the blank cell, not a frame).
        c if ('\u{2801}'..='\u{28FF}').contains(&c) => (true, rest),
        _ => (false, trimmed.to_string()),
    }
}

/// Per-session state that survives between polls: the terminal title and
/// notifications seen in the output, cached transcript reads, and when the
/// current state began.
pub struct StatusTracker {
    provider: AgentProvider,
    subagents: std::collections::HashMap<PathBuf, (u64, bool)>,
    scanner: OscScanner,
    title: Option<String>,
    title_busy: Option<bool>,
    notify: Option<String>,
    notify_rollout_len: Option<u64>,
    harness_seen: bool,
    created: Instant,
    current: Option<SessionStatus>,
    transcript: Option<(PathBuf, String, TranscriptTail)>,
    rollout: Option<(PathBuf, RolloutTail)>,
    locator: Option<RolloutLocator>,
    thread_title: Option<String>,
    thread_title_read: Option<Instant>,
    runs: RunsReader,
    feeds: FeedsReader,
    /// GitHub Actions runs the agent's commands wait on.
    gh_runs: super::gh_runs::GhRuns,
    /// The harness's own OSC 7501 records, and when its queries were last
    /// answered.
    program: ProgramStatus,
}

const THREAD_TITLE_REFRESH_SECS: u64 = 30;

impl StatusTracker {
    /// When the user last wrote to the session through Remote Control, as far
    /// as the end of its transcript tells.
    pub fn remote_prompt_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        self.transcript.as_ref().and_then(|(_, _, tail)| tail.remote_prompt_at)
    }

    /// Move the start of the current state back to `since`, for a state that
    /// began before this tracker was watching.
    pub fn backdate(&mut self, since: &str) {
        if let Some(current) = self.current.as_mut() {
            current.since = since.to_string();
        }
    }

    pub fn new(provider: AgentProvider) -> Self {
        Self {
            provider,
            subagents: std::collections::HashMap::new(),
            scanner: OscScanner::new(),
            title: None,
            title_busy: None,
            notify: None,
            notify_rollout_len: None,
            harness_seen: false,
            created: Instant::now(),
            current: None,
            transcript: None,
            rollout: None,
            locator: None,
            thread_title: None,
            thread_title_read: None,
            runs: RunsReader::default(),
            feeds: FeedsReader::default(),
            gh_runs: Default::default(),
            program: ProgramStatus::default(),
        }
    }

    /// Reads a chunk of the main tab's output. Returns whether the terminal
    /// answers an OSC 7501 query it carried.
    pub fn feed_output(&mut self, bytes: &[u8]) -> bool {
        for event in self.scanner.feed(bytes) {
            match event {
                OscEvent::Title(raw) => {
                    let (busy, text) = classify_title(&raw);
                    if !text.is_empty() {
                        self.title = Some(text);
                    }
                    self.title_busy = Some(busy);
                    if busy {
                        self.clear_notify();
                    }
                }
                OscEvent::Notify { title, body } => {
                    let text = if body.trim().is_empty() {
                        title.unwrap_or_default()
                    } else {
                        body
                    };
                    self.notify = Some(text);
                    self.notify_rollout_len = None;
                }
                OscEvent::Program(parsed) => self.program.take(parsed, SystemTime::now()),
            }
        }
        self.program.answer()
    }

    fn clear_notify(&mut self) {
        self.notify = None;
        self.notify_rollout_len = None;
    }

    pub fn poll(&mut self, probe: &SessionProbe, ctx: &PollContext) -> SessionStatus {
        let harness_pid = probe
            .shell_pid
            .and_then(|shell| ctx.procs.find_harness(shell, self.provider));
        if harness_pid.is_some() {
            self.harness_seen = true;
        }

        let mut s = Signals::new(self.provider);
        s.pty_alive = probe.pty_alive;
        s.harness_alive = harness_pid.is_some();
        s.harness_seen = self.harness_seen;
        s.age_ms = self.created.elapsed().as_millis() as u64;
        s.idle_ms = probe.idle_ms;
        s.title_busy = self.title_busy;
        // A terminal drops a program's working and blocked records when it
        // exits. A failed `ps` leaves the table empty and says nothing.
        self.program.sweep((!ctx.procs.is_empty()).then_some(harness_pid.is_some()), ctx.now);
        s.program_blocked = self
            .program
            .records
            .blocked()
            .map(|r| r.msg.clone().or_else(|| r.kind.clone()).unwrap_or_else(|| "waiting".into()));
        s.program_working = self.program.records.any_working();

        let mut last_message = None;
        let mut background_agents = Vec::new();
        let mut shell_runs = Vec::new();
        let mut transcript_path = None;
        let mut transcript_len = 0;
        let mut fallback_title = None;

        match self.provider {
            AgentProvider::Claude => {
                let file = self.claude_file(probe, ctx, harness_pid);
                if let Some(f) = file {
                    s.claude_status = f.status.clone();
                    s.claude_waiting_for = f.waiting_for.clone();
                }
                let session_id = file
                    .and_then(|f| f.session_id.clone())
                    .or_else(|| probe.provider_session_id.clone());
                let cwd = file
                    .and_then(|f| f.cwd.clone())
                    .unwrap_or_else(|| probe.cwd.clone());
                if let Some(id) = session_id {
                    if let Some((path, tail)) = self.claude_tail(&ctx.roots, &cwd, &id) {
                        s.transcript_turn_complete = Some(tail.turn_complete);
                        s.transcript_error = tail.error.clone();
                        s.transcript_interrupted = tail.interrupted;
                        last_message = tail.last_assistant_text.clone();
                        fallback_title = tail.ai_title.clone();
                        background_agents = claude::read_subagents(&path, ctx.now, &mut self.subagents)
                            .into_iter()
                            .filter(|a| a.running)
                            .map(|a| a.description)
                            .collect();
                        s.background_agents = background_agents.len();
                        self.runs.read(&path);
                        let live = Liveness {
                            // A failed `ps` leaves the table empty, which says
                            // nothing about whether the harness runs.
                            harness_alive: harness_pid.is_some() || ctx.procs.is_empty(),
                            harness_started_ms: file.and_then(|f| f.started_at),
                            writing: harness_pid
                                .filter(|_| self.runs.watches_output())
                                .map(|pid| ctx.procs.descendants(pid).into_iter().filter_map(ctx.stdout).collect()),
                        };
                        shell_runs = self.runs.shown(&live, ctx.now);
                        s.background_commands = shell_runs
                            .iter()
                            .filter(|r| r.state == super::runs::RunState::Running && (r.kind == super::runs::RunKind::Monitor || (r.kind == super::runs::RunKind::Shell && r.background)))
                            .count();
                        transcript_path = Some(path.to_string_lossy().into_owned());
                        transcript_len = tail.len;
                    }
                }
            }
            AgentProvider::Codex => {
                if let Some(id) = probe.provider_session_id.clone() {
                    if let Some((path, tail)) = self.codex_tail(&ctx.roots, &id) {
                        if self.notify.is_some() {
                            match self.notify_rollout_len {
                                None => self.notify_rollout_len = Some(tail.len),
                                // The thread moved on after notifying.
                                Some(at) if tail.len > at => self.clear_notify(),
                                Some(_) => {}
                            }
                        }
                        self.runs.read(&path);
                        if !ctx.procs.is_empty() {
                            self.runs.reconcile_codex(ctx.now, |at| {
                                harness_pid.is_some_and(|pid| (ctx.alive)(i64::from(pid), at))
                            });
                        }
                        shell_runs = self.runs.shown(&Liveness {
                            harness_alive: harness_pid.is_some() || ctx.procs.is_empty(),
                            ..Default::default()
                        }, ctx.now);
                        s.rollout_in_turn = Some(tail.in_turn);
                        s.rollout_aborted = tail.aborted;
                        s.rollout_error = tail.error.clone();
                        last_message = tail.last_agent_message.clone();
                        transcript_path = Some(path.to_string_lossy().into_owned());
                        transcript_len = tail.len;
                    }
                    fallback_title = self.codex_thread_title(&ctx.roots, &id);
                }
            }
            AgentProvider::Antigravity => {}
        }
        s.notify = self.notify.clone();

        self.feeds.read(&super::feeds::dir_of(&probe.key));
        let alive: &dyn Fn(i64, chrono::DateTime<chrono::FixedOffset>) -> bool = &ctx.alive;
        let here = status_feed::Here { alive: Some(alive), ..status_feed::Here::this_host(ctx.now.into()) };
        self.feeds.prune(&here, ctx.now);
        let shell_runs = self.feeds.attach(
            shell_runs,
            &Lookup {
                here: &here,
                harness: harness_pid,
                procs: &ctx.procs,
                stdout: &ctx.stdout,
                real_path: &ctx.real_path,
                now: ctx.now,
            },
        );

        let shell_runs = self.gh_runs.attach(shell_runs, std::time::Instant::now(), ctx.gh_run);

        let (state, detail) = decide(&s);
        if state == State::Working {
            self.clear_notify();
        }

        let since = match &self.current {
            Some(prev) if prev.state == state => prev.since.clone(),
            _ => rfc3339(ctx.now),
        };
        let status = SessionStatus {
            state,
            since,
            detail,
            title: self.title.clone().or(fallback_title),
            last_message,
            transcript_path,
            transcript_len,
            harness_pid,
            background_agents,
            runs: shell_runs,
        };
        self.current = Some(status.clone());
        status
    }

    /// The status file for this session's harness. A file whose pid is gone
    /// or belongs to another shell is left over from a crash or is someone
    /// else's, and is ignored.
    fn claude_file<'a>(
        &self,
        probe: &SessionProbe,
        ctx: &'a PollContext,
        harness_pid: Option<u32>,
    ) -> Option<&'a ClaudeStatusFile> {
        if let Some(pid) = harness_pid {
            if let Some(f) = ctx.claude_files.iter().find(|f| f.pid == pid) {
                return Some(f);
            }
        }
        let shell = probe.shell_pid?;
        let id = probe.provider_session_id.as_deref()?;
        ctx.claude_files.iter().find(|f| {
            f.session_id.as_deref() == Some(id)
                && ctx.procs.contains(f.pid)
                && ctx.procs.is_descendant(f.pid, shell)
        })
    }

    fn claude_tail(
        &mut self,
        roots: &StatusRoots,
        cwd: &str,
        session_id: &str,
    ) -> Option<(PathBuf, TranscriptTail)> {
        let path = match &self.transcript {
            Some((path, id, _)) if id == session_id && path.is_file() => path.clone(),
            _ => claude::locate_transcript(&roots.claude_projects, cwd, session_id)?,
        };
        let len = std::fs::metadata(&path).ok()?.len();
        if let Some((cached_path, id, tail)) = &self.transcript {
            if *cached_path == path && id == session_id && tail.len == len {
                return Some((path, tail.clone()));
            }
        }
        let tail = claude::read_transcript_tail(&path)?;
        self.transcript = Some((path.clone(), session_id.to_string(), tail.clone()));
        Some((path, tail))
    }

    fn codex_tail(&mut self, roots: &StatusRoots, thread_id: &str) -> Option<(PathBuf, RolloutTail)> {
        let locator = self
            .locator
            .get_or_insert_with(|| RolloutLocator::new(roots.codex_sessions.clone()));
        let path = locator.locate(thread_id)?;
        let len = std::fs::metadata(&path).ok()?.len();
        if let Some((cached_path, tail)) = &self.rollout {
            if *cached_path == path && tail.len == len {
                return Some((path, tail.clone()));
            }
        }
        let tail = codex::read_rollout_tail(&path)?;
        self.rollout = Some((path.clone(), tail.clone()));
        Some((path, tail))
    }

    fn codex_thread_title(&mut self, roots: &StatusRoots, thread_id: &str) -> Option<String> {
        let stale = self
            .thread_title_read
            .is_none_or(|at| at.elapsed().as_secs() >= THREAD_TITLE_REFRESH_SECS);
        if stale {
            self.thread_title = codex::thread_title(&roots.codex_index, thread_id);
            self.thread_title_read = Some(Instant::now());
        }
        self.thread_title.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::runs::{RunKind, RunState};
    use AgentProvider::*;

    fn sig(provider: AgentProvider, f: impl FnOnce(&mut Signals)) -> Signals {
        let mut s = Signals::new(provider);
        f(&mut s);
        s
    }

    fn state(s: &Signals) -> State {
        decide(s).0
    }

    #[test]
    fn lifecycle_states_for_every_provider() {
        for p in AgentProvider::ALL {
            assert_eq!(state(&sig(p, |s| s.pty_alive = false)), State::Exited);
            assert_eq!(
                state(&sig(p, |s| {
                    s.harness_alive = false;
                    s.harness_seen = false;
                    s.age_ms = 1_000;
                })),
                State::Starting
            );
            assert_eq!(
                state(&sig(p, |s| {
                    s.harness_alive = false;
                    s.harness_seen = false;
                    s.age_ms = STARTUP_GRACE_MS;
                })),
                State::Shell
            );
            assert_eq!(state(&sig(p, |s| s.harness_alive = false)), State::Shell);
        }
    }

    #[test]
    fn claude_status_file_wins() {
        let table: &[(&str, State)] = &[
            ("busy", State::Working),
            ("shell", State::Working),
            ("idle", State::YourTurn),
            ("waiting", State::NeedsApproval),
        ];
        for (status, expected) in table {
            let s = sig(Claude, |s| {
                s.claude_status = Some(status.to_string());
                // Contradicting signals must not override the file.
                s.title_busy = Some(*expected != State::Working);
                s.transcript_turn_complete = Some(*expected == State::Working);
            });
            assert_eq!(state(&s), *expected, "status {}", status);
        }
        let (st, detail) = decide(&sig(Claude, |s| {
            s.claude_status = Some("waiting".into());
            s.claude_waiting_for = Some("permission prompt".into());
        }));
        assert_eq!((st, detail.as_deref()), (State::NeedsApproval, Some("permission prompt")));
    }

    #[test]
    fn harness_program_status_reports() {
        // Claude Code reports its folder-trust prompt before it writes a
        // status file; the report ranks after the file's own "waiting" but
        // ahead of its busy and idle.
        let (st, detail) = decide(&sig(Claude, |s| s.program_blocked = Some("trust this folder".into())));
        assert_eq!((st, detail.as_deref()), (State::NeedsApproval, Some("trust this folder")));
        let (st, detail) = decide(&sig(Claude, |s| {
            s.claude_status = Some("waiting".into());
            s.claude_waiting_for = Some("permission prompt".into());
            s.program_blocked = Some("other".into());
        }));
        assert_eq!((st, detail.as_deref()), (State::NeedsApproval, Some("permission prompt")));
        assert_eq!(
            state(&sig(Claude, |s| {
                s.claude_status = Some("idle".into());
                s.program_blocked = Some("permission".into());
            })),
            State::NeedsApproval
        );
        // A spinner in the title means the harness moved on.
        assert_eq!(
            state(&sig(Claude, |s| {
                s.claude_status = Some("busy".into());
                s.program_blocked = Some("permission".into());
                s.title_busy = Some(true);
            })),
            State::Working
        );
        // Codex reports its startup hooks prompt and mid-turn approvals.
        let (st, detail) = decide(&sig(Codex, |s| {
            s.rollout_in_turn = Some(false);
            s.program_blocked = Some("permission".into());
        }));
        assert_eq!((st, detail.as_deref()), (State::NeedsApproval, Some("permission")));
        assert_eq!(state(&sig(Codex, |s| s.program_working = true)), State::Working);
        assert_eq!(state(&sig(Antigravity, |s| s.program_blocked = Some("question".into()))), State::NeedsApproval);
        assert_eq!(
            state(&sig(Antigravity, |s| {
                s.program_working = true;
                s.idle_ms = 60_000;
            })),
            State::Working
        );
    }

    #[test]
    fn tracker_counts_queries_and_keeps_the_harness_records() {
        let mut t = StatusTracker::new(Claude);
        assert!(t.feed_output(b"\x1b]7501;?\x1b\\\x1b[c"));
        assert!(!t.feed_output(b"\x1b]7501;state=blocked:app=claude-code:kind=permission\x07"));
        assert_eq!(t.program.records.blocked().and_then(|r| r.kind.as_deref()), Some("permission"));
        let later = SystemTime::now() + std::time::Duration::from_secs(1);
        t.program.sweep(None, later);
        assert!(t.program.records.blocked().is_some(), "a failed ps says nothing");
        t.program.sweep(Some(false), later);
        assert!(t.program.records.blocked().is_none());
    }

    #[test]
    fn claude_idle_with_error_or_interruption() {
        let (st, detail) = decide(&sig(Claude, |s| {
            s.claude_status = Some("idle".into());
            s.transcript_error = Some("API Error: overloaded".into());
        }));
        assert_eq!((st, detail.as_deref()), (State::Errored, Some("API Error: overloaded")));
        let (st, detail) = decide(&sig(Claude, |s| {
            s.claude_status = Some("idle".into());
            s.transcript_interrupted = true;
        }));
        assert_eq!((st, detail.as_deref()), (State::YourTurn, Some("interrupted")));
    }

    #[test]
    fn claude_idle_while_its_agents_work_is_still_working() {
        let (st, detail) = decide(&sig(Claude, |s| {
            s.claude_status = Some("idle".into());
            s.background_agents = 2;
        }));
        assert_eq!((st, detail.as_deref()), (State::Working, Some("2 background agents running")));
        let (st, _) = decide(&sig(Claude, |s| {
            s.transcript_turn_complete = Some(true);
            s.background_agents = 1;
        }));
        assert_eq!(st, State::Working, "the same holds without a status file");
        let (st, _) = decide(&sig(Claude, |s| {
            s.claude_status = Some("waiting".into());
            s.background_agents = 1;
        }));
        assert_eq!(st, State::NeedsApproval, "an open prompt still needs the user");
    }

    #[test]
    fn claude_between_turns_with_background_work_says_what_runs() {
        let of = |status: &str, complete: bool, agents: usize, commands: usize| {
            decide(&sig(Claude, |s| {
                s.claude_status = Some(status.into());
                s.transcript_turn_complete = Some(complete);
                s.background_agents = agents;
                s.background_commands = commands;
            }))
        };
        let working = |detail: &str| (State::Working, Some(detail.to_string()));
        assert_eq!(of("shell", true, 0, 1), working("1 background command running"));
        assert_eq!(of("shell", true, 2, 1), working("2 background agents running"));
        assert_eq!(of("busy", true, 1, 0), working("1 background agent running"));
        for (status, agents, commands) in [("shell", 0, 1), ("busy", 1, 0)] {
            let failed = sig(Claude, |s| {
                s.claude_status = Some(status.into());
                s.transcript_turn_complete = Some(true);
                s.transcript_error = Some("API Error: overloaded".into());
                s.background_agents = agents;
                s.background_commands = commands;
            });
            assert_eq!(decide(&failed), (State::Errored, Some("API Error: overloaded".into())));
        }
        // Mid-turn, or a command the user runs with `!`: no detail.
        assert_eq!(of("shell", false, 0, 1), (State::Working, None));
        assert_eq!(of("busy", false, 1, 1), (State::Working, None));
        assert_eq!(of("shell", true, 0, 0), (State::Working, None));
        assert_eq!(of("busy", true, 0, 1), (State::Working, None));
    }

    #[test]
    fn claude_without_status_file() {
        assert_eq!(state(&sig(Claude, |s| s.title_busy = Some(true))), State::Working);
        assert_eq!(
            state(&sig(Claude, |s| {
                s.title_busy = Some(false);
                s.notify = Some("Claude needs your permission to use Bash".into());
            })),
            State::NeedsApproval
        );
        assert_eq!(
            state(&sig(Claude, |s| {
                s.title_busy = Some(false);
                s.notify = Some("Claude is waiting for your input".into());
            })),
            State::YourTurn
        );
        assert_eq!(
            state(&sig(Claude, |s| {
                s.title_busy = Some(false);
                s.transcript_turn_complete = Some(true);
            })),
            State::YourTurn
        );
        assert_eq!(
            state(&sig(Claude, |s| {
                s.transcript_turn_complete = Some(true);
                s.transcript_error = Some("boom".into());
            })),
            State::Errored
        );
        assert_eq!(
            state(&sig(Claude, |s| s.transcript_turn_complete = Some(false))),
            State::Working
        );
    }

    #[test]
    fn codex_rollout_states() {
        assert_eq!(state(&sig(Codex, |s| s.rollout_in_turn = Some(true))), State::Working);
        assert_eq!(
            state(&sig(Codex, |s| {
                s.rollout_in_turn = Some(true);
                s.title_busy = Some(false);
                s.notify = Some("Approval requested: run tests".into());
            })),
            State::NeedsApproval
        );
        assert_eq!(
            state(&sig(Codex, |s| {
                s.rollout_in_turn = Some(true);
                s.title_busy = Some(true);
                s.notify = Some("Approval requested".into());
            })),
            State::Working
        );
        assert_eq!(state(&sig(Codex, |s| s.rollout_in_turn = Some(false))), State::YourTurn);
        let (st, detail) = decide(&sig(Codex, |s| {
            s.rollout_in_turn = Some(false);
            s.rollout_aborted = true;
        }));
        assert_eq!((st, detail.as_deref()), (State::YourTurn, Some("interrupted")));
        assert_eq!(
            state(&sig(Codex, |s| {
                s.rollout_in_turn = Some(false);
                s.rollout_error = Some("usage limit".into());
            })),
            State::Errored
        );
    }

    #[test]
    fn generic_fallbacks() {
        for p in [Codex, Antigravity] {
            assert_eq!(state(&sig(p, |s| s.title_busy = Some(true))), State::Working);
            assert_eq!(state(&sig(p, |s| s.title_busy = Some(false))), State::YourTurn);
            assert_eq!(state(&sig(p, |s| s.idle_ms = 100)), State::Working);
            assert_eq!(state(&sig(p, |s| s.idle_ms = 10_000)), State::YourTurn);
            assert_eq!(
                state(&sig(p, |s| {
                    s.idle_ms = 10_000;
                    s.notify = Some("Approval needed".into());
                })),
                State::NeedsApproval
            );
        }
    }

    #[test]
    fn title_classification() {
        assert_eq!(classify_title("◐ Fix login"), (true, "Fix login".into()));
        assert_eq!(classify_title("✳ Fix login"), (false, "Fix login".into()));
        assert_eq!(classify_title("⠙ my-project"), (true, "my-project".into()));
        assert_eq!(classify_title("my-project"), (false, "my-project".into()));
        assert_eq!(classify_title(""), (false, String::new()));
    }

    fn ctx_with(procs: &str, roots: StatusRoots, files: Vec<ClaudeStatusFile>) -> PollContext {
        PollContext {
            procs: ProcTable::parse(procs),
            claude_files: files,
            now: SystemTime::now(),
            roots,
            alive: |_, _| false,
            stdout: |_| None,
            real_path: Path::to_path_buf,
            gh_run: super::super::gh_runs::no_fetch,
        }
    }

    fn fixture_home() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/status/home")
    }

    fn probe(provider: AgentProvider, id: &str) -> SessionProbe {
        SessionProbe {
            key: "/work/app".into(),
            provider,
            cwd: "/work/app".into(),
            shell_pid: Some(10),
            provider_session_id: Some(id.into()),
            pty_alive: true,
            idle_ms: 60_000,
        }
    }

    #[test]
    fn tracker_reads_claude_status_file_and_transcript() {
        let roots = StatusRoots::under(&fixture_home());
        let files = claude::read_status_files(&roots.claude_sessions);
        let ctx = ctx_with("10 1 0 0.0 /bin/zsh\n20 10 0 0.0 claude\n", roots, files);
        let mut t = StatusTracker::new(Claude);
        let st = t.poll(&probe(Claude, "claude-sess"), &ctx);
        assert_eq!(st.state, State::NeedsApproval);
        assert_eq!(st.detail.as_deref(), Some("permission prompt"));
        assert_eq!(st.harness_pid, Some(20));
        assert_eq!(st.title.as_deref(), Some("Tidy the config loader"));
        assert_eq!(st.last_message.as_deref(), Some("I will run the tests next."));
        assert!(st.transcript_len > 0);

        // A title from the terminal replaces the transcript's title.
        t.feed_output("\x1b]0;✳ Config loader\x07".as_bytes());
        let again = t.poll(&probe(Claude, "claude-sess"), &ctx);
        assert_eq!(again.title.as_deref(), Some("Config loader"));
        assert_eq!(again.since, st.since, "since is stable while the state holds");
    }

    /// A poll of a Claude session whose agent ran a release in a background
    /// call: the harness (20) runs the call's shell (200), whose output file
    /// the transcript names through `/tmp`, which runs the release (4101).
    fn poll_feed_session(real_path: fn(&Path) -> PathBuf, alive: fn(i64, chrono::DateTime<chrono::FixedOffset>) -> bool) -> SessionStatus {
        const RELEASE: &str = "20990101T091000Z-shipit-4101-a1b2";
        let roots = StatusRoots::under(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/status/feeds-home"));
        let key = format!("/work/feeds-{}", uuid::Uuid::new_v4());
        let dir = super::super::feeds::prepare(&key).unwrap();
        let feeds = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/status/feeds");
        let now: SystemTime = chrono::DateTime::parse_from_rfc3339("2099-01-01T09:20:00Z").unwrap().into();
        for run in [RELEASE, "20990101T091200Z-buildit-4102-c3d4"] {
            let copy = dir.join(format!("{run}.jsonl"));
            std::fs::copy(feeds.join(format!("{run}.jsonl")), &copy).unwrap();
            // Written minutes before the poll, as the fixture's lines say.
            std::fs::File::options().write(true).open(&copy).unwrap().set_modified(now - std::time::Duration::from_secs(300)).unwrap();
        }
        let ctx = PollContext {
            procs: ProcTable::parse("10 1 0 0.0 /bin/zsh\n20 10 0 0.0 claude\n200 20 0 0.0 /bin/zsh\n4101 200 0 0.0 shipit\n"),
            claude_files: claude::read_status_files(&roots.claude_sessions),
            now,
            roots,
            alive,
            stdout: |pid| (pid == 200).then(|| PathBuf::from("/private/tmp/claude-501/-work-feeds/feed-sess/tasks/brel.output")),
            real_path,
            gh_run: super::super::gh_runs::no_fetch,
        };
        let probe = SessionProbe { key: key.clone(), cwd: "/work/feeds".into(), ..probe(Claude, "feed-sess") };
        let st = StatusTracker::new(Claude).poll(&probe, &ctx);
        super::super::feeds::remove(&key);
        assert!(!dir.exists());
        st
    }

    #[test]
    fn tracker_shows_a_status_feed_on_the_call_that_ran_it() {
        let private = |p: &Path| PathBuf::from(p.to_string_lossy().replacen("/tmp/", "/private/tmp/", 1));
        let st = poll_feed_session(private, |pid, _| pid == 4101);
        let release = st.runs.iter().find(|r| r.id == "toolu_release").expect("the background call");
        let feed = release.feed.as_ref().expect("its feed");
        assert_eq!((feed.app.as_str(), feed.condition), ("shipit", super::super::feeds::FeedCondition::Running));
        assert_eq!(feed.children.iter().map(|c| c.app.as_str()).collect::<Vec<_>>(), ["buildit"]);
        assert_eq!((release.waiting.as_deref(), release.progress), (Some("permission"), Some(40)));
        assert_eq!(st.runs.len(), 1, "nothing listed on its own");

        // The output file named through the link is the shell's only once
        // the link is resolved.
        let st = poll_feed_session(Path::to_path_buf, |pid, _| pid == 4101);
        assert!(st.runs.iter().find(|r| r.id == "toolu_release").unwrap().feed.is_none());
        assert!(st.runs.iter().any(|r| r.kind == RunKind::Feed && r.state == RunState::Running));

        // Its process gone, it was lost, and its gate is not live.
        let st = poll_feed_session(private, |_, _| false);
        let lost = st.runs.iter().find(|r| r.kind == RunKind::Feed).expect("listed on its own");
        assert_eq!((lost.state, lost.waiting.as_deref()), (RunState::Stopped, None));
        assert!(lost.feed.as_ref().unwrap().actions.is_empty());
    }

    #[test]
    fn tracker_ignores_status_file_from_another_shell() {
        let roots = StatusRoots::under(&fixture_home());
        let files = claude::read_status_files(&roots.claude_sessions);
        // pid 20 is alive but runs under a different shell.
        let ctx = ctx_with("10 1 0 0.0 /bin/zsh\n11 1 0 0.0 /bin/zsh\n20 11 0 0.0 claude\n21 10 0 0.0 claude\n", roots, files);
        let mut t = StatusTracker::new(Claude);
        let st = t.poll(&probe(Claude, "claude-sess"), &ctx);
        assert_eq!(st.harness_pid, Some(21));
        // Falls back to the transcript, which ends mid-turn.
        assert_eq!(st.state, State::Working);
    }

    #[test]
    fn tracker_codex_notify_clears_when_rollout_moves_on() {
        let home = std::env::temp_dir().join(format!("twapp-tracker-{}", uuid::Uuid::new_v4()));
        let day = home.join(".codex/sessions/2026/03/04");
        std::fs::create_dir_all(&day).unwrap();
        let rollout = day.join("rollout-2026-03-04T09-00-00-cx-1.jsonl");
        let started = "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\",\"turn_id\":\"t1\"}}\n";
        std::fs::write(&rollout, started).unwrap();
        let roots = StatusRoots::under(&home);
        let ctx = ctx_with("10 1 0 0.0 /bin/zsh\n30 10 0 0.0 codex\n", roots.clone(), vec![]);

        let mut t = StatusTracker::new(Codex);
        t.feed_output(b"\x1b]0;my-app\x07\x1b]9;Approval requested\x07");
        assert_eq!(t.poll(&probe(Codex, "cx-1"), &ctx).state, State::NeedsApproval);
        assert_eq!(t.poll(&probe(Codex, "cx-1"), &ctx).state, State::NeedsApproval);

        let mut body = started.to_string();
        body.push_str("{\"type\":\"event_msg\",\"payload\":{\"type\":\"agent_message\",\"message\":\"Running tests.\"}}\n");
        std::fs::write(&rollout, &body).unwrap();
        let ctx = ctx_with("10 1 0 0.0 /bin/zsh\n30 10 0 0.0 codex\n", roots, vec![]);
        let st = t.poll(&probe(Codex, "cx-1"), &ctx);
        assert_eq!(st.state, State::Working);
        assert_eq!(st.last_message.as_deref(), Some("Running tests."));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn tracker_harness_exit_is_shell() {
        let roots = StatusRoots::under(&fixture_home());
        let mut t = StatusTracker::new(Claude);
        let ctx = ctx_with("10 1 0 0.0 /bin/zsh\n20 10 0 0.0 claude\n", roots.clone(), vec![]);
        t.poll(&probe(Claude, "claude-sess"), &ctx);
        let ctx = ctx_with("10 1 0 0.0 /bin/zsh\n", roots, vec![]);
        assert_eq!(t.poll(&probe(Claude, "claude-sess"), &ctx).state, State::Shell);
    }

    #[test]
    fn constructors_and_serde() {
        assert_eq!(SessionStatus::suspended().state, State::Suspended);
        assert_eq!(SessionStatus::starting().state, State::Starting);
        let json = serde_json::to_string(&State::NeedsApproval).unwrap();
        assert_eq!(json, "\"needs_approval\"");
        assert_eq!(State::YourTurn.as_str(), "your_turn");
    }

    /// Prints the state of every twapp-hosted harness on this machine.
    /// Run with `cargo test live_machine_states -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_machine_states() {
        let roots = StatusRoots::from_home();
        let ctx = PollContext::gather(&roots);
        for f in &ctx.claude_files {
            let Some(entry) = ctx.procs.get(f.pid) else {
                println!("pid {:>6} stale status file", f.pid);
                continue;
            };
            let shell = entry.ppid;
            let cwd = f.cwd.clone().unwrap_or_default();
            let mut t = StatusTracker::new(Claude);
            let st = t.poll(
                &SessionProbe {
                    key: cwd.clone(),
                    provider: Claude,
                    cwd: cwd.clone(),
                    shell_pid: Some(shell),
                    provider_session_id: f.session_id.clone(),
                    pty_alive: true,
                    idle_ms: 60_000,
                },
                &ctx,
            );
            println!(
                "pid {:>6} file={:<8} -> {:<14} detail={:?} transcript={}",
                f.pid,
                f.status.clone().unwrap_or_default(),
                st.state.as_str(),
                st.detail,
                st.transcript_path.is_some()
            );
        }
    }
}
