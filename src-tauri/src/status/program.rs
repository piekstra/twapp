//! OSC 7501, the Program Status Protocol (revision 0.4,
//! https://www.superlogical.com/rex/docs/build/program-status): a program
//! tells its terminal what it is doing as records, each a state with an
//! optional id, kind, progress, app, title and message.
//!
//! The harnesses use it: Codex reports unasked, and Claude Code reports once
//! the terminal answers its `OSC 7501 ; ?` query. Command-line programs run
//! in a shell tab report the same way. `parse` reads one sequence's payload;
//! `Records` keeps a terminal's records as the protocol says a terminal does.

use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;

use super::runs::{Run, RunKind, RunState};

/// The reply that tells a program the terminal supports the protocol, with
/// the states and kinds every revision defines.
pub const QUERY_REPLY: &[u8] = b"\x1b]7501;?\x1b\\";

const MAX_KEY: usize = 16;
const MAX_MSG: usize = 2048;
const MAX_MSG_ENCODED: usize = 2732;
const MAX_TITLE: usize = 192;
const MAX_TITLE_ENCODED: usize = 256;
const MAX_ID: usize = 128;
const MAX_DEPTH: usize = 8;
/// The protocol lets a terminal keep at least 64 records and at most 256.
const MAX_RECORDS: usize = 64;
/// How long a finished record of a program in a shell tab stays listed.
const ENDED_KEEP_SECS: u64 = 30 * 60;
/// The least time between two answers to a terminal's queries. A program
/// sends one query when it starts; output that repeats the sequence (a file
/// printed with `cat`) gets an answer at most this often.
const ANSWER_EVERY: Duration = Duration::from_millis(250);

/// Decides when a terminal answers `OSC 7501 ; ?`: once for the queries in
/// one chunk of output, and not again within `ANSWER_EVERY`.
#[derive(Debug, Default)]
pub struct QueryAnswers {
    last: Option<Instant>,
}

impl QueryAnswers {
    /// Whether to answer, given how many queries a chunk carried.
    pub fn due(&mut self, queries: usize, now: Instant) -> bool {
        if queries == 0 || self.last.is_some_and(|l| now.duration_since(l) < ANSWER_EVERY) {
            return false;
        }
        self.last = Some(now);
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PState {
    Idle,
    Working,
    Done,
    Blocked,
    Error,
}

/// One report, already checked against the protocol's rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Report {
    /// Replaces the record `id` ("" is the root).
    Set {
        state: PState,
        id: String,
        kind: Option<String>,
        progress: Option<u8>,
        app: Option<String>,
        title: Option<String>,
        msg: Option<String>,
    },
    /// Removes the record `id` and every record beneath it; "" removes all.
    Clear { id: String },
}

/// What an `OSC 7501` sequence carried: a report, or the query a program
/// sends to learn whether the terminal supports the protocol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    Query,
    Report(Report),
}

/// Reads the payload after `7501;`. `None` means the sequence is ignored, as
/// the protocol asks for a report that breaks one of its rules.
pub fn parse(payload: &str) -> Option<Parsed> {
    if payload.trim_start().starts_with('?') {
        return Some(Parsed::Query);
    }
    let mut pairs: BTreeMap<&str, &str> = BTreeMap::new();
    for pair in payload.split(':') {
        // A malformed pair is skipped; the rest still count.
        let Some((key, value)) = pair.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        if key.len() > MAX_KEY {
            return None;
        }
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_lowercase()) {
            continue;
        }
        if !value.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.,+/=-".contains(&b)) {
            continue;
        }
        pairs.insert(key, value);
    }
    let id = pairs.get("id").copied().unwrap_or("");
    if !id.is_empty() && !valid_id(id) {
        return None;
    }
    let state = match pairs.get("state").copied()? {
        "clear" => return Some(Parsed::Report(Report::Clear { id: id.to_string() })),
        "idle" => PState::Idle,
        "working" => PState::Working,
        "done" => PState::Done,
        "blocked" => PState::Blocked,
        "error" => PState::Error,
        _ => return None,
    };
    let kind = pairs
        .get("kind")
        .filter(|_| state == PState::Blocked)
        .filter(|k| matches!(**k, "permission" | "question" | "auth"))
        .map(|k| k.to_string());
    let progress = pairs
        .get("progress")
        .filter(|_| matches!(state, PState::Working | PState::Blocked))
        .and_then(|p| p.parse::<u8>().ok())
        .filter(|p| *p <= 100);
    let app = pairs.get("app").filter(|a| valid_name(a)).map(|a| a.to_string());
    let title = text(pairs.get("title").copied(), MAX_TITLE_ENCODED, MAX_TITLE)?;
    let msg = text(pairs.get("msg").copied(), MAX_MSG_ENCODED, MAX_MSG)?;
    Some(Parsed::Report(Report::Set { state, id: id.to_string(), kind, progress, app, title, msg }))
}

