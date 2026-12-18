//! Shell calls recorded in Codex rollouts, Claude Bash calls and the
//! monitors it starts: what the window's Running section and status pill show.
//!
//! A foreground call runs until its tool result arrives. A background call's
//! result carries the task id and output file Claude Code gave it, and the
//! task ends when Claude Code queues its `<task-notification>`, which says how
//! it ended. A task stopped from Claude Code's own UI leaves no record, so a
//! background shell whose output file no process below the harness writes any
//! longer counts as stopped after a short grace.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How much of a transcript's end the first reading takes. A task started
/// before it is not listed.
const FIRST_BYTES: u64 = 4 * 1024 * 1024;
/// Lines longer than this (a tool result holding images, a request copy) are
/// passed over unread.
const MAX_LINE: u64 = 8 * 1024 * 1024;
/// Runs remembered per transcript; the oldest ended ones go first.
const KEPT: usize = 64;
/// Runs listed at most.
const SHOWN: usize = 12;
/// How long an ended run stays listed.
const RECENT_SECS: i64 = 30 * 60;
/// A foreground command that ended faster than this is not worth listing.
const QUICK_SECS: i64 = 10;
/// How long a background shell may have no process writing its output
/// before it counts as stopped. Claude Code records a finished task at once,
/// so this only covers the time between the process ending and that record.
const GRACE: Duration = Duration::from_secs(10);
/// Slack for comparing a transcript time with the harness's start.
const CLOCK_SLACK_MS: i64 = 2_000;
const COMMAND_CHARS: usize = 400;
const EVENT_CHARS: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    /// A Bash tool call.
    Shell,
    /// A Monitor tool call: a command whose output lines come back as events.
    Monitor,
    /// A program in one of the session's shell tabs that reports its state
    /// with OSC 7501 (`status::program`).
    Program,
    /// A program's run, from the session's status feeds, that none of the
    /// agent's commands is known to have started (`status::feeds`).
    Feed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Running,
    /// Ended with exit code 0, or a monitor whose stream ended.
    Done,
    /// Ended with a non-zero exit code.
    Failed,
    /// Ended without an exit code: interrupted, killed, refused, or left
    /// behind by a harness that exited.
    Stopped,
}

/// One command the agent ran. Times are RFC 3339, as the transcript records
/// them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    /// The tool call that started it.
    pub id: String,
    /// Claude Code's id for a background task.
    pub task_id: Option<String>,
    pub kind: RunKind,
    /// The agent's one-line description of the call.
    pub description: Option<String>,
    /// The command, clipped.
    pub command: String,
    pub background: bool,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub state: RunState,
    pub exit_code: Option<i32>,
    /// The file a background task's output goes to.
    pub output_path: Option<String>,
    /// The latest event a monitor reported, or a program's message.
    pub last_event: Option<String>,
    /// How far a program says it is, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
    /// What a program waits on: "permission", "question", "auth" or "input".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<String>,
    /// What the program the command ran reports in its status feed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feed: Option<super::feeds::FeedDetail>,
}

impl Run {
    fn running(&self) -> bool {
        self.state == RunState::Running
    }

    fn end(&mut self, state: RunState, exit_code: Option<i32>, at: &str) {
        self.state = state;
        self.exit_code = exit_code;
        self.ended_at = (!at.is_empty()).then(|| at.to_string());
    }
}

/// What the poll knows about the harness, to tell a run still going from one
/// left without a record.
#[derive(Debug, Clone, Default)]
pub struct Liveness {
    pub harness_alive: bool,
    /// When the harness process started, in milliseconds since the epoch.
    pub harness_started_ms: Option<u64>,
    /// The files processes below the harness have as standard output, when
    /// they were looked up.
    pub writing: Option<HashSet<PathBuf>>,
}

/// A transcript's runs, read incrementally: each call reads only the lines
/// written since the last one.
#[derive(Debug, Default)]
pub struct RunsReader {
    /// The file read, by path and inode.
    file: Option<(PathBuf, u64)>,
    end: u64,
    runs: Vec<Run>,
    // A yielded exec_command can finish in a later write_stdin result.
    codex_sessions: HashMap<u64, String>,
    codex_polls: HashMap<String, String>,
    /// Running background shells first seen with no process writing their
    /// output, and when.
    unwritten: HashMap<String, SystemTime>,
    /// Runs this reader ended itself, which a record arriving later may still
    /// end as it says.
    inferred: HashSet<String>,
    /// The last reading stopped inside a line too long to read.
    mid_line: bool,
}

impl RunsReader {
    /// Read what the transcript at `path` gained since the last call. Another
    /// file in its place, or one shorter than what was read, is read afresh.
    pub fn read(&mut self, path: &Path) {
        let Ok(mut file) = File::open(path) else { return };
        let Ok(meta) = file.metadata() else { return };
        let len = meta.len();
        let same = matches!(&self.file, Some((p, ino)) if p == path && *ino == meta.ino()) && self.end <= len;
        if same && self.end == len {
            return;
        }
        let (from, cut) = if same {
            (self.end, false)
        } else {
            *self = RunsReader { file: Some((path.to_path_buf(), meta.ino())), ..Default::default() };
            let start = len.saturating_sub(FIRST_BYTES);
            (start, start > 0)
        };
        if let Ok(end) = self.read_from(&mut file, from, cut) {
            self.end = end;
        }
        self.prune();
    }

