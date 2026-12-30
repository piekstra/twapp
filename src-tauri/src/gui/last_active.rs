//! Waking the sessions a restart stopped: the window keeps the record of
//! running agents (`cli::last_active`) and, once it finds that a restart of
//! the Mac or of the terminal host ended them, wakes them one at a time and
//! tells each one that had work under way what ended.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;

use super::hub::Hub;
use crate::cli::config::WakeAfterRestart;
use crate::cli::last_active::{self, Agent, Boot, Hold, HoldReason, Outcome, Record, Restart, Seen};
use crate::status::runs::{RunKind, RunState};
use crate::status::{SessionStatus, State};

const TICK: Duration = Duration::from_secs(2);
/// Left after a restart is found before waking: the Mac is busy just after
/// login, and the user may open a session first.
const SETTLE: chrono::Duration = chrono::Duration::seconds(10);
/// Agents starting at once. After a crash every session coming back at once
/// drove the load average past 160, so they come back one by one, with
/// `restart.wake_pause` between starts.
const AT_ONCE: usize = 1;
/// How long an agent may take to start before the next one is let through.
pub(super) const START_WITHIN: Duration = Duration::from_secs(180);
/// How long a woken agent must have waited for input before it is told.
pub(super) const CALM: Duration = Duration::from_secs(5);
/// How long a session must show no agent before that counts as stopped. The
/// shell comes first and starts slowly on a busy Mac, and a poll under way
/// while the terminal is made does not see it yet.
pub(super) const GONE_FOR: Duration = Duration::from_secs(15);
/// How long to hold a message for a Claude that does not say it is ready.
pub(super) const READY_WITHIN: Duration = Duration::from_secs(60);
/// How much memory macOS has to spare, as the kernel's memory status reports it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Memory {
    /// `kern.memorystatus_vm_pressure_level`: 1 normal, 2 warning, 4 critical.
    pressure: u32,
    /// `kern.memorystatus_level`: the share of memory available, in percent.
    free_percent: u32,
}

#[cfg(target_os = "macos")]
fn memory() -> Option<Memory> {
    fn read(name: &str) -> Option<u32> {
        let name = std::ffi::CString::new(name).ok()?;
        let mut value: libc::c_int = 0;
        let mut size = std::mem::size_of::<libc::c_int>();
        // SAFETY: `value` is a c_int and `size` holds its size, which is what
        // these two integer sysctls return.
        let rc = unsafe { libc::sysctlbyname(name.as_ptr(), (&mut value as *mut libc::c_int).cast(), &mut size, std::ptr::null_mut(), 0) };
        (rc == 0).then_some(value).and_then(|v| u32::try_from(v).ok())
    }
    Some(Memory { pressure: read("kern.memorystatus_vm_pressure_level")?, free_percent: read("kern.memorystatus_level")? })
}

#[cfg(not(target_os = "macos"))]
fn memory() -> Option<Memory> {
    None
}

/// What the next start is weighed against.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Conditions {
    memory: Option<Memory>,
    /// Free bytes on the home folder's disk.
    free_disk: Option<u64>,
    /// The one-minute load average.
    load: Option<f64>,
}

#[derive(Debug, Clone, Copy)]
struct Limits {
    min_free_percent: u32,
    /// Bytes.
    min_free_disk: u64,
    max_load: u64,
    /// Between one start and the next.
    pause: Duration,
}

impl Limits {
    fn from_config() -> Self {
        Self {
            min_free_percent: crate::cli::config::get_min_free_memory(),
            min_free_disk: crate::cli::config::get_min_free_disk_gb() * 1_000_000_000,
            max_load: crate::cli::config::get_max_load(),
            pause: Duration::from_secs(crate::cli::config::get_wake_pause_secs()),
        }
    }
}

