//! Sending a Codex session what it is owed (`cli::owed`). Once the session's
//! turn has ended, `codex queue` hands the message to its thread, which
//! starts a turn with it. The message counts as delivered only when the
//! conversation file shows it: as the user message of a turn, or in the output
//! of the `wait` when the agent read that itself.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};

use super::hub::Hub;
use crate::cli::owed::{self, About, Owed};

const TICK: Duration = Duration::from_secs(3);
/// `codex queue` writes one row; one that hangs at launch is stopped.
const QUEUE_LIMIT: Duration = Duration::from_secs(20);
/// How much of the conversation written before the message was first looked
/// at is searched too: the agent may have read a `wait` just before.
const BEFORE: u64 = 4 * 1024 * 1024;

/// The session as this needs it.
trait Session {
    /// Its turn has ended, so a message starts the next one.
    fn idle(&self) -> bool;
    /// It is idle with nothing typed in it, so a paste can be submitted.
    fn takes_paste(&self) -> bool;
    /// The conversation file of the thread its terminal shows.
    fn rollout(&self) -> Option<PathBuf>;
    fn queue(&self, thread: &str, text: &str) -> Result<(), String>;
    /// Paste the text into its terminal and press Enter.
    fn paste(&self, text: &str);
}

/// The thread id in a rollout's name, `rollout-<time>-<thread id>.jsonl`.
fn thread_of(rollout: &Path) -> Option<String> {
    let stem = rollout.file_stem()?.to_str()?;
    let id = stem.get(stem.len().checked_sub(36)?..)?;
    uuid::Uuid::parse_str(id).ok().map(|_| id.to_string())
}

/// Which of the messages the conversation shows the session has: in what a
/// user message says or what a tool gave the model. Codex also records the
/// output of a background command nobody read (`item_completed`), which is
/// no such record.
fn reached(rollout: &Path, list: &[Owed]) -> Vec<String> {
    let Some(from) = list.iter().map(|o| o.from).min() else { return Vec::new() };
    let read = || -> std::io::Result<String> {
        let mut file = std::fs::File::open(rollout)?;
        file.seek(SeekFrom::Start(from))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    let Ok(text) = read() else { return Vec::new() };
    let mut found = Vec::new();
    for line in text.lines().filter(|l| l.contains("[twapp message ")) {
        let Ok(record) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let payload = &record["payload"];
        let kind = payload["type"].as_str().unwrap_or("");
        let given = record["type"] == "response_item" && ((kind == "message" && payload["role"] == "user") || kind.ends_with("_output"));
        if given {
            found.extend(list.iter().filter(|o| line.contains(&o.marker())).map(|o| o.id.clone()));
        }
    }
    found
}

/// Whether a blocker's update is no longer news: the agent marked it seen,
/// or resolved the blocker itself.
fn dealt_with(dir: &Path, owed: &Owed) -> bool {
    use crate::cli::blockers::{self, BlockerStatus};
    let About::Blocker { id } = &owed.about else { return false };
    blockers::load(dir).iter().find(|b| b.id == *id).is_none_or(|b| match b.status {
        BlockerStatus::Waiting => true,
        BlockerStatus::Updated => false,
        BlockerStatus::Resolved => b.resolved_by_agent(),
    })
}

/// Bring what one session is owed a step further. True when what the window
/// shows may have changed.
fn step(dir: &Path, session: &dyn Session, now: DateTime<Utc>) -> Result<bool, String> {
    let mut list = owed::load(dir)?;
    if list.is_empty() {
        return Ok(false);
    }
    let rollout = session.rollout();
    if let Some(path) = rollout.as_ref().filter(|p| list.iter().any(|o| o.rollout.as_ref() != Some(*p))) {
        let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        list = owed::change(dir, |list| {
            for o in list.iter_mut().filter(|o| o.rollout.as_ref() != Some(path)) {
                // Sent to a thread the session has left: this one lacks it.
                if o.rollout.is_some() {
                    o.sent_at = None;
                }
                o.rollout = Some(path.clone());
                o.from = len.saturating_sub(BEFORE);
            }
            list.clone()
        })?;
    }
    let idle = session.idle();
    if !idle && list.iter().all(|o| o.sent_at.is_none()) {
        // The agent may still read it in this turn.
        return Ok(false);
    }
    let mut changed = false;
    let mut done = rollout.as_deref().map(|r| reached(r, &list)).unwrap_or_default();
    done.extend(list.iter().filter(|o| o.sent_at.is_none() && dealt_with(dir, o)).map(|o| o.id.clone()));
    if !done.is_empty() {
        owed::settle(dir, &done)?;
        log::info!("{} has {} message(s) it was owed", dir.display(), done.len());
        list.retain(|o| !done.contains(&o.id));
        changed = true;
    }
    // In one message: a session busy for long would otherwise take a turn
    // for each.
    let due: Vec<&Owed> = list.iter().filter(|o| o.sent_at.is_none() && owed::past(o.next_try.as_deref(), TimeDelta::zero(), now)).collect();
    if !idle || due.is_empty() {
        return Ok(changed);
    }
    let ids: Vec<String> = due.iter().map(|o| o.id.clone()).collect();
    let text = due.iter().map(|o| o.message()).collect::<Vec<_>>().join("\n\n");
    let mark = |sent: bool, error: Option<&str>| {
        owed::change(dir, |list| {
            for o in list.iter_mut().filter(|o| ids.contains(&o.id)) {
                o.sent_at = sent.then(|| now.to_rfc3339());
                o.error = error.map(str::to_string);
                if error.is_some() {
                    o.tries += 1;
                    o.next_try = Some((now + TimeDelta::seconds(30 << o.tries.min(5))).to_rfc3339());
                }
            }
        })
    };
    // Recorded first: a window that ends in between does not send it twice.
    mark(true, None)?;
    let queued = match rollout.as_deref().and_then(thread_of) {
        Some(thread) => session.queue(&thread, &text),
        None => Err("the session's Codex thread is not known yet".to_string()),
    };
    match queued {
        Ok(()) => log::info!("queued {} message(s) for {}", ids.len(), dir.display()),
        Err(e) => {
            log::warn!("codex queue for {}: {}", dir.display(), e);
            let pasted = session.takes_paste();
            if pasted {
                session.paste(&text);
            }
            mark(pasted, Some(&format!("codex queue failed: {}", e)))?;
        }
    }
    Ok(true)
}

struct Hosted<'a> {
    hub: &'a Hub,
    key: &'a str,
}