    /// Read every complete line from byte `from` on, leaving out the first
    /// when `from` may be inside it; the end of the last complete line.
    fn read_from(&mut self, file: &mut File, from: u64, cut: bool) -> std::io::Result<u64> {
        file.seek(SeekFrom::Start(from))?;
        let mut reader = BufReader::with_capacity(256 * 1024, file);
        let mut at = from;
        let mut skip = cut || std::mem::take(&mut self.mid_line);
        let mut line = Vec::new();
        loop {
            line.clear();
            // A huge line is consumed in pieces and never parsed.
            let read = (&mut reader).take(MAX_LINE + 1).read_until(b'\n', &mut line)?;
            if line.last() != Some(&b'\n') {
                if read as u64 > MAX_LINE {
                    at += read as u64;
                    skip = true;
                    continue;
                }
                // A line still being written is read once it is whole; one
                // being passed over stays passed over.
                self.mid_line = skip;
                return Ok(at);
            }
            if !std::mem::take(&mut skip) {
                self.read_line(&line);
            }
            at += read as u64;
        }
    }

    fn read_line(&mut self, line: &[u8]) {
        let Ok(text) = std::str::from_utf8(line) else { return };
        // Most lines are none of these; they are passed over unparsed. A
        // writer may escape `<` in JSON, so the notification's name is
        // matched without its brackets.
        if !["\"function_call\"", "\"function_call_output\"", "\"local_shell_call\"", "exec_command_", "task_complete", "turn_aborted", "task_started", "\"tool_use\"", "\"tool_result\"", "task-notification", "[Request interrupted"]
            .iter()
            .any(|m| text.contains(m))
        {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(text) else { return };
        if v["isSidechain"] == true {
            return;
        }
        let at = v["timestamp"].as_str().unwrap_or_default();
        match v["type"].as_str() {
            Some("response_item" | "event_msg") => self.codex(&v["payload"], at),
            Some("assistant") => {
                for block in v["message"]["content"].as_array().into_iter().flatten() {
                    if block["type"] == "tool_use" {
                        self.call(block, at);
                    }
                }
            }
            Some("user") => match &v["message"]["content"] {
                Value::String(s) => self.user_text(s, at),
                Value::Array(blocks) => {
                    for block in blocks {
                        match block["type"].as_str() {
                            Some("tool_result") => self.result(block, &v["toolUseResult"], at),
                            Some("text") => self.user_text(block["text"].as_str().unwrap_or_default(), at),
                            _ => {}
                        }
                    }
                }
                _ => {}
            },
            // Claude Code queues a task's notification when the task ends,
            // and records it again as an attachment when it is delivered.
            Some("queue-operation") if v["operation"] == "enqueue" => {
                self.notification(v["content"].as_str().unwrap_or_default(), at)
            }
            Some("attachment") if v["attachment"]["type"] == "queued_command" => {
                let at = v["attachment"]["timestamp"].as_str().unwrap_or(at);
                self.notification(v["attachment"]["prompt"].as_str().unwrap_or_default(), at)
            }
            _ => {}
        }
    }

    fn codex(&mut self, item: &Value, at: &str) {
        use crate::cli::pulls::command_text;
        let kind = item["type"].as_str().unwrap_or_default();
        if matches!(kind, "task_complete" | "turn_aborted" | "task_started") {
            if kind == "turn_aborted" {
                self.codex_sessions.clear();
                self.codex_polls.clear();
            }
            // A yielded process can be polled from a subsequent turn.
            for run in self.runs.iter_mut().filter(|r| r.running()) {
                if !self.codex_sessions.values().any(|id| id == &run.id) {
                    run.end(RunState::Stopped, None, at);
                }
            }
            return;
        }
        let Some(id) = item["call_id"].as_str() else { return };
        let command = match kind {
            "function_call" => {
                let parsed = item["arguments"].as_str().and_then(|s| serde_json::from_str::<Value>(s).ok());
                let args = parsed.as_ref().unwrap_or(&item["arguments"]);
                match item["name"].as_str() {
                    Some("exec_command" | "shell" | "shell_command") => command_text(args),
                    Some("write_stdin") => {
                        if let Some(run) = args["session_id"].as_u64().and_then(|n| self.codex_sessions.get(&n)) {
                            self.codex_polls.insert(id.to_owned(), run.clone());
                        }
                        return;
                    }
                    _ => return,
                }
            }
            "local_shell_call" => command_text(&item["action"]),
            "exec_command_begin" => command_text(item),
            "exec_command_end" | "function_call_output" => {
                let poll = self.codex_polls.remove(id);
                let id = poll.as_deref().unwrap_or(id);
                let Some(run) = self.runs.iter_mut().find(|r| r.id == id) else { return };
                // Only inspect the envelope, never a command's own stdout.
                let output = item["output"].as_str().unwrap_or_default();
                let header = output.lines().take_while(|line| !line.starts_with("Output:"));
                let mut code = item["exit_code"].as_i64().and_then(|v| i32::try_from(v).ok());
                for line in header {
                    if let Some(n) = line.strip_prefix("Process running with session ID ")
                        .and_then(|n| n.trim().parse::<u64>().ok()) {
                        self.codex_sessions.insert(n, id.to_owned());
                        return;
                    }
                    if let Some(n) = line.strip_prefix("Process exited with code ") {
                        code = code.or_else(|| n.trim().parse().ok());
                        break;
                    }
                }
                // A failed poll (for example, closed stdin) says nothing
                // about the original process. A subsequent poll can succeed.
                if code.is_none() && self.codex_sessions.values().any(|owner| owner == id) {
                    return;
                }
                self.codex_sessions.retain(|_, owner| owner != id);
                // No reported outcome is not evidence of a stop or success.
                if code.is_none() && run.running() {
                    self.runs.retain(|r| r.id != id);
                    return;
                }
                if run.running() || (run.exit_code.is_none() && code.is_some()) {
                    let state = match code {
                        Some(0) => RunState::Done,
                        Some(_) => RunState::Failed,
                        None => RunState::Stopped,
                    };
                    run.end(state, code, at);
                }
                return;
            }
            _ => return,
        };
        if !command.is_empty() {
            self.start(id, RunKind::Shell, &command, None, false, at);
        }
    }

    /// A resumed rollout can end in a call from a dead process. Session
    /// numbers can also be reused, so forget their old owners on restart.
    pub fn reconcile_codex(
        &mut self,
        now: SystemTime,
        belongs: impl Fn(chrono::DateTime<chrono::FixedOffset>) -> bool,
    ) {
        for run in self.runs.iter_mut().filter(|r| r.running()) {
            if !chrono::DateTime::parse_from_rfc3339(&run.started_at).is_ok_and(&belongs) {
                run.end(RunState::Stopped, None, &chrono::DateTime::<chrono::Utc>::from(now).to_rfc3339());
                self.codex_sessions.retain(|_, owner| owner != &run.id);
                self.codex_polls.retain(|_, owner| owner != &run.id);
            }
        }
    }

    fn call(&mut self, block: &Value, at: &str) {
        let kind = match block["name"].as_str() {
            Some("Bash") => RunKind::Shell,
            Some("Monitor") => RunKind::Monitor,
            _ => return,
        };
        let Some(id) = block["id"].as_str() else { return };
        let input = &block["input"];
        // A monitor may poll a condition (`until`) instead of following a
        // command's output.
        let command = input["command"].as_str().or_else(|| input["until"].as_str()).unwrap_or_default();
        self.start(id, kind, command, text_field(&input["description"]),
            kind == RunKind::Monitor || input["run_in_background"] == true, at);
    }

    fn start(&mut self, id: &str, kind: RunKind, command: &str, description: Option<String>, background: bool, at: &str) {
        if self.runs.iter().any(|r| r.id == id) {
            return;
        }
        self.runs.push(Run {
            id: id.to_string(),
            task_id: None,
            kind,
            description,
            command: clip(command, COMMAND_CHARS),
            background,
            started_at: at.to_string(),
            ended_at: None,
            state: RunState::Running,
            exit_code: None,
            output_path: None,
            last_event: None,
            progress: None,
            waiting: None,
            feed: None,
        });
    }

    fn result(&mut self, block: &Value, meta: &Value, at: &str) {
        let Some(id) = block["tool_use_id"].as_str() else { return };
        let Some(run) = self.runs.iter_mut().find(|r| r.id == id) else { return };
        if !run.running() && !self.inferred.remove(id) {
            return;
        }
        let content = result_text(&block["content"]);
        // A background shell (asked for, or moved there by its timeout) and a
        // monitor run on as tasks; their results only say so.
        let task = meta["backgroundTaskId"].as_str().or_else(|| meta["taskId"].as_str());
        if let Some(task) = task.filter(|_| block["is_error"] != true) {
            run.state = RunState::Running;
            run.ended_at = None;
            run.background = true;
            run.task_id = Some(task.to_string());
            run.output_path = meta["backgroundOutputPath"]
                .as_str()
                .map(str::to_string)
                .or_else(|| written_to(&content));
            return;
        }
        if meta["interrupted"] == true {
            run.end(RunState::Stopped, None, at);
        } else if block["is_error"] == true {
            // "Exit code N" leads a failed command's result; any other error
            // (a refused permission, a sandbox error) means it did not run to
            // an exit.
            match exit_code_prefix(&content) {
                Some(code) => run.end(RunState::Failed, Some(code), at),
                None => run.end(RunState::Stopped, None, at),
            }
        } else {
            run.end(RunState::Done, Some(0), at);
        }
    }

    fn user_text(&mut self, text: &str, at: &str) {
        let text = text.trim_start();
        if text.starts_with("[Request interrupted by user") {
            for run in self.runs.iter_mut().filter(|r| r.running() && !r.background) {
                run.end(RunState::Stopped, None, at);
            }
        } else if text.starts_with("<task-notification>") {
            self.notification(text, at);
        }
    }

    fn notification(&mut self, text: &str, at: &str) {
        if !text.contains("<task-notification>") {
            return;
        }
        let call = tag(text, "tool-use-id");
        let tasks = tags(text, "task-id");
        let status = tag(text, "status");
        let summary = tag(text, "summary").unwrap_or_default();
        for run in self.runs.iter_mut() {
            let matches = call.as_deref() == Some(run.id.as_str())
                || run.task_id.as_ref().is_some_and(|t| tasks.iter().any(|x| x == t));
            if !matches {
                continue;
            }
            let Some(status) = status.as_deref() else {
                // A monitor's event: it keeps running.
                if let Some(event) = tag(text, "event") {
                    run.last_event = Some(clip(&event, EVENT_CHARS));
                }
                continue;
            };
            if !run.running() && !self.inferred.contains(&run.id) {
                continue;
            }
            self.inferred.remove(&run.id);
            let code = exit_code_in(&summary);
            match status {
                "completed" if code.is_none_or(|c| c == 0) => run.end(RunState::Done, code, at),
                "completed" | "failed" => run.end(RunState::Failed, code, at),
                // `killed`, `stopped` (left behind by a harness that exited)
                // and anything newer.
                _ => run.end(RunState::Stopped, None, at),
            }
        }
    }

    /// Forget foreground commands that ended quickly, which are never listed,
    /// then the oldest ended runs past `KEPT`.
    fn prune(&mut self) {
        self.runs.retain(|r| r.running() || r.background || lasted(r));
        while self.runs.len() > KEPT {
            let Some(i) = self.runs.iter().position(|r| !r.running()) else { break };
            self.runs.remove(i);
        }
        let runs = &self.runs;
        self.inferred.retain(|id| runs.iter().any(|r| &r.id == id));
    }

    /// Whether a running background shell has an output file to check, which
    /// is when looking up the files processes write is worth it.
    pub fn watches_output(&self) -> bool {
        self.runs.iter().any(|r| r.running() && r.kind == RunKind::Shell && r.output_path.is_some())
    }

    /// The runs to list: every running one, newest first, then those that
    /// ended in the last half hour, most recent first. A foreground command
    /// that ended within seconds is left out.
    pub fn shown(&mut self, live: &Liveness, now: SystemTime) -> Vec<Run> {
        let now_ms = chrono::DateTime::<chrono::Utc>::from(now).timestamp_millis();
        // The transcript's own form, so ended times compare alike.
        let now_text = chrono::DateTime::<chrono::Utc>::from(now).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut writing_ids = HashSet::new();
        for run in self.runs.iter_mut().filter(|r| r.running()) {
            let started = millis(&run.started_at);
            let orphaned = !live.harness_alive
                || matches!((started, live.harness_started_ms), (Some(s), Some(h)) if s + CLOCK_SLACK_MS < h as i64);
            let unwritten = match (&run.output_path, &live.writing) {
                (Some(path), Some(writing)) if run.kind == RunKind::Shell => {
                    // The kernel names files by their real path; the
                    // transcript may name one through a link (`/tmp`).
                    let real = std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
                    if writing.contains(&real) || writing.contains(Path::new(path)) {
                        writing_ids.insert(run.id.clone());
                        false
                    } else {
                        let first = *self.unwritten.entry(run.id.clone()).or_insert(now);
                        now.duration_since(first).unwrap_or_default() >= GRACE
                    }
                }
                _ => false,
            };
            if orphaned || unwritten {
                run.end(RunState::Stopped, None, &now_text);
                self.inferred.insert(run.id.clone());
            }
        }
        // Only running shells nobody writes for keep their clock.
        let runs = &self.runs;
        self.unwritten.retain(|id, _| !writing_ids.contains(id) && runs.iter().any(|r| &r.id == id && r.running()));

        let mut running: Vec<&Run> = self.runs.iter().filter(|r| r.running()).collect();
        running.sort_by_key(|r| std::cmp::Reverse(millis(&r.started_at)));
        let mut ended: Vec<&Run> = self
            .runs
            .iter()
            .filter(|r| !r.running())
            .filter(|r| {
                let end = r.ended_at.as_deref().and_then(millis).or_else(|| millis(&r.started_at));
                let recent = end.is_some_and(|e| now_ms - e <= RECENT_SECS * 1000);
                recent && (r.background || lasted(r))
            })
            .collect();
        ended.sort_by_key(|r| std::cmp::Reverse(r.ended_at.as_deref().and_then(millis)));
        running.into_iter().chain(ended).take(SHOWN).cloned().collect()
    }
}

/// The last line with a letter or digit that a run's output file holds, for
/// the session on screen; none when no line has one. Only a task output file
/// (`tasks/<id>.output`) is read.
pub fn last_output_line(path: &Path) -> Option<String> {
    let is_task_output = path.extension().is_some_and(|e| e == "output")
        && path.parent().and_then(Path::file_name).is_some_and(|d| d == "tasks");
    if !is_task_output {
        return None;
    }
    let (lines, _) = super::tail_lines(path, 16 * 1024)?;
    lines
        .iter()
        .rev()
        // A line ending in CRLF keeps its `\r`; one redrawn with bare `\r`s
        // shows its last segment.
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .map(|l| strip_escapes(l.rsplit('\r').next().unwrap_or(l)))
        // The end of a JSON value or a shell block says nothing on its own.
        .find(|l| l.chars().any(char::is_alphanumeric))
        .map(|l| clip(l.trim(), EVENT_CHARS))
}

/// Text without terminal escape sequences or other control characters.
fn strip_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            match chars.peek() {
                // CSI: parameters, then a final byte in @..~.
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // OSC: up to BEL or ST.
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' || (c == '\u{1b}' && chars.peek() == Some(&'\\')) {
                            if c == '\u{1b}' {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                _ => {
                    chars.next();
                }
            }
        } else if !c.is_control() || c == '\t' {
            out.push(c);
        }
    }
    out
}