/// Decodes a base64 text value. `Some(None)` when absent or empty; `None`
/// when it breaks a rule, which discards the whole report.
fn text(value: Option<&str>, max_encoded: usize, max_decoded: usize) -> Option<Option<String>> {
    let Some(value) = value.filter(|v| !v.is_empty()) else { return Some(None) };
    if value.len() > max_encoded {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(value.trim_end_matches('='))
        .ok()?;
    let s = String::from_utf8(bytes).ok()?;
    if s.len() > max_decoded || s.chars().any(|c| (c as u32) < 0x20 || (0x7f..=0x9f).contains(&(c as u32))) {
        return None;
    }
    // Shown as text, so nothing in it may reorder what is displayed.
    let s: String = s.chars().filter(|c| !matches!(*c as u32, 0x202a..=0x202e | 0x2066..=0x2069)).collect();
    Some((!s.is_empty()).then_some(s))
}

fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
}

fn valid_id(id: &str) -> bool {
    id.len() <= MAX_ID && id.split('/').count() <= MAX_DEPTH && id.split('/').all(valid_name)
}

/// One record as the terminal keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub id: String,
    pub state: PState,
    pub kind: Option<String>,
    pub progress: Option<u8>,
    /// The record's own app, or its nearest ancestor's.
    pub app: Option<String>,
    pub title: Option<String>,
    pub msg: Option<String>,
    /// When the record was first reported, and when it last changed.
    pub since: SystemTime,
    pub updated: SystemTime,
    /// When it went to done, error or idle.
    pub ended: Option<SystemTime>,
}

/// A terminal's records.
#[derive(Debug, Default)]
pub struct Records {
    records: BTreeMap<String, Record>,
}

impl Records {
    pub fn apply(&mut self, report: Report, now: SystemTime) {
        match report {
            Report::Clear { id } => {
                self.records.retain(|k, _| !(id.is_empty() || *k == id || k.starts_with(&format!("{id}/"))));
            }
            Report::Set { state, id, kind, progress, app, title, msg } => {
                let app = app.or_else(|| self.inherited_app(&id));
                // A report after the record ended starts a new run of the
                // program: the same tool started again later in the tab.
                let prev = self.records.get(&id).filter(|r| r.ended.is_none());
                let since = prev.map(|r| r.since).unwrap_or(now);
                let live = matches!(state, PState::Working | PState::Blocked);
                let ended = (!live).then_some(now);
                self.records.insert(id.clone(), Record { id: id.clone(), state, kind, progress, app, title, msg, since, updated: now, ended });
                // Over the cap, an ended record goes before a live one, the
                // least recently updated first, a child before the root, and
                // never the one just reported.
                while self.records.len() > MAX_RECORDS {
                    let Some(gone) = self
                        .records
                        .values()
                        .filter(|r| r.id != id)
                        .min_by_key(|r| (r.ended.is_none(), r.updated, r.id.is_empty()))
                        .map(|r| r.id.clone())
                    else {
                        break;
                    };
                    self.records.remove(&gone);
                }
            }
        }
    }

    fn inherited_app(&self, id: &str) -> Option<String> {
        let mut at = id;
        while !at.is_empty() {
            at = at.rfind('/').map(|i| &at[..i]).unwrap_or("");
            if let Some(app) = self.records.get(at).and_then(|r| r.app.clone()) {
                return Some(app);
            }
        }
        None
    }