fn conditions() -> Conditions {
    let mut avg = [0f64; 3];
    // SAFETY: getloadavg writes at most the 3 elements it is given.
    let load = (unsafe { libc::getloadavg(avg.as_mut_ptr(), 3) } >= 1).then_some(avg[0]);
    let free_disk = dirs::home_dir().and_then(|h| crate::cli::disk::space(&h)).map(|(free, _)| free);
    Conditions { memory: memory(), free_disk, load }
}

/// Whether the next agent waits. An agent takes about a gigabyte of memory
/// once it has resumed a long conversation, and writes as it works: waking
/// every session at once can push the Mac into swapping, and onto a full
/// disk it crashed on. What the Mac does not say lets it start.
fn hold_for(c: Conditions, l: Limits) -> Option<Hold> {
    if let Some(free) = c.free_disk.filter(|f| *f < l.min_free_disk) {
        return Some(Hold { reason: HoldReason::LowDisk, value: free / 1_000_000_000, limit: l.min_free_disk / 1_000_000_000, ..Hold::default() });
    }
    if let Some(m) = c.memory {
        if m.pressure > 1 {
            return Some(Hold { reason: HoldReason::Pressure, free_percent: m.free_percent, min_free_percent: l.min_free_percent, ..Hold::default() });
        }
        if m.free_percent < l.min_free_percent {
            return Some(Hold { reason: HoldReason::LowMemory, free_percent: m.free_percent, min_free_percent: l.min_free_percent, ..Hold::default() });
        }
    }
    if let Some(load) = c.load.filter(|v| *v > l.max_load as f64) {
        return Some(Hold { reason: HoldReason::Load, value: load.round() as u64, limit: l.max_load, ..Hold::default() });
    }
    None
}

/// How many agents to start now, and the hold to record. `since_start` is
/// how long ago the last one was started.
fn admit(waiting: usize, starting: usize, since_start: Option<Duration>, read: impl FnOnce() -> Conditions, limits: Limits) -> (usize, Option<Hold>) {
    if waiting == 0 {
        return (0, None);
    }
    if let Some(hold) = hold_for(read(), limits) {
        return (0, Some(hold));
    }
    if since_start.is_some_and(|d| d < limits.pause) {
        return (0, None);
    }
    (waiting.min(AT_ONCE.saturating_sub(starting)), None)
}