/// Whether an ended run took at least `QUICK_SECS`.
fn lasted(run: &Run) -> bool {
    match (millis(&run.started_at), run.ended_at.as_deref().and_then(millis)) {
        (Some(s), Some(e)) => e - s >= QUICK_SECS * 1000,
        _ => false,
    }
}

fn text_field(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// A tool result's text, whether it is a string or text blocks.
fn result_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// The output file named in a background result's text, for transcripts
/// written before Claude Code recorded `backgroundOutputPath`.
fn written_to(content: &str) -> Option<String> {
    let rest = content.split("Output is being written to: ").nth(1)?;
    let path = rest.split_whitespace().next()?.trim_end_matches('.');
    (!path.is_empty()).then(|| path.to_string())
}

/// `Exit code N` at the start of a failed command's result.
fn exit_code_prefix(content: &str) -> Option<i32> {
    let rest = content.trim_start().strip_prefix("Exit code ")?;
    rest.split(|c: char| !c.is_ascii_digit() && c != '-').next()?.parse().ok()
}

/// `exit code N` anywhere in a task notification's summary.
fn exit_code_in(summary: &str) -> Option<i32> {
    let rest = summary.split("exit code ").nth(1)?;
    rest.split(|c: char| !c.is_ascii_digit() && c != '-').next()?.parse().ok()
}

fn tag(text: &str, name: &str) -> Option<String> {
    tags(text, name).into_iter().next()
}

fn tags(text: &str, name: &str) -> Vec<String> {
    let open = format!("<{}>", name);
    let close = format!("</{}>", name);
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(&open) {
        let after = &rest[start + open.len()..];
        let Some(end) = after.find(&close) else { break };
        out.push(after[..end].trim().to_string());
        rest = &after[end + close.len()..];
    }
    out
}

fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max - 1).collect();
    out.push('…');
    out
}