impl Session for Hosted<'_> {
    fn idle(&self) -> bool {
        self.hub.turn_ended(self.key)
    }
    fn takes_paste(&self) -> bool {
        self.hub.waits_for_input(self.key)
    }
    fn rollout(&self) -> Option<PathBuf> {
        self.hub.transcripts().into_iter().find(|(k, _)| k == self.key).and_then(|(_, t)| t).map(PathBuf::from)
    }
    fn queue(&self, thread: &str, text: &str) -> Result<(), String> {
        let mut cmd = Command::new("codex");
        cmd.args(["queue", "--thread", thread, &format!("--message={}", text)]).current_dir(self.key);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let (ok, stdout, stderr) = crate::summary::runner::run_with_timeout(cmd, "", QUEUE_LIMIT)?;
        if ok {
            return Ok(());
        }
        let said = if stderr.trim().is_empty() { stdout } else { stderr };
        Err(crate::summary::truncate_chars(said.trim(), 300))
    }
    fn paste(&self, text: &str) {
        self.hub.paste_and_submit(self.key, text);
    }
}

pub fn send_loop(hub: Arc<Hub>) {
    loop {
        std::thread::sleep(TICK);
        for key in hub.hosted_keys() {
            let dir = Path::new(&key);
            if !owed::path_in(dir).exists() || !owed::is_codex(dir) || !hub.agent_runs(&key) {
                continue;
            }
            match step(dir, &Hosted { hub: &hub, key: &key }, Utc::now()) {
                Ok(true) => hub.emit_changed(),
                Ok(false) => {}
                Err(e) => log::warn!("sending {} what it is owed: {}", key, e),
            }
        }
        // What is shown also changes with time alone.
        hub.owed_shown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::asks::{self, AskKind, AskStatus, Fields};
    use std::cell::{Cell, RefCell};
    use std::io::Write;

    const THREAD: &str = "01a2841c-0000-7000-8000-000000000001";

    struct Fake {
        rollout: PathBuf,
        idle: Cell<bool>,
        fails: Cell<bool>,
        queued: RefCell<Vec<String>>,
        pasted: RefCell<Vec<String>>,
    }

    impl Session for Fake {
        fn idle(&self) -> bool {
            self.idle.get()
        }
        fn takes_paste(&self) -> bool {
            self.idle.get()
        }
        fn rollout(&self) -> Option<PathBuf> {
            Some(self.rollout.clone())
        }
        fn queue(&self, thread: &str, text: &str) -> Result<(), String> {
            assert_eq!(thread, THREAD);
            if self.fails.get() {
                return Err("timed out".into());
            }
            self.queued.borrow_mut().push(text.to_string());
            Ok(())
        }
        fn paste(&self, text: &str) {
            self.pasted.borrow_mut().push(text.to_string());
        }
    }

    impl Fake {
        fn new(dir: &Path) -> Self {
            let rollout = dir.join(format!("rollout-2026-12-17T08-06-20-{}.jsonl", THREAD));
            std::fs::write(&rollout, "").unwrap();
            Self { rollout, idle: Cell::new(true), fails: Cell::new(false), queued: RefCell::default(), pasted: RefCell::default() }
        }
        fn record(&self, kind: &str, payload: serde_json::Value) {
            let mut file = std::fs::OpenOptions::new().append(true).open(&self.rollout).unwrap();
            writeln!(file, "{}", serde_json::json!({ "timestamp": "2026-12-27T00:54:14Z", "type": kind, "payload": payload })).unwrap();
        }
        fn user_message(&self, text: &str) {
            self.record("response_item", serde_json::json!({ "type": "message", "role": "user", "content": [{ "type": "input_text", "text": text }] }));
        }
    }

    /// A decision answered in Slack while a background `wait` ran on it.
    fn answered(dir: &Path, title: &str) -> (String, String) {
        let (ask, _) = asks::add(dir, AskKind::Decision, title, Fields::default()).unwrap();
        asks::update(dir, &ask.id, |a| {
            a.close(AskStatus::Done, Some("Approve"), "slack");
            Ok(())
        })
        .unwrap();
        let mut printed = String::new();
        asks::wait(dir, &ask.id, None, |t| {
            printed = t.to_string();
            Ok(())
        })
        .unwrap();
        (ask.id, printed)
    }

    fn delivered(dir: &Path, id: &str) -> bool {
        asks::load(dir).iter().find(|a| a.id == id).unwrap().delivered_at.is_some()
    }

    #[test]
    fn an_idle_codex_session_is_sent_the_answer_its_wait_printed_and_has_it_once_a_turn_starts() {
        let d = owed::codex_session();
        let s = Fake::new(&d);
        let (id, printed) = answered(&d, "Approve the picture?");
        assert!(!delivered(&d, &id), "printed is not delivered");
        // What Codex writes when a background command ends in an idle session.
        s.record("event_msg", serde_json::json!({ "type": "item_completed", "item": { "type": "CommandExecution", "aggregated_output": printed } }));

        let now = Utc::now();
        assert!(step(&d, &s, now).unwrap());
        assert_eq!(*s.queued.borrow(), vec![printed.trim().to_string()], "the same message, with its marker");
        assert!(s.queued.borrow()[0].contains("My answer: Approve"));
        assert!(!delivered(&d, &id), "queued is not delivered");
        step(&d, &s, now + TimeDelta::minutes(4)).unwrap();
        assert_eq!(s.queued.borrow().len(), 1, "not queued twice");
        assert!(owed::not_arrived(&d, true, false, now + TimeDelta::minutes(4)).unwrap().why.contains("started no turn"));

        s.idle.set(false);
        s.user_message(&s.queued.borrow()[0].clone());
        assert!(step(&d, &s, now).unwrap());
        assert!(delivered(&d, &id));
        assert_eq!(owed::load(&d).unwrap(), vec![]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_answer_the_agent_read_in_its_turn_is_not_sent() {
        let d = owed::codex_session();
        let s = Fake::new(&d);
        s.idle.set(false);
        let (read, printed) = answered(&d, "Approve the picture?");
        let (unread, _) = answered(&d, "Publish it?");
        assert!(!step(&d, &s, Utc::now()).unwrap(), "kept while the turn runs");
        assert!(s.queued.borrow().is_empty());
        s.record("response_item", serde_json::json!({ "type": "custom_tool_call_output", "output": [{ "type": "input_text", "text": printed }] }));
        s.idle.set(true);
        step(&d, &s, Utc::now()).unwrap();
        assert!(delivered(&d, &read) && !delivered(&d, &unread));
        assert_eq!(s.queued.borrow().len(), 1);
        assert!(s.queued.borrow()[0].starts_with("Decision on: Publish it?"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_failing_codex_queue_falls_back_to_the_terminal_and_is_shown() {
        let d = owed::codex_session();
        let s = Fake::new(&d);
        s.fails.set(true);
        owed::owe(&d, About::Message, "Update on a blocker").unwrap();
        let now = Utc::now();
        step(&d, &s, now).unwrap();
        assert_eq!(s.pasted.borrow().len(), 1);
        step(&d, &s, now + TimeDelta::hours(1)).unwrap();
        assert_eq!(s.pasted.borrow().len(), 1, "pasted once");
        assert_eq!(owed::not_arrived(&d, true, false, now + TimeDelta::minutes(4)).unwrap().why, "codex queue failed: timed out");
        s.user_message(&s.pasted.borrow()[0].clone());
        step(&d, &s, now).unwrap();
        assert!(owed::load(&d).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_new_thread_is_sent_what_the_old_one_never_showed() {
        let d = owed::codex_session();
        let s = Fake::new(&d);
        owed::owe(&d, About::Message, "Later reply").unwrap();
        step(&d, &s, Utc::now()).unwrap();
        let mut moved = Fake::new(&d);
        moved.rollout = d.join(format!("rollout-2026-12-18T08-06-20-{}.jsonl", THREAD));
        std::fs::write(&moved.rollout, "").unwrap();
        step(&d, &moved, Utc::now()).unwrap();
        assert_eq!((s.queued.borrow().len(), moved.queued.borrow().len()), (1, 1));
        let _ = std::fs::remove_dir_all(&d);
    }
}