pub struct LastActive {
    path: PathBuf,
    boot: Boot,
    inner: Mutex<Inner>,
    /// When the window last woke an agent by itself, after a restart or to
    /// check old asks: `restart.wake_pause` counts from here for both.
    last_wake: Mutex<Option<Instant>>,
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
    held: Option<String>,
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
        Self { boot: last_active::boot(), inner: Mutex::new(Inner { record: last_active::open(&path), ended: HashMap::new() }), path, last_wake: Mutex::new(None) }
    }

    /// Change the record and write it if that changed it.
    fn change<T>(&self, change: impl FnOnce(&mut Inner) -> T) -> T {
        let mut inner = self.inner.lock();
        let before = inner.record.clone();
        let result = change(&mut inner);
        inner.record.tidy(chrono::Utc::now());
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

    fn hold(&self, why: Option<Hold>) {
        self.change(|i| {
            if let Some(r) = i.record.restart.as_mut() {
                r.set_hold(why);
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

    /// How many agents to wake now, and why none. An agent let through here
    /// starts the pause before the next, whichever loop asks for it.
    pub(super) fn admit(&self, waiting: usize, starting: usize) -> (usize, Option<Hold>) {
        let mut last = self.last_wake.lock();
        let (room, hold) = admit(waiting, starting, last.map(|t| t.elapsed()), conditions, Limits::from_config());
        if room > 0 {
            *last = Some(Instant::now());
        }
        (room, hold)
    }

    /// How many agents the last restart stopped are starting now.
    pub(super) fn starting(&self) -> usize {
        self.restart().map_or(0, |r| r.sessions.iter().filter(|s| s.outcome == Outcome::Starting).count())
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
            held: restart.hold().map(|h| h.text()),
            sessions: restart
                .sessions
                .into_iter()
                .map(|s| RestartSession { key: s.key, name: s.agent.name, outcome: s.outcome, error: s.error })
                .collect(),
        })
    }
}

/// What a poll's status says about a session's agent.
pub fn seen(name: impl FnOnce() -> String, running: bool, status: &SessionStatus) -> Seen {
    match status.state {
        State::Suspended => Seen::Stopped,
        State::Exited | State::Shell => Seen::Ended,
        State::Starting if running => Seen::Starting(name()),
        State::Starting => Seen::Ended,
        State::Working | State::NeedsApproval | State::YourTurn | State::Errored => Seen::Running(Agent {
            name: name(),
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
pub(super) struct Timers {
    pub(super) starting: HashMap<String, Instant>,
    gone: HashMap<String, Instant>,
    /// Since when each has waited for input, and been ready for it too.
    waits: HashMap<String, Instant>,
    calm: HashMap<String, Instant>,
}

/// What the window knows of a session being woken.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Look {
    /// `None`: it is not in the window any more.
    pub(super) state: Option<State>,
    /// How long ago this window started it.
    pub(super) started: Option<Duration>,
    /// How long it has shown no agent: only a shell, or no terminal.
    pub(super) gone: Option<Duration>,
    /// How long it has waited for input, with nothing typed.
    pub(super) waits: Option<Duration>,
    /// How long its harness has been ready for that input.
    pub(super) ready: Option<Duration>,
}

#[derive(Debug, PartialEq)]
enum Step {
    Keep,
    /// It is still starting and counts towards `AT_ONCE`.
    Starting,
    Wake,
    Woken,
    Tell,
    Fail(&'static str),
    /// The user closed, archived or stopped it meanwhile.
    Drop,
}

fn step(outcome: Outcome, has_news: bool, look: Look) -> Step {
    let Some(state) = look.state else {
        return if matches!(outcome, Outcome::Told | Outcome::Failed) { Step::Keep } else { Step::Drop };
    };
    let stopped = look.gone.is_some_and(|d| d >= GONE_FOR);
    match outcome {
        Outcome::Waiting => Step::Wake,
        Outcome::Starting if stopped => Step::Fail("its agent stopped again"),
        Outcome::Starting if state == State::Suspended => match look.started {
            Some(_) => Step::Drop,
            // The window that was starting it quit.
            None => Step::Wake,
        },
        Outcome::Starting if !matches!(state, State::Starting | State::Shell | State::Exited) => Step::Woken,
        Outcome::Starting if look.started.is_some_and(|d| d >= START_WITHIN) => Step::Fail("it did not finish starting within 3 minutes"),
        Outcome::Starting => Step::Starting,
        Outcome::Woken if !has_news => Step::Keep,
        Outcome::Woken if stopped => Step::Fail("its agent stopped again"),
        Outcome::Woken if state == State::Suspended => Step::Drop,
        Outcome::Woken if look.ready.is_some_and(|d| d >= CALM) || look.waits.is_some_and(|d| d >= READY_WITHIN + CALM) => Step::Tell,
        // It came up after all, or the user started it.
        Outcome::Failed if matches!(state, State::Working | State::NeedsApproval | State::YourTurn) => Step::Woken,
        Outcome::Woken | Outcome::Told | Outcome::Failed => Step::Keep,
    }
}

impl Timers {
    /// How long `holds` has been true of a session.
    fn held(timers: &mut HashMap<String, Instant>, key: &str, holds: bool) -> Option<Duration> {
        if !holds {
            timers.remove(key);
            return None;
        }
        Some(timers.entry(key.to_string()).or_insert_with(Instant::now).elapsed())
    }

    pub(super) fn look(&mut self, hub: &Hub, key: &str) -> Look {
        let waits = hub.waits_for_input(key);
        let state = hub.agent_state(key);
        Look {
            state,
            gone: Self::held(&mut self.gone, key, matches!(state, Some(State::Shell | State::Exited))),
            started: self.starting.get(key).map(Instant::elapsed),
            waits: Self::held(&mut self.waits, key, waits),
            // A resumed conversation reads as waiting for input before its
            // harness has drawn the input, and what is typed then is lost.
            ready: Self::held(&mut self.calm, key, waits && hub.harness_ready(key)),
        }
    }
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
    let mut to_wake = Vec::new();
    for s in restart.sessions.iter().filter(|s| s.outcome != Outcome::Told) {
        match step(s.outcome, s.has_news(), timers.look(hub, &s.key)) {
            Step::Keep => continue,
            Step::Starting => {
                starting += 1;
                timers.starting.entry(s.key.clone()).or_insert_with(Instant::now);
                continue;
            }
            Step::Wake => {
                to_wake.push(&s.key);
                continue;
            }
            Step::Woken => last.set(&s.key, Outcome::Woken, None),
            Step::Tell => {
                // Recorded first, so a window that quits here does not tell
                // it twice.
                last.set(&s.key, Outcome::Told, None);
                hub.send_blocker_update(&s.key, &restart.message(s), true);
            }
            Step::Fail(why) => last.set(&s.key, Outcome::Failed, Some(why.into())),
            Step::Drop => last.drop_session(&s.key),
        }
        changed = true;
    }
    let (room, held) = last.admit(to_wake.len(), starting + hub.ask_check.starting());
    if held != restart.hold() {
        // Logged when the reason changes, not with each percent.
        match (held.map(|h| h.reason), restart.hold().map(|h| h.reason)) {
            (Some(now), before) if Some(now) != before => log::info!("waking after a restart: {}, {} not started", held.map(|h| h.text()).unwrap_or_default(), to_wake.len()),
            (None, Some(_)) if to_wake.is_empty() => log::info!("waking after a restart: none left waiting, so no longer holding for memory"),
            (None, Some(_)) => log::info!("waking after a restart: the hold is over, going on with {} not started", to_wake.len()),
            _ => {}
        }
        last.hold(held);
        changed = true;
    }
    for key in to_wake.into_iter().take(room) {
        last.set(key, Outcome::Starting, None);
        timers.starting.insert(key.clone(), Instant::now());
        hub.emit_changed();
        // Starting one already running (the session in view starts by itself)
        // does nothing.
        if let Err(e) = hub.wake(key, false) {
            log::warn!("waking {} after a restart: {}", key, e);
            last.set(key, Outcome::Failed, Some(e));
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
        let Seen::Running(agent) = seen(|| "Api".into(), true, &status) else { panic!("it runs") };
        assert!(agent.mid_turn);
        assert_eq!(agent.background, ["Watch (`./watch.sh`)", "Watch (`./watch.sh`)", "Subagent: Read the docs"]);
        for (state, expected) in [
            (State::Suspended, Seen::Stopped),
            (State::Exited, Seen::Ended),
            (State::Shell, Seen::Ended),
            (State::Starting, Seen::Starting("Api".into())),
        ] {
            assert_eq!(seen(|| "Api".into(), true, &SessionStatus::in_state_now(state)), expected);
        }
        assert!(matches!(seen(|| "Api".into(), true, &SessionStatus::in_state_now(State::YourTurn)), Seen::Running(a) if !a.mid_turn));
    }

    const LIMITS: Limits = Limits { min_free_percent: 25, min_free_disk: 40_000_000_000, max_load: 24, pause: Duration::from_secs(30) };

    fn fine() -> Conditions {
        Conditions { memory: Some(Memory { pressure: 1, free_percent: 90 }), free_disk: Some(500_000_000_000), load: Some(3.0) }
    }

    #[test]
    fn the_next_agent_waits_while_memory_is_short() {
        let at = |pressure, free_percent| move || Conditions { memory: Some(Memory { pressure, free_percent }), ..fine() };
        let low = |free_percent| Some(Hold { reason: HoldReason::LowMemory, free_percent, min_free_percent: 25, ..Hold::default() });
        let pressure = |free_percent| Some(Hold { reason: HoldReason::Pressure, free_percent, min_free_percent: 25, ..Hold::default() });
        for (waiting, starting, memory, expected) in [
            (3, 0, at(1, 90), (1, None)),
            (3, 1, at(1, 90), (0, None)),
            (1, 0, at(1, 25), (1, None)),
            (3, 0, at(1, 24), (0, low(24))),
            (3, 1, at(2, 60), (0, pressure(60))),
            (3, 0, at(4, 10), (0, pressure(10))),
            // Nothing left to wake: no hold, and memory is not read.
            (0, 1, at(4, 10), (0, None)),
        ] {
            assert_eq!(admit(waiting, starting, None, memory, LIMITS), expected, "{} {}", waiting, starting);
        }
        assert_eq!(admit(3, 0, None, Conditions::default, LIMITS), (1, None));
        assert_eq!(admit(0, 0, None, || panic!("read with nothing to wake"), LIMITS), (0, None));
        assert_eq!(low(24).unwrap().text(), "waiting for memory: 24% available, the next starts at 25%");
        assert_eq!(pressure(60).unwrap().text(), "waiting while macOS reports memory pressure");
    }

    #[test]
    fn the_next_agent_waits_for_disk_load_and_its_turn() {
        let disk = || Conditions { free_disk: Some(39_600_000_000), memory: Some(Memory { pressure: 4, free_percent: 5 }), ..fine() };
        let (room, hold) = admit(3, 0, None, disk, LIMITS);
        assert_eq!(room, 0);
        let hold = hold.unwrap();
        // Disk comes first: it is what the Mac crashed on.
        assert_eq!(hold.reason, HoldReason::LowDisk);
        assert_eq!(hold.text(), "waiting for disk space: 39 GB free, the next starts at 40 GB");
        let busy = || Conditions { load: Some(160.4), ..fine() };
        let (room, hold) = admit(3, 0, None, busy, LIMITS);
        assert_eq!((room, hold.unwrap().text()), (0, "waiting for the Mac to calm down: load 160, the next starts under 24".to_string()));
        // One at a time, with the pause between starts.
        assert_eq!(admit(3, 0, Some(Duration::from_secs(10)), fine, LIMITS), (0, None));
        assert_eq!(admit(3, 0, Some(Duration::from_secs(30)), fine, LIMITS), (1, None));
        assert_eq!(admit(3, 1, Some(Duration::from_secs(300)), fine, LIMITS), (0, None));
    }

    #[test]
    fn an_old_record_without_the_new_fields_reads() {
        let hold: Hold = serde_json::from_str(r#"{"reason":"low_memory","free_percent":20,"min_free_percent":25}"#).unwrap();
        assert_eq!(hold.text(), "waiting for memory: 20% available, the next starts at 25%");
    }

    #[test]
    fn a_release_that_knows_only_the_memory_reasons_still_reads_the_record() {
        // The shape of the release before disk and load holds.
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        #[allow(dead_code)]
        enum OldReason {
            Pressure,
            LowMemory,
        }
        #[derive(serde::Deserialize)]
        #[allow(dead_code)]
        struct OldHold {
            reason: OldReason,
            free_percent: u32,
            min_free_percent: u32,
        }
        #[derive(serde::Deserialize)]
        #[allow(dead_code)]
        struct OldRestart {
            found_at: String,
            #[serde(default)]
            held: Option<OldHold>,
            sessions: Vec<serde_json::Value>,
        }
        let mut r = Restart::default();
        let disk = Hold { reason: HoldReason::LowDisk, value: 30, limit: 40, ..Default::default() };
        r.set_hold(Some(disk));
        let json = serde_json::to_string(&r).unwrap();
        let old: OldRestart = serde_json::from_str(&json).expect("the older release reads it");
        assert!(old.held.is_none());
        let back: Restart = serde_json::from_str(&json).unwrap();
        assert_eq!(back.hold(), Some(disk));

        let memory = Hold { reason: HoldReason::LowMemory, free_percent: 20, min_free_percent: 25, ..Default::default() };
        r.set_hold(Some(memory));
        let json = serde_json::to_string(&r).unwrap();
        assert!(!json.contains("\"value\""), "{}", json);
        let old: OldRestart = serde_json::from_str(&json).unwrap();
        assert!(old.held.is_some());
        let back: Restart = serde_json::from_str(&json).unwrap();
        assert_eq!(back.hold(), Some(memory));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_mac_reports_its_memory() {
        let m = memory().expect("both sysctls read");
        assert!(matches!(m.pressure, 1 | 2 | 4) && m.free_percent <= 100, "{:?}", m);
    }

    #[test]
    fn each_step_of_waking_follows_from_what_the_window_sees() {
        let secs = |n| Some(Duration::from_secs(n));
        let at = |state| Look { state: Some(state), ..Default::default() };
        let just = |state| Look { started: secs(1), ..at(state) };
        for (outcome, news, look, expected) in [
            (Outcome::Waiting, false, at(State::Suspended), Step::Wake),
            (Outcome::Waiting, false, at(State::Exited), Step::Wake),
            (Outcome::Waiting, false, Look::default(), Step::Drop),
            (Outcome::Starting, false, just(State::Starting), Step::Starting),
            (Outcome::Starting, false, Look { started: Some(START_WITHIN), ..at(State::Starting) }, Step::Fail("it did not finish starting within 3 minutes")),
            (Outcome::Starting, false, just(State::Exited), Step::Starting),
            (Outcome::Starting, false, Look { gone: secs(2), ..at(State::Shell) }, Step::Starting),
            (Outcome::Starting, false, Look { gone: Some(GONE_FOR), ..just(State::Shell) }, Step::Fail("its agent stopped again")),
            (Outcome::Woken, true, Look { gone: secs(2), ..at(State::Shell) }, Step::Keep),
            (Outcome::Starting, false, just(State::Suspended), Step::Drop),
            (Outcome::Starting, false, at(State::Suspended), Step::Wake),
            (Outcome::Starting, false, just(State::YourTurn), Step::Woken),
            (Outcome::Starting, false, just(State::NeedsApproval), Step::Woken),
            (Outcome::Woken, false, Look { ready: secs(60), ..at(State::YourTurn) }, Step::Keep),
            (Outcome::Woken, true, Look { waits: secs(10), ..at(State::YourTurn) }, Step::Keep),
            (Outcome::Woken, true, Look { waits: secs(10), ready: secs(1), ..at(State::YourTurn) }, Step::Keep),
            (Outcome::Woken, true, Look { waits: secs(10), ready: Some(CALM), ..at(State::YourTurn) }, Step::Tell),
            (Outcome::Woken, true, Look { waits: secs(90), ..at(State::YourTurn) }, Step::Tell),
            (Outcome::Woken, true, at(State::NeedsApproval), Step::Keep),
            (Outcome::Woken, true, Look { gone: Some(GONE_FOR), ..at(State::Exited) }, Step::Fail("its agent stopped again")),
            (Outcome::Woken, true, at(State::Suspended), Step::Drop),
            (Outcome::Told, true, Look { ready: secs(60), ..at(State::YourTurn) }, Step::Keep),
            (Outcome::Failed, true, Look::default(), Step::Keep),
            (Outcome::Failed, true, at(State::Shell), Step::Keep),
            (Outcome::Failed, true, at(State::YourTurn), Step::Woken),
        ] {
            assert_eq!(step(outcome, news, look), expected, "{:?} {} {:?}", outcome, news, look);
        }
    }
}