    /// Drops the working and blocked records, as a terminal does when the
    /// program that sent them exits. Done, error and idle records stay, and
    /// so does a record reported at or after `seen`: the process table that
    /// found the program gone was read then, so it says nothing about a
    /// program that started and reported since.
    pub fn drop_live(&mut self, seen: SystemTime) {
        self.records.retain(|_, r| !matches!(r.state, PState::Working | PState::Blocked) || r.updated >= seen);
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The record a harness waits with: the root when it is blocked, else
    /// any blocked record.
    pub fn blocked(&self) -> Option<&Record> {
        let mut blocked = self.records.values().filter(|r| r.state == PState::Blocked);
        let first = blocked.next()?;
        Some(if first.id.is_empty() { first } else { self.records.get("").filter(|r| r.state == PState::Blocked).unwrap_or(first) })
    }

    pub fn any_working(&self) -> bool {
        self.records.values().any(|r| r.state == PState::Working)
    }

    /// The records of programs in a shell tab, as runs: live ones, and ended
    /// ones for half an hour.
    pub fn runs(&self, tab: &str, now: SystemTime) -> Vec<Run> {
        self.records
            .values()
            .filter(|r| r.ended.is_none_or(|e| now.duration_since(e).map(|d| d.as_secs() < ENDED_KEEP_SECS).unwrap_or(true)))
            .map(|r| {
                let app = r.app.clone().unwrap_or_else(|| "program".into());
                Run {
                    // The root is named by its app, a child by its id; `#` and
                    // `:` keep a root `mup` apart from a child `mup`.
                    id: if r.id.is_empty() { format!("{tab}#{app}") } else { format!("{tab}:{}", r.id) },
                    task_id: None,
                    kind: RunKind::Program,
                    description: r.title.clone().or_else(|| Some(app.clone())),
                    command: app,
                    background: false,
                    started_at: stamp(r.since),
                    ended_at: r.ended.map(stamp),
                    state: match r.state {
                        PState::Working | PState::Blocked => RunState::Running,
                        PState::Done => RunState::Done,
                        PState::Error => RunState::Failed,
                        PState::Idle => RunState::Stopped,
                    },
                    exit_code: None,
                    output_path: None,
                    last_event: r.msg.clone(),
                    progress: r.progress,
                    waiting: (r.state == PState::Blocked).then(|| r.kind.clone().unwrap_or_else(|| "input".into())),
                    feed: None,
                }
            })
            .collect()
    }
}

/// One terminal's program status: its records and when it last answered a
/// query. The main tab's tracker and each shell tab keep one.
#[derive(Debug, Default)]
pub struct ProgramStatus {
    pub records: Records,
    answers: QueryAnswers,
    queries: usize,
}

impl ProgramStatus {
    /// Takes one parsed sequence from the terminal's output.
    pub fn take(&mut self, parsed: Parsed, now: SystemTime) {
        match parsed {
            Parsed::Query => self.queries += 1,
            Parsed::Report(report) => self.records.apply(report, now),
        }
    }

    /// Ends a chunk of output: whether the terminal answers the queries it
    /// carried, with `QUERY_REPLY`.
    pub fn answer(&mut self) -> bool {
        let queries = std::mem::take(&mut self.queries);
        self.answers.due(queries, Instant::now())
    }

    /// The protocol's exit rule: working and blocked records go when the
    /// program that sent them is gone. `running` is whether it still runs in
    /// the process table read at `seen`, or `None` when the table could not
    /// be read, which says nothing.
    pub fn sweep(&mut self, running: Option<bool>, seen: SystemTime) {
        if running == Some(false) {
            self.records.drop_live(seen);
        }
    }
}

/// What one shell tab's programs report: the tab's own scanner and status.
#[derive(Debug, Default)]
pub struct TabPrograms {
    scanner: super::osc::OscScanner,
    status: ProgramStatus,
}

impl TabPrograms {
    /// Reads a chunk of the tab's output. Returns whether the terminal
    /// answers a query it carried.
    pub fn feed(&mut self, bytes: &[u8], now: SystemTime) -> bool {
        for event in self.scanner.feed(bytes) {
            if let super::osc::OscEvent::Program(parsed) = event {
                self.status.take(parsed, now);
            }
        }
        self.status.answer()
    }

    /// A program in the tab runs while the tab's shell has a process under
    /// it; a shell missing from a readable table runs nothing. `seen` is when
    /// the table was read.
    pub fn sweep(&mut self, procs: &super::proctree::ProcTable, shell: Option<u32>, seen: SystemTime) {
        let running = (!procs.is_empty()).then(|| shell.is_some_and(|pid| !procs.children(pid).is_empty()));
        self.status.sweep(running, seen);
    }