fn millis(rfc3339: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(rfc3339).ok().map(|t| t.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::Instant;

    const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/status/shell-runs.jsonl");

    /// A transcript file, removed with its directory when dropped.
    struct Transcript(PathBuf);

    impl Transcript {
        fn new(text: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("twapp-runs-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("t.jsonl"), text).unwrap();
            Transcript(dir.join("t.jsonl"))
        }

        fn append(&self, text: &str) {
            std::fs::OpenOptions::new().append(true).open(&self.0).unwrap().write_all(text.as_bytes()).unwrap();
        }
    }

    impl Drop for Transcript {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    /// Just after the fixture's last record.
    fn fixture_now() -> SystemTime {
        chrono::DateTime::parse_from_rfc3339("2099-01-01T09:20:00Z").unwrap().into()
    }

    fn alive() -> Liveness {
        Liveness { harness_alive: true, harness_started_ms: None, writing: None }
    }

    #[test]
    fn codex_calls_are_matched_once_and_interruption_clears_pending_commands() {
        let fixture = include_str!("../../tests/fixtures/status/codex-commands.jsonl");
        let mut lines = fixture.split_inclusive('\n');
        let transcript = Transcript::new(lines.next().unwrap());
        let mut reader = RunsReader::default();
        reader.read(&transcript.0);
        let first = reader.shown(&alive(), fixture_now());
        assert_eq!(first[0].command, "make check");
        assert_eq!(first[0].state, RunState::Running);
        let rest = lines.collect::<String>();
        let (before_retry, retry) = rest.split_at(rest.find(r#"{"timestamp":"2099-01-01T09:12:20Z"#).unwrap());
        transcript.append(before_retry);
        reader.read(&transcript.0);
        assert!(reader.shown(&alive(), fixture_now()).iter().any(|r| r.id == "test" && r.running()));
        transcript.append(retry);
        reader.read(&transcript.0);
        let listed = reader.shown(&alive(), fixture_now());
        assert_eq!(listed.len(), 3);
        assert_eq!(listed[0].state, RunState::Done);
        assert_eq!(listed[0].command, "make test");
        assert_eq!(listed[1].state, RunState::Stopped);
        assert_eq!(listed[2].state, RunState::Failed);
        assert_eq!(listed[2].exit_code, Some(1));
    }

    #[test]
    fn a_resumed_codex_thread_does_not_keep_a_previous_process_alive() {
        let fixture = include_str!("../../tests/fixtures/status/codex-commands.jsonl");
        let transcript = Transcript::new(fixture.split_inclusive('\n').next().unwrap());
        let mut reader = RunsReader::default();
        reader.read(&transcript.0);
        reader.reconcile_codex(fixture_now(), |_| false);
        assert!(reader.shown(&alive(), fixture_now()).iter().all(|r| !r.running()));
    }

    fn read_fixture() -> (Transcript, RunsReader) {
        let t = Transcript::new(&std::fs::read_to_string(FIXTURE).unwrap());
        let mut reader = RunsReader::default();
        reader.read(&t.0);
        (t, reader)
    }

    fn find<'a>(runs: &'a [Run], id: &str) -> &'a Run {
        runs.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("no run {}", id))
    }

    #[test]
    fn running_finished_and_failed_runs_from_a_transcript() {
        let (_t, mut reader) = read_fixture();
        let runs = reader.shown(&alive(), fixture_now());

        // The foreground call with no result yet.
        let fg = find(&runs, "toolu_fg_running");
        assert_eq!(fg.state, RunState::Running);
        assert!(!fg.background);
        assert_eq!(fg.description.as_deref(), Some("Run the unit tests"));

        // A background shell still running, with its output file.
        let bg = find(&runs, "toolu_bg_running");
        assert_eq!(bg.state, RunState::Running);
        assert!(bg.background);
        assert_eq!(bg.task_id.as_deref(), Some("bwatch001"));
        assert_eq!(bg.output_path.as_deref(), Some("/private/tmp/claude-501/-p/s1/tasks/bwatch001.output"));

        // A background shell whose notification says it failed.
        let failed = find(&runs, "toolu_bg_failed");
        assert_eq!(failed.state, RunState::Failed);
        assert_eq!(failed.exit_code, Some(1));
        assert_eq!(failed.ended_at.as_deref(), Some("2099-01-01T09:12:00.000Z"));

        // A foreground command that ran long and exited 2.
        let slow = find(&runs, "toolu_fg_slow_failed");
        assert_eq!((slow.state, slow.exit_code), (RunState::Failed, Some(2)));

        // Running ones come first, newest first.
        assert!(runs[0].state == RunState::Running && runs[1].state == RunState::Running);
        assert!(runs[0].started_at > runs[1].started_at);
    }

    #[test]
    fn quick_and_refused_foreground_calls_are_not_listed() {
        let (_t, mut reader) = read_fixture();
        let runs = reader.shown(&alive(), fixture_now());
        assert!(runs.iter().all(|r| r.id != "toolu_fg_quick"));
        assert!(runs.iter().all(|r| r.id != "toolu_fg_denied"));
        // Other tools are not runs.
        assert!(runs.iter().all(|r| r.id != "toolu_read"));
    }

    #[test]
    fn monitors_keep_their_latest_event_and_end_with_their_stream() {
        let (_t, mut reader) = read_fixture();
        let runs = reader.shown(&alive(), fixture_now());
        let monitor = find(&runs, "toolu_monitor");
        assert_eq!(monitor.kind, RunKind::Monitor);
        assert_eq!(monitor.state, RunState::Done);
        assert_eq!(monitor.last_event.as_deref(), Some("09:15:01Z apply finished: success"));
        assert_eq!(monitor.command, "gh run watch 9123 --exit-status");
    }

    #[test]
    fn killed_interrupted_and_orphaned_runs_are_stopped() {
        let (_t, mut reader) = read_fixture();
        let runs = reader.shown(&alive(), fixture_now());
        assert_eq!(find(&runs, "toolu_bg_killed").state, RunState::Stopped);
        assert_eq!(find(&runs, "toolu_fg_interrupted").state, RunState::Stopped);
        // One notification names two tasks left behind by an earlier process.
        assert_eq!(find(&runs, "toolu_orphan_a").state, RunState::Stopped);
        assert_eq!(find(&runs, "toolu_orphan_b").state, RunState::Stopped);
    }

    #[test]
    fn a_harness_that_exited_or_restarted_leaves_nothing_running() {
        let (_t, mut reader) = read_fixture();
        let gone = Liveness { harness_alive: false, ..alive() };
        assert!(reader.shown(&gone, fixture_now()).iter().all(|r| r.state != RunState::Running));

        let (_t, mut reader) = read_fixture();
        // A harness started after both running calls began did not start them.
        let restarted = Liveness {
            harness_started_ms: Some(millis("2099-01-01T09:19:00Z").unwrap() as u64),
            ..alive()
        };
        let runs = reader.shown(&restarted, fixture_now());
        assert_eq!(find(&runs, "toolu_bg_running").state, RunState::Stopped);
    }

    #[test]
    fn a_background_shell_nobody_writes_for_long_is_stopped() {
        let (_t, mut reader) = read_fixture();
        let path = PathBuf::from("/private/tmp/claude-501/-p/s1/tasks/bwatch001.output");
        let writing = Liveness { writing: Some([path].into_iter().collect()), ..alive() };
        assert_eq!(find(&reader.shown(&writing, fixture_now()), "toolu_bg_running").state, RunState::Running);

        // Unwritten, it still runs through the grace.
        let unwritten = Liveness { writing: Some(HashSet::new()), ..alive() };
        assert_eq!(find(&reader.shown(&unwritten, fixture_now()), "toolu_bg_running").state, RunState::Running);
        let almost = fixture_now() + GRACE - Duration::from_secs(1);
        assert_eq!(find(&reader.shown(&unwritten, almost), "toolu_bg_running").state, RunState::Running);
        // Past it, it is stopped, at the time it was found so.
        let run = find(&reader.shown(&unwritten, fixture_now() + GRACE), "toolu_bg_running").clone();
        assert_eq!((run.state, run.ended_at.as_deref()), (RunState::Stopped, Some("2099-01-01T09:20:10.000Z")));
    }

    #[test]
    fn an_output_file_named_through_a_link_is_matched_by_its_real_path() {
        let dir = std::env::temp_dir().join(format!("twapp-runs-link-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("real/tasks")).unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
        std::fs::write(dir.join("real/tasks/b1.output"), "").unwrap();
        let named = dir.join("link/tasks/b1.output");
        let t = Transcript::new(&format!(
            concat!(
                r#"{{"type":"assistant","timestamp":"2099-01-01T09:18:00.000Z","message":{{"content":[{{"type":"tool_use","id":"toolu_bg","name":"Bash","input":{{"command":"sleep 600","run_in_background":true}}}}]}}}}"#,
                "\n",
                r#"{{"type":"user","timestamp":"2099-01-01T09:18:01.000Z","message":{{"content":[{{"type":"tool_result","tool_use_id":"toolu_bg","content":"running","is_error":false}}]}},"toolUseResult":{{"backgroundTaskId":"b1","backgroundOutputPath":"{}"}}}}"#,
                "\n"
            ),
            named.display()
        ));
        let mut reader = RunsReader::default();
        reader.read(&t.0);
        let real = dir.join("real/tasks/b1.output").canonicalize().unwrap();
        let writing = Liveness { writing: Some([real].into_iter().collect()), ..alive() };
        reader.shown(&writing, fixture_now());
        assert_eq!(find(&reader.shown(&writing, fixture_now() + GRACE), "toolu_bg").state, RunState::Running);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_shell_written_again_restarts_its_grace() {
        let (_t, mut reader) = read_fixture();
        let path = PathBuf::from("/private/tmp/claude-501/-p/s1/tasks/bwatch001.output");
        let unwritten = Liveness { writing: Some(HashSet::new()), ..alive() };
        let writing = Liveness { writing: Some([path].into_iter().collect()), ..alive() };
        reader.shown(&unwritten, fixture_now());
        reader.shown(&writing, fixture_now() + GRACE / 2);
        let later = fixture_now() + GRACE + Duration::from_secs(1);
        assert_eq!(find(&reader.shown(&unwritten, later), "toolu_bg_running").state, RunState::Running);
    }

    #[test]
    fn a_record_arriving_after_an_inferred_stop_still_ends_the_run() {
        let (t, mut reader) = read_fixture();
        let unwritten = Liveness { writing: Some(HashSet::new()), ..alive() };
        reader.shown(&unwritten, fixture_now());
        reader.shown(&unwritten, fixture_now() + GRACE);
        t.append(concat!(
            r#"{"type":"queue-operation","operation":"enqueue","timestamp":"2099-01-01T09:19:30.000Z","content":"<task-notification>\n<task-id>bwatch001</task-id>\n<tool-use-id>toolu_bg_running</tool-use-id>\n<status>completed</status>\n<summary>Background command \"Watch the deploy\" completed (exit code 0)</summary>\n</task-notification>"}"#,
            "\n"
        ));
        reader.read(&t.0);
        let run = find(&reader.shown(&alive(), fixture_now()), "toolu_bg_running").clone();
        assert_eq!((run.state, run.exit_code), (RunState::Done, Some(0)));
    }

    #[test]
    fn a_result_arriving_after_an_inferred_stop_still_ends_the_call() {
        let (t, mut reader) = read_fixture();
        // One poll that could not find the harness stops every running call.
        let gone = Liveness { harness_alive: false, ..alive() };
        assert_eq!(find(&reader.shown(&gone, fixture_now()), "toolu_fg_running").state, RunState::Stopped);
        t.append(concat!(
            r#"{"type":"user","timestamp":"2099-01-01T09:19:40.000Z","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_fg_running","content":"Exit code 1\nFAIL src/a.test.ts","is_error":true}]},"toolUseResult":"Error: Exit code 1"}"#,
            "\n"
        ));
        reader.read(&t.0);
        let run = find(&reader.shown(&alive(), fixture_now()), "toolu_fg_running").clone();
        assert_eq!((run.state, run.exit_code), (RunState::Failed, Some(1)));
        assert_eq!(run.ended_at.as_deref(), Some("2099-01-01T09:19:40.000Z"));
    }

    #[test]
    fn later_reads_take_only_new_lines_and_a_replaced_file_is_read_afresh() {
        let t = Transcript::new("");
        let mut reader = RunsReader::default();
        reader.read(&t.0);
        assert!(reader.shown(&alive(), fixture_now()).is_empty());

        t.append(concat!(
            r#"{"type":"assistant","timestamp":"2099-01-01T09:18:00.000Z","message":{"content":[{"type":"tool_use","id":"toolu_new","name":"Bash","input":{"command":"sleep 60","description":"Wait a minute"}}]}}"#,
            "\n"
        ));
        // A line still being written is not read yet.
        t.append(r#"{"type":"user","timestamp":"2099-01-01T09:19:00.000Z","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_new","#);
        reader.read(&t.0);
        assert_eq!(find(&reader.shown(&alive(), fixture_now()), "toolu_new").state, RunState::Running);

        t.append(concat!(r#""content":"done","is_error":false}]},"toolUseResult":{"stdout":"done"}}"#, "\n"));
        reader.read(&t.0);
        let run = find(&reader.shown(&alive(), fixture_now()), "toolu_new").clone();
        assert_eq!(run.state, RunState::Done);

        std::fs::remove_file(&t.0).unwrap();
        std::fs::write(&t.0, "").unwrap();
        reader.read(&t.0);
        assert!(reader.shown(&alive(), fixture_now()).is_empty());
    }

    #[test]
    fn a_notification_whose_brackets_are_escaped_still_ends_its_task() {
        let t = Transcript::new(concat!(
            r#"{"type":"assistant","timestamp":"2099-01-01T09:18:00.000Z","message":{"content":[{"type":"tool_use","id":"toolu_ci","name":"Bash","input":{"command":"gh pr checks 1 --watch","run_in_background":true}}]}}"#,
            "\n",
            r#"{"type":"user","timestamp":"2099-01-01T09:18:01.000Z","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_ci","content":"Command running in background with ID: bci.","is_error":false}]},"toolUseResult":{"backgroundTaskId":"bci"}}"#,
            "\n",
            r#"{"type":"queue-operation","operation":"enqueue","timestamp":"2099-01-01T09:19:00.000Z","content":"\u003ctask-notification\u003e\n\u003ctask-id\u003ebci\u003c/task-id\u003e\n\u003cstatus\u003efailed\u003c/status\u003e\n\u003csummary\u003eBackground command \"x\" failed with exit code 1\u003c/summary\u003e\n\u003c/task-notification\u003e"}"#,
            "\n"
        ));
        let mut reader = RunsReader::default();
        reader.read(&t.0);
        let run = find(&reader.shown(&alive(), fixture_now()), "toolu_ci").clone();
        assert_eq!((run.state, run.exit_code), (RunState::Failed, Some(1)));
    }

    #[test]
    fn sidechain_calls_belong_to_subagents() {
        let t = Transcript::new(concat!(
            r#"{"type":"assistant","isSidechain":true,"timestamp":"2099-01-01T09:18:00.000Z","message":{"content":[{"type":"tool_use","id":"toolu_side","name":"Bash","input":{"command":"ls"}}]}}"#,
            "\n"
        ));
        let mut reader = RunsReader::default();
        reader.read(&t.0);
        assert!(reader.shown(&alive(), fixture_now()).is_empty());
    }

    #[test]
    fn output_lines_lose_escapes_and_only_task_files_are_read() {
        let dir = std::env::temp_dir().join(format!("twapp-run-output-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("tasks")).unwrap();
        let file = dir.join("tasks/b1.output");
        std::fs::write(&file, "first\n\u{1b}[32m  run in_progress...\u{1b}[0m\rapply 3 of 5 \u{1b}]0;title\u{7}tasks\n\n").unwrap();
        assert_eq!(last_output_line(&file).as_deref(), Some("apply 3 of 5 tasks"));
        let crlf = dir.join("tasks/b2.output");
        std::fs::write(&crlf, "first\r\nsecond\r\n").unwrap();
        assert_eq!(last_output_line(&crlf).as_deref(), Some("second"));
        let json = dir.join("tasks/b3.output");
        std::fs::write(&json, "{\n  \"rows\": 12\n}\n").unwrap();
        assert_eq!(last_output_line(&json).as_deref(), Some("\"rows\": 12"));
        std::fs::write(&json, "{\n}\n").unwrap();
        assert_eq!(last_output_line(&json), None);
        let other = dir.join("notes.txt");
        std::fs::write(&other, "secret\n").unwrap();
        assert_eq!(last_output_line(&other), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exit_codes_and_older_output_paths() {
        assert_eq!(exit_code_prefix("Exit code 134\nUnhandled exception"), Some(134));
        assert_eq!(exit_code_prefix("Permission for this action was denied"), None);
        assert_eq!(exit_code_in("Background command \"x\" failed with exit code 1"), Some(1));
        assert_eq!(exit_code_in("Monitor \"x\" stream ended"), None);
        assert_eq!(
            written_to("Command running in background with ID: b1. Output is being written to: /tmp/x/tasks/b1.output. You will be notified"),
            Some("/tmp/x/tasks/b1.output".into())
        );
    }

    /// `TWAPP_LIVE_TRANSCRIPT=<session.jsonl> cargo test live_runs -- --ignored --nocapture`
    /// lists a real session's runs.
    #[test]
    #[ignore]
    fn live_runs() {
        let path = PathBuf::from(std::env::var("TWAPP_LIVE_TRANSCRIPT").expect("TWAPP_LIVE_TRANSCRIPT"));
        let mut reader = RunsReader::default();
        let started = Instant::now();
        reader.read(&path);
        println!("read in {:?}, {} runs remembered", started.elapsed(), reader.runs.len());
        for run in &reader.runs {
            println!("  remembered {:?} {:?} bg={} {:?}", run.state, run.exit_code, run.background, run.description);
        }
        for run in reader.shown(&alive(), SystemTime::now()) {
            println!("{:?} {:?} {:?} {}", run.state, run.exit_code, run.description, run.command);
            if let Some(line) = run.output_path.as_deref().and_then(|p| last_output_line(Path::new(p))) {
                println!("  last line: {}", line);
            }
        }
    }
}
