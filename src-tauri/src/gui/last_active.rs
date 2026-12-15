//! Waking the sessions a restart stopped: the window keeps the record of
//! running agents (`cli::last_active`) and, once it finds that a restart of
//! the Mac or of the terminal host ended them, wakes them a few at a time and
//! tells each one that had work under way what ended.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;

use super::hub::Hub;
use crate::cli::config::WakeAfterRestart;
use crate::cli::last_active::{self, Agent, Boot, Outcome, Record, Restart, Seen};
use crate::status::runs::{RunKind, RunState};
use crate::status::{SessionStatus, State};

const TICK: Duration = Duration::from_secs(2);
/// Left after a restart is found before waking: the Mac is busy just after
/// login, and the user may open a session first.
const SETTLE: chrono::Duration = chrono::Duration::seconds(10);
/// Agents starting at once.
const AT_ONCE: usize = 2;
/// How long an agent may take to start before the next one is let through.
const START_WITHIN: Duration = Duration::from_secs(180);
/// How long a woken agent must have waited for input before it is told.
const CALM: Duration = Duration::from_secs(5);
/// How long to hold a message for a Claude that does not say it is ready.
const READY_WITHIN: Duration = Duration::from_secs(60);

pub struct LastActive {
    path: PathBuf,
    boot: Boot,
    inner: Mutex<Inner>,
}

struct Inner {
    record: Record,
    ended: HashMap<String, Instant>,
}

/// What the window shows of the last restart.
#[derive(Serialize, Clone)]
pub struct RestartView {
    cause: String,
    started: bool,
    settled: bool,
    sessions: Vec<RestartSession>,
}

#[derive(Serialize, Clone)]
struct RestartSession {
    key: String,
    name: String,
    outcome: Outcome,
    error: Option<String>,
}

impl LastActive {
    pub fn open() -> Self {
        let path = last_active::path();
        Self { boot: last_active::boot(), inner: Mutex::new(Inner { record: last_active::load(&path), ended: HashMap::new() }), path }
    }

    /// Change the record and write it if that changed it.
    fn change<T>(&self, change: impl FnOnce(&mut Inner) -> T) -> T {
        let mut inner = self.inner.lock();
        let before = inner.record.clone();
        let result = change(&mut inner);
        if inner.record != before {
            if let Err(e) = last_active::save(&self.path, &inner.record) {
                log::warn!("writing {}: {}", self.path.display(), e);
            }
        }
        result
    }

    /// The terminal host in use. Returns whether agents were found stopped.
    pub fn on_host(&self, pid: u32) -> bool {
        self.change(|i| i.record.on_host(&self.boot, Some(pid), chrono::Utc::now()))
    }

    pub fn observe(&self, seen: Vec<(String, Seen)>) {
        self.change(|i| i.record.observe(seen, &mut i.ended, Instant::now()));
    }

    fn restart(&self) -> Option<Restart> {
        self.inner.lock().record.restart.clone()
    }

    fn set(&self, key: &str, outcome: Outcome, error: Option<String>) {
        self.change(|i| {
            if let Some(s) = i.record.restart.iter_mut().flat_map(|r| r.sessions.iter_mut()).find(|s| s.key == key) {
                s.outcome = outcome;
                s.error = error;
            }
        });
    }

    fn drop_session(&self, key: &str) {
        self.change(|i| {
            if let Some(r) = i.record.restart.as_mut() {
                r.sessions.retain(|s| s.key != key);
            }
        });
    }

    /// Wake what the last restart stopped. False when there is nothing to wake.
    pub fn start(&self) -> bool {
        self.change(|i| i.record.restart.as_mut().is_some_and(Restart::start))
    }

    pub fn dismiss(&self) {
        self.change(|i| {
            if let Some(r) = i.record.restart.as_mut() {
                r.dismissed = true;
            }
        });
    }

    pub fn view(&self) -> Option<RestartView> {
        let restart = self.restart().filter(|r| !r.dismissed && !r.sessions.is_empty())?;
        if !restart.started && crate::cli::config::get_wake_after_restart() == WakeAfterRestart::Off {
            return None;
        }
        Some(RestartView {
            cause: restart.cause(),
            started: restart.started,
            settled: restart.settled(),
            sessions: restart
                .sessions
                .into_iter()
                .map(|s| RestartSession { key: s.key, name: s.agent.name, outcome: s.outcome, error: s.error })
                .collect(),
        })
    }
}

/// What a poll's status says about a session's agent.
pub fn seen(name: &str, running: bool, status: &SessionStatus) -> Seen {
    match status.state {
        State::Suspended => Seen::Stopped,
        State::Exited | State::Shell => Seen::Ended,
        State::Starting if running => Seen::Starting(name.to_string()),
        State::Starting => Seen::Ended,
        State::Working | State::NeedsApproval | State::YourTurn | State::Errored => Seen::Running(Agent {
            name: name.to_string(),
            since: status.since.clone(),
            mid_turn: matches!(status.state, State::Working | State::NeedsApproval),
            background: status
                .runs
                .iter()
                .filter(|r| r.state == RunState::Running && (r.kind == RunKind::Monitor || (r.kind == RunKind::Shell && r.background)))
                .map(|r| last_active::label(r.description.as_deref(), &r.command))
                .chain(status.background_agents.iter().map(|a| last_active::label(Some(&format!("Subagent: {}", a)), "")))
                .collect(),
        }),
    }
}