    /// The tab's programs as runs (`Records::runs`).
    pub fn runs(&self, tab: &str, now: SystemTime) -> Vec<Run> {
        self.status.records.runs(tab, now)
    }
}

fn stamp(t: SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn set(p: &str) -> Report {
        match parse(p) {
            Some(Parsed::Report(r)) => r,
            other => panic!("{p}: {other:?}"),
        }
    }

    #[test]
    fn reads_what_the_harnesses_send() {
        // Claude Code 2.1.346, once the query is answered.
        assert_eq!(
            set("state=blocked:app=claude-code:kind=permission:msg=dHJ1c3QgdGhpcyBmb2xkZXI="),
            Report::Set {
                state: PState::Blocked,
                id: String::new(),
                kind: Some("permission".into()),
                progress: None,
                app: Some("claude-code".into()),
                title: None,
                msg: Some("trust this folder".into()),
            }
        );
        // Codex 0.177.4, unasked.
        let Report::Set { id, kind, .. } = set("state=blocked:app=codex:kind=permission:id=startup/hooks") else { panic!() };
        assert_eq!((id.as_str(), kind.as_deref()), ("startup/hooks", Some("permission")));
        assert_eq!(parse("?"), Some(Parsed::Query));
    }

    #[test]
    fn follows_the_parsing_rules() {
        // Malformed pairs are skipped, unknown keys ignored, the last of a
        // repeated key wins, spaces around keys and values go.
        let Report::Set { state, progress, app, .. } = set("junk: state = working :progress=5:progress=40:color=red:app=mup") else { panic!() };
        assert_eq!((state, progress, app.as_deref()), (PState::Working, Some(40), Some("mup")));
        // Kind only with blocked; progress only with working or blocked; an
        // invalid progress or app is absent.
        let Report::Set { kind, progress, app, .. } = set("state=done:kind=permission:progress=50:app=bad app") else { panic!() };
        assert_eq!((kind, progress, app), (None, None, None));
        let Report::Set { progress, .. } = set("state=working:progress=140") else { panic!() };
        assert_eq!(progress, None);
        // A value with a byte outside the grammar is a malformed pair, skipped.
        let Report::Set { msg, .. } = set("state=working:msg=!!!") else { panic!() };
        assert_eq!(msg, None);
        // Padding is optional.
        let Report::Set { msg, .. } = set("state=working:msg=aGk") else { panic!() };
        assert_eq!(msg.as_deref(), Some("hi"));
        // Discarded whole: no or unknown state, a bad id, bad base64, a control
        // character in decoded text, text over its limit, a key over 16 bytes.
        for p in [
            "app=x",
            "state=paused",
            "state=working:id=a//b",
            "state=working:msg=a",
            "state=working:msg=YQdi",
            &format!("state=working:title={}", base64::engine::general_purpose::STANDARD.encode("t".repeat(193))),
            "state=working:abcdefghijklmnopq=1",
        ] {
            assert_eq!(parse(p), None, "{p}");
        }
        assert_eq!(set("state=clear:id=build"), Report::Clear { id: "build".into() });
    }

    #[test]
    fn records_replace_clear_inherit_and_drop() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let mut r = Records::default();
        r.apply(set("state=working:app=mdep:title=cmVsZWFzZQ"), t0);
        r.apply(set("state=working:id=ums/gate:msg=aGk"), t0);
        r.apply(set("state=blocked:id=ums/gate:kind=permission"), t0 + Duration::from_secs(5));
        let gate = r.records.get("ums/gate").unwrap();
        assert_eq!((gate.app.as_deref(), gate.msg.as_deref(), gate.since), (Some("mdep"), None, t0));
        assert_eq!(r.blocked().map(|b| b.id.as_str()), Some("ums/gate"));
        r.apply(set("state=clear:id=ums"), t0);
        assert!(!r.records.contains_key("ums/gate") && r.records.contains_key(""));
        r.apply(set("state=blocked:id=x"), t0);
        r.apply(set("state=done:id=y"), t0);
        r.apply(set("state=blocked:id=z"), t0 + Duration::from_secs(10));
        // A process table read before z reported says nothing about z.
        r.drop_live(t0 + Duration::from_secs(5));
        assert_eq!(r.records.keys().collect::<Vec<_>>(), vec!["y", "z"]);
        r.apply(set("state=clear"), t0);
        assert!(r.is_empty());
    }