/// Follows the sessions being woken, between ticks.
#[derive(Default)]
struct Timers {
    starting: HashMap<String, Instant>,
    /// Since when each has waited for input, and been ready for it too.
    waits: HashMap<String, Instant>,
    calm: HashMap<String, Instant>,
}

pub fn wake_loop(hub: Arc<Hub>) {
    let mut timers = Timers::default();
    loop {
        std::thread::sleep(TICK);
        if tick(&hub, &mut timers) {
            hub.emit_changed();
        }
    }
}

/// One step of waking. Returns whether anything changed.
fn tick(hub: &Hub, timers: &mut Timers) -> bool {
    let last = &hub.last_active;
    let Some(restart) = last.restart() else { return false };
    if !restart.started {
        let due = chrono::DateTime::parse_from_rfc3339(&restart.found_at).is_ok_and(|at| chrono::Utc::now() - at.with_timezone(&chrono::Utc) >= SETTLE);
        return due && !restart.dismissed && crate::cli::config::get_wake_after_restart() == WakeAfterRestart::Auto && last.start();
    }
    let mut changed = false;
    let mut starting = 0;
    for s in &restart.sessions {
        let state = hub.agent_state(&s.key);
        match (s.outcome, state) {
            // Closed or archived meanwhile.
            (Outcome::Waiting | Outcome::Starting | Outcome::Woken, None) => {
                last.drop_session(&s.key);
                changed = true;
            }
            (Outcome::Starting, Some(State::Starting)) => {
                if timers.starting.entry(s.key.clone()).or_insert_with(Instant::now).elapsed() < START_WITHIN {
                    starting += 1;
                } else {
                    last.set(&s.key, Outcome::Failed, Some("it did not finish starting within 3 minutes".into()));
                    changed = true;
                }
            }
            (Outcome::Starting, Some(State::Exited | State::Shell | State::Suspended)) | (Outcome::Woken, Some(State::Exited | State::Shell)) if s.outcome == Outcome::Starting || s.has_news() => {
                last.set(&s.key, Outcome::Failed, Some("its agent stopped again".into()));
                changed = true;
            }
            (Outcome::Starting, Some(_)) => {
                last.set(&s.key, Outcome::Woken, None);
                changed = true;
            }
            (Outcome::Woken, Some(_)) if s.has_news() => {
                if !hub.waits_for_input(&s.key) {
                    timers.calm.remove(&s.key);
                    timers.waits.remove(&s.key);
                    continue;
                }
                // A resumed conversation reads as waiting for input before
                // its harness has drawn the input, and what is typed then is
                // lost.
                let waits = timers.waits.entry(s.key.clone()).or_insert_with(Instant::now).elapsed();
                if !hub.harness_ready(&s.key) && waits < READY_WITHIN {
                    timers.calm.remove(&s.key);
                } else if timers.calm.entry(s.key.clone()).or_insert_with(Instant::now).elapsed() >= CALM {
                    // Recorded first, so a window that quits here does not
                    // tell it twice.
                    last.set(&s.key, Outcome::Told, None);
                    hub.send_blocker_update(&s.key, &restart.message(s), true);
                    changed = true;
                }
            }
            _ => {}
        }
    }
    for s in restart.sessions.iter().filter(|s| s.outcome == Outcome::Waiting).take(AT_ONCE.saturating_sub(starting)) {
        if !hub.is_hosted(&s.key) {
            continue;
        }
        last.set(&s.key, Outcome::Starting, None);
        timers.starting.insert(s.key.clone(), Instant::now());
        hub.emit_changed();
        // Starting one already running (the session in view starts by itself)
        // does nothing.
        if let Err(e) = hub.wake(&s.key, false) {
            log::warn!("waking {} after a restart: {}", s.key, e);
            last.set(&s.key, Outcome::Failed, Some(e));
        }
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_says_whether_the_agent_runs_and_what_it_left_running() {
        let run = |kind: &str, background: bool, state: &str| {
            serde_json::from_value(serde_json::json!({
                "id": "t", "task_id": null, "kind": kind, "description": "Watch", "command": "./watch.sh", "background": background,
                "started_at": "", "ended_at": null, "state": state, "exit_code": null, "output_path": null, "last_event": null,
            }))
            .unwrap()
        };
        let mut status = SessionStatus::in_state_now(State::Working);
        status.runs = vec![run("shell", true, "running"), run("shell", false, "running"), run("shell", true, "done"), run("monitor", false, "running"), run("program", true, "running")];
        status.background_agents = vec!["Read the docs".into()];
        let Seen::Running(agent) = seen("Api", true, &status) else { panic!("it runs") };
        assert!(agent.mid_turn);
        assert_eq!(agent.background, ["Watch (`./watch.sh`)", "Watch (`./watch.sh`)", "Subagent: Read the docs"]);
        for (state, expected) in [
            (State::Suspended, Seen::Stopped),
            (State::Exited, Seen::Ended),
            (State::Shell, Seen::Ended),
            (State::Starting, Seen::Starting("Api".into())),
        ] {
            assert_eq!(seen("Api", true, &SessionStatus::in_state_now(state)), expected);
        }
        assert!(matches!(seen("Api", true, &SessionStatus::in_state_now(State::YourTurn)), Seen::Running(a) if !a.mid_turn));
    }
}