    #[test]
    fn the_cap_evicts_ended_and_stale_records_never_the_new_one() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let mut r = Records::default();
        r.apply(set("state=working:app=deploy"), t0);
        r.apply(set("state=done:id=old"), t0);
        for i in 0..MAX_RECORDS {
            r.apply(set(&format!("state=working:id=s{i:02}")), t0);
        }
        assert_eq!(r.records.len(), MAX_RECORDS);
        assert!(!r.records.contains_key("old"), "the ended record goes first");
        assert!(r.records.contains_key("") && r.records.contains_key("s63"), "the root and the newest stay");
        let runs = r.runs("tab-1", t0);
        assert!(runs.iter().any(|x| x.id == "tab-1#deploy"));
    }

    #[test]
    fn a_report_after_the_end_starts_a_new_run() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let later = t0 + Duration::from_secs(ENDED_KEEP_SECS + 600);
        let mut r = Records::default();
        r.apply(set("state=working:app=mup"), t0);
        r.apply(set("state=done:app=mup"), t0 + Duration::from_secs(60));
        // The same tool, run again much later, reports only its outcome.
        r.apply(set("state=done:app=mup"), later);
        let runs = r.runs("tab-1", later);
        assert_eq!(runs.len(), 1, "a fresh outcome is listed, not hidden as old");
        assert_eq!(runs[0].started_at, stamp(later));
        r.apply(set("state=working:app=mup"), later + Duration::from_secs(5));
        assert_eq!(r.runs("tab-1", later)[0].started_at, stamp(later + Duration::from_secs(5)));
    }

    #[test]
    fn queries_are_answered_once_per_chunk_and_not_too_often() {
        let mut a = QueryAnswers::default();
        let t = Instant::now();
        assert!(!a.due(0, t));
        assert!(a.due(1_000_000, t), "a chunk full of queries gets one answer");
        assert!(!a.due(1, t + Duration::from_millis(100)));
        assert!(a.due(1, t + Duration::from_millis(300)));
    }

    #[test]
    fn a_shell_tab_drops_live_records_only_when_its_shell_runs_nothing() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let mut tab = TabPrograms::default();
        assert!(tab.feed(b"\x1b]7501;?\x07\x1b]7501;state=working:app=mup\x07\x1b]7501;state=done:id=a\x07", t0));
        let busy = crate::status::proctree::ProcTable::parse("  10     1  100  0.0 /bin/zsh\n  11    10  100  0.0 mup\n");
        let idle = crate::status::proctree::ProcTable::parse("  10     1  100  0.0 /bin/zsh\n");
        let after = t0 + Duration::from_secs(1);
        tab.sweep(&crate::status::proctree::ProcTable::default(), Some(10), after);
        tab.sweep(&busy, Some(10), after);
        assert_eq!(tab.runs("tab-1", t0).len(), 2, "a failed ps or a busy shell keeps them");
        tab.sweep(&idle, Some(10), t0);
        assert_eq!(tab.runs("tab-1", t0).len(), 2, "a table read before the report says nothing");
        tab.sweep(&idle, Some(10), after);
        let runs = tab.runs("tab-1", t0);
        assert_eq!(runs.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["tab-1:a"]);
    }

    #[test]
    fn shell_tab_records_are_runs() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let mut r = Records::default();
        r.apply(set("state=working:app=mup:progress=40:msg=Rml4aW5nIGdo"), t0);
        let runs = r.runs("tab-1", t0);
        assert_eq!(runs.len(), 1);
        let run = &runs[0];
        assert_eq!((run.id.as_str(), run.kind, run.state, run.progress), ("tab-1#mup", RunKind::Program, RunState::Running, Some(40)));
        assert_eq!(run.last_event.as_deref(), Some("Fixing gh"));
        // A character outside base64 discards the whole report.
        assert_eq!(parse("state=blocked:app=mup:kind=permission:msg=UnVuIDMgZml4ZXM_"), None);
        r.apply(set("state=blocked:app=mup:kind=permission:msg=UnVuIDMgZml4ZXM"), t0);
        assert_eq!(r.runs("tab-1", t0)[0].waiting.as_deref(), Some("permission"));
        r.apply(set("state=done:app=mup:msg=ZG9uZQ"), t0 + Duration::from_secs(60));
        let done = &r.runs("tab-1", t0 + Duration::from_secs(60))[0];
        assert_eq!((done.state, done.ended_at.is_some()), (RunState::Done, true));
        assert!(r.runs("tab-1", t0 + Duration::from_secs(60 + ENDED_KEEP_SECS)).is_empty());
    }
}
