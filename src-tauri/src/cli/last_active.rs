//! Which sessions had a running agent, kept on disk so a restart of the Mac
//! (or the end of the terminal host) does not lose them. The window keeps
//! the record (`gui/last_active.rs`) and wakes from it; `twapp wake
//! --last-active` reads it.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// How long an agent must have been gone before it counts as ended by itself.
/// At a logout or shutdown agents can end moments before the window does, and
/// those are the ones to wake.
const ENDED_FOR: Duration = Duration::from_secs(60);
/// Commands listed in a message, and characters of each.
const COMMANDS: usize = 12;
const COMMAND_CHARS: usize = 200;

/// A running agent, as last seen.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    pub name: String,
    /// When its state last changed (RFC 3339).
    #[serde(default)]
    pub since: String,
    /// It was working on a turn, or a prompt in it was open.
    #[serde(default)]
    pub mid_turn: bool,
    /// What it had running in the background: commands, monitors, subagents.
    #[serde(default)]
    pub background: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Not woken yet.
    #[default]
    Waiting,
    Starting,
    Woken,
    /// Woken, and told what ended with the restart.
    Told,
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Stopped {
    pub key: String,
    #[serde(flatten)]
    pub agent: Agent,
    #[serde(default)]
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Stopped {
    /// Whether it needs telling: it had something running that ended.
    pub fn has_news(&self) -> bool {
        self.agent.mid_turn || !self.agent.background.is_empty()
    }
}

/// The agents one restart stopped.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Restart {
    /// When the window found them stopped (RFC 3339).
    pub found_at: String,
    /// When the Mac started, if it restarted; otherwise only the terminal
    /// host ended.
    #[serde(default)]
    pub booted_at: Option<String>,
    /// Waking them has begun, by the setting or by the user.
    #[serde(default)]
    pub started: bool,
    /// The user closed the window's note about it.
    #[serde(default)]
    pub dismissed: bool,
    /// Why the next agent is not started yet, while the Mac is short of
    /// memory. Only the reasons every release knows are written here: a
    /// release that does not know a reason would set the whole record aside.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    held: Option<Hold>,
    /// The same for the reasons added later (disk, load), which older
    /// releases ignore. Read and set both through `hold()` and `set_hold()`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    held_for: Option<Hold>,
    pub sessions: Vec<Stopped>,
}

/// Waking held back while the Mac is short of memory or disk, or busy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    pub reason: HoldReason,
    /// The share of memory macOS counted as available, in percent.
    #[serde(default)]
    pub free_percent: u32,
    /// The share the next agent waits for (`restart.min_free_memory`).
    #[serde(default)]
    pub min_free_percent: u32,
    /// For `LowDisk`, the GB free and the GB the next agent waits for
    /// (`restart.min_free_disk`); for `Load`, the one-minute load average and
    /// the load it waits to fall under (`restart.max_load`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub value: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub limit: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoldReason {
    /// macOS reports memory pressure above normal.
    #[default]
    Pressure,
    /// Less than `min_free_percent` of memory is available.
    LowMemory,
    /// Less than `restart.min_free_disk` GB of disk is free.
    LowDisk,
    /// The load average is above `restart.max_load`.
    Load,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl Hold {
    /// Whether every release since holds were recorded knows its reason.
    fn first_reasons(&self) -> bool {
        matches!(self.reason, HoldReason::Pressure | HoldReason::LowMemory)
    }

    pub fn text(&self) -> String {
        match self.reason {
            HoldReason::Pressure => "waiting while macOS reports memory pressure".to_string(),
            HoldReason::LowMemory => format!("waiting for memory: {}% available, the next starts at {}%", self.free_percent, self.min_free_percent),
            HoldReason::LowDisk => format!("waiting for disk space: {} GB free, the next starts at {} GB", self.value, self.limit),
            HoldReason::Load => format!("waiting for the Mac to calm down: load {}, the next starts under {}", self.value, self.limit),
        }
    }
}

impl Restart {
    pub fn hold(&self) -> Option<Hold> {
        self.held.or(self.held_for)
    }

    pub fn set_hold(&mut self, hold: Option<Hold>) {
        let (first, later) = match hold {
            Some(h) if h.first_reasons() => (Some(h), None),
            Some(h) => (None, Some(h)),
            None => (None, None),
        };
        self.held = first;
        self.held_for = later;
    }

    pub fn settled(&self) -> bool {
        self.sessions.iter().all(|s| !matches!(s.outcome, Outcome::Waiting | Outcome::Starting))
    }

    /// Begin waking what is not awake, failed ones again. False when there is
    /// nothing to wake.
    pub fn start(&mut self) -> bool {
        for s in self.sessions.iter_mut().filter(|s| s.outcome == Outcome::Failed) {
            s.outcome = Outcome::Waiting;
            s.error = None;
        }
        let any = !self.settled();
        if any {
            self.started = true;
            self.dismissed = false;
        }
        any
    }

    /// What ended the agents, for a sentence.
    pub fn cause(&self) -> String {
        match self.booted_at.as_deref().and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok()) {
            Some(at) => format!("The Mac restarted at {}", at.with_timezone(&chrono::Local).format("%H:%M on %Y-%m-%d")),
            None => "twapp's terminal host stopped".to_string(),
        }
    }

    /// What the window sends a woken session.
    pub fn message(&self, stopped: &Stopped) -> String {
        let agent = &stopped.agent;
        let mut text = format!("Message from twapp, not typed by the user: {}, which stopped this session's agent. twapp has resumed the conversation.", self.cause());
        if agent.mid_turn {
            text.push_str(" It stopped in the middle of a turn, so the last step may be unfinished.");
        }
        if !agent.background.is_empty() {
            text.push_str(" These were running in the background and have ended:\n");
            for command in agent.background.iter().take(COMMANDS) {
                text.push_str(&format!("- {}\n", command));
            }
            if agent.background.len() > COMMANDS {
                text.push_str(&format!("- and {} more\n", agent.background.len() - COMMANDS));
            }
        } else {
            text.push(' ');
        }
        text.push_str("Check what was left unfinished, start again the watchers and waits you still need, and carry on. Look at the state of a command that changes something before running it again.");
        text
    }
}

/// The record's format. A file from a later one is set aside, not rewritten.
const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    #[serde(default)]
    version: u32,
    /// The boot the agents ran in, and the terminal host's process id.
    #[serde(default)]
    pub boot: String,
    #[serde(default)]
    pub host: u32,
    #[serde(default)]
    pub agents: BTreeMap<String, Agent>,
    #[serde(default)]
    pub restart: Option<Restart>,
}

impl Default for Record {
    fn default() -> Self {
        Self { version: VERSION, boot: String::new(), host: 0, agents: BTreeMap::new(), restart: None }
    }
}

/// What a round of polling saw of one session.
#[derive(Debug, Clone, PartialEq)]
pub enum Seen {
    Running(Agent),
    /// Started, its agent not up yet.
    Starting(String),
    /// The agent or its terminal ended without twapp stopping it.
    Ended,
    /// Stopped by the user, or not started.
    Stopped,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Boot {
    /// `None` when the system did not say: no sign of a restart.
    pub id: Option<String>,
    pub at: Option<String>,
}

/// This boot of the Mac.
pub fn boot() -> Boot {
    let read = |name: &str| {
        std::process::Command::new("/usr/sbin/sysctl")
            .args(["-n", name])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    Boot {
        id: read("kern.bootsessionuuid").filter(|id| !id.is_empty()),
        at: read("kern.boottime").as_deref().and_then(boot_time),
    }
}

/// The time in `{ sec = 1893576600, usec = 0 } Wed Jan  2 09:30:00 2030`.
fn boot_time(text: &str) -> Option<String> {
    let secs = text.split("sec = ").nth(1)?.split(',').next()?.trim().parse().ok()?;
    Some(chrono::DateTime::from_timestamp(secs, 0)?.to_rfc3339())
}

pub fn path() -> PathBuf {
    dirs::home_dir().unwrap_or_default().join(".local/state/twapp/last-active.json")
}

/// The record, or an empty one when there is none.
pub fn read(path: &Path) -> Result<Record, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Record::default()),
        Err(e) => return Err(format!("reading {}: {}", path.display(), e)),
    };
    let record: Record = serde_json::from_str(&text).map_err(|e| format!("{} does not parse: {}", path.display(), e))?;
    if record.version > VERSION {
        return Err(format!("{} is from a later twapp", path.display()));
    }
    Ok(record)
}

/// The record for the window, which writes it from now on. One it cannot
/// read is kept beside it as `last-active.json.bad`.
pub fn open(path: &Path) -> Record {
    read(path).unwrap_or_else(|e| {
        log::warn!("{}; keeping it as .bad and starting a new one", e);
        if let Err(e) = std::fs::rename(path, path.with_extension("json.bad")) {
            log::warn!("setting {} aside: {}", path.display(), e);
        }
        Record::default()
    })
}

pub fn save(path: &Path, record: &Record) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(record).map_err(|e| e.to_string())?;
    // Owner-only: it holds the agents' commands.
    super::fsutil::write_atomic_private(path, json).map_err(|e| e.to_string())
}

impl Record {
    /// Note the host the agents run under now. When it is another one, or the
    /// Mac restarted, every agent recorded was stopped with the old one:
    /// they become the ones to wake. Returns whether there are any new.
    pub fn on_host(&mut self, boot: &Boot, host: Option<u32>, now: chrono::DateTime<chrono::Utc>) -> bool {
        let rebooted = boot.id.as_ref().is_some_and(|id| *id != self.boot);
        if !rebooted && host.is_none_or(|h| h == self.host) {
            return false;
        }
        if let Some(id) = &boot.id {
            self.boot = id.clone();
        }
        self.host = host.unwrap_or(0);
        let agents = std::mem::take(&mut self.agents);
        // Those an earlier restart stopped and nothing woke yet still wait.
        let earlier = self.restart.take().filter(|r| {
            let recent = chrono::DateTime::parse_from_rfc3339(&r.found_at).is_ok_and(|at| now - at.with_timezone(&chrono::Utc) < chrono::Duration::days(1));
            recent && !r.dismissed
        });
        let mut sessions: Vec<Stopped> = agents.into_iter().map(|(key, agent)| Stopped { key, agent, ..Default::default() }).collect();
        for old in earlier.into_iter().flat_map(|r| r.sessions) {
            match sessions.iter_mut().find(|s| s.key == old.key) {
                // Woken but not told yet: it still has that news.
                Some(s) if old.outcome != Outcome::Told => {
                    s.agent.mid_turn |= old.agent.mid_turn;
                    for command in old.agent.background {
                        if !s.agent.background.contains(&command) {
                            s.agent.background.push(command);
                        }
                    }
                }
                None if matches!(old.outcome, Outcome::Waiting | Outcome::Starting) => sessions.push(Stopped { outcome: Outcome::Waiting, ..old }),
                _ => {}
            }
        }
        if sessions.is_empty() {
            return false;
        }
        // Those with work under way first, then the most recently active.
        sessions.sort_by(|a, b| b.has_news().cmp(&a.has_news()).then_with(|| b.agent.since.cmp(&a.agent.since)));
        self.restart = Some(Restart {
            found_at: now.to_rfc3339(),
            booted_at: boot.at.clone().filter(|_| rebooted),
            started: false,
            dismissed: false,
            held: None,
            held_for: None,
            sessions,
        });
        true
    }

    /// Drop what is no longer needed: the commands of a session that was told,
    /// and a restart that is done with, once dismissed or a day old. Commands
    /// can hold anything, so they are not kept for longer than they serve.
    pub fn tidy(&mut self, now: chrono::DateTime<chrono::Utc>) {
        let Some(restart) = self.restart.as_mut() else { return };
        for s in restart.sessions.iter_mut().filter(|s| s.outcome == Outcome::Told) {
            s.agent.background.clear();
        }
        let done = restart.settled() && restart.sessions.iter().all(|s| s.outcome != Outcome::Woken || !s.has_news());
        let old = chrono::DateTime::parse_from_rfc3339(&restart.found_at).is_ok_and(|at| now - at.with_timezone(&chrono::Utc) >= chrono::Duration::days(1));
        if restart.sessions.is_empty() || (done && restart.dismissed) || (restart.settled() && old) {
            self.restart = None;
        }
    }

    /// Take in what a round saw of every session in the window. `ended` keeps
    /// since when each agent has been gone.
    pub fn observe(&mut self, seen: Vec<(String, Seen)>, ended: &mut HashMap<String, Instant>, now: Instant) {
        let mut agents = std::mem::take(&mut self.agents);
        let mut kept = BTreeMap::new();
        for (key, seen) in seen {
            let before = agents.remove(&key);
            if seen != Seen::Ended {
                ended.remove(&key);
            }
            let after = match seen {
                Seen::Running(agent) => Some(agent),
                Seen::Starting(name) => Some(before.unwrap_or(Agent { name, ..Default::default() })),
                Seen::Ended => before.filter(|_| now.duration_since(*ended.entry(key.clone()).or_insert(now)) < ENDED_FOR),
                Seen::Stopped => None,
            };
            if let Some(agent) = after {
                kept.insert(key, agent);
            }
        }
        self.agents = kept;
    }
}

/// A background command as it is told to the session: its description, or the
/// command, on one line.
pub fn label(description: Option<&str>, command: &str) -> String {
    let line = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    let (description, command) = (description.map(line).filter(|d| !d.is_empty()), line(command));
    crate::summary::truncate_chars(
        &match description {
            Some(d) if command.is_empty() => d,
            Some(d) => format!("{} (`{}`)", d, command),
            None => format!("`{}`", command),
        },
        COMMAND_CHARS,
    )
}

/// What `--json` prints, apart from the file's own shape so that one can
/// change without the other.
#[derive(Serialize)]
struct Report {
    restart: Option<ReportRestart>,
}

#[derive(Serialize)]
struct ReportRestart {
    found_at: String,
    booted_at: Option<String>,
    started: bool,
    settled: bool,
    held: Option<ReportHold>,
    sessions: Vec<ReportSession>,
}

/// A hold as `--json` reports it: the reason and only its own fields, zero
/// included.
#[derive(Debug, PartialEq, Serialize)]
struct ReportHold {
    reason: HoldReason,
    #[serde(skip_serializing_if = "Option::is_none")]
    free_percent: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_free_percent: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<u64>,
}

impl From<Hold> for ReportHold {
    fn from(h: Hold) -> Self {
        let memory = h.first_reasons();
        Self {
            reason: h.reason,
            free_percent: memory.then_some(h.free_percent),
            min_free_percent: memory.then_some(h.min_free_percent),
            value: (!memory).then_some(h.value),
            limit: (!memory).then_some(h.limit),
        }
    }
}

#[derive(Serialize)]
struct ReportSession {
    directory: String,
    name: String,
    /// `waiting`, `starting`, `woken`, `told` or `failed`.
    outcome: Outcome,
    error: Option<String>,
    mid_turn: bool,
    background: Vec<String>,
}

impl From<&Restart> for ReportRestart {
    fn from(r: &Restart) -> Self {
        Self {
            found_at: r.found_at.clone(),
            booted_at: r.booted_at.clone(),
            started: r.started,
            settled: r.settled(),
            held: r.hold().map(Into::into),
            sessions: r
                .sessions
                .iter()
                .map(|s| ReportSession {
                    directory: s.key.clone(),
                    name: s.agent.name.clone(),
                    outcome: s.outcome,
                    error: s.error.clone(),
                    mid_turn: s.agent.mid_turn,
                    background: s.agent.background.clone(),
                })
                .collect(),
        }
    }
}

/// `twapp wake --last-active`. With `dry_run` it exits 1 when a session did
/// not start and 2 while some are not awake yet.
pub fn run_command(dry_run: bool, json: bool) -> i32 {
    match list(dry_run, json) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("Error: {}", e);
            1
        }
    }
}

fn list(dry_run: bool, json: bool) -> Result<i32, String> {
    let mut record = read(&path())?;
    if dry_run {
        // The window may not have looked since the restart.
        record.on_host(&boot(), None, chrono::Utc::now());
    } else {
        let started = super::hub_link::wake_last_active()?;
        if !json {
            println!("{}", if started { "Waking them in the window, one at a time. `twapp wake --last-active --dry-run` shows how far it is." } else { "Nothing to wake." });
        }
        record = read(&path())?;
    }
    let code = match &record.restart {
        Some(r) if dry_run && !r.settled() => 2,
        Some(r) if dry_run && r.sessions.iter().any(|s| s.outcome == Outcome::Failed) => 1,
        _ => 0,
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&Report { restart: record.restart.as_ref().map(Into::into) }).map_err(|e| e.to_string())?);
        return Ok(code);
    }
    let Some(restart) = record.restart else {
        println!("No restart has stopped a session's agent.");
        return Ok(0);
    };
    println!("{}; {} sessions had a running agent:", restart.cause(), restart.sessions.len());
    if let Some(hold) = restart.hold().filter(|_| !restart.settled()) {
        println!("  Not starting the next one yet: {}.", hold.text());
    }
    for s in &restart.sessions {
        let state = match (s.outcome, &s.error) {
            (Outcome::Failed, Some(e)) => format!("failed: {}", e),
            (Outcome::Told, _) => "woken and told what ended".to_string(),
            (outcome, _) => format!("{:?}", outcome).to_lowercase(),
        };
        println!("  [{}] {}  {}", state, s.agent.name, s.key);
        if s.agent.mid_turn {
            println!("      was in the middle of a turn");
        }
        for command in &s.agent.background {
            println!("      was running: {}", command);
        }
    }
    Ok(code)
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_reported_hold_carries_only_its_own_fields() {
        let disk = Hold { reason: HoldReason::LowDisk, value: 0, limit: 40, ..Default::default() };
        let v = serde_json::to_value(ReportHold::from(disk)).unwrap();
        assert_eq!(v, serde_json::json!({"reason": "low_disk", "value": 0, "limit": 40}));
        let memory = Hold { reason: HoldReason::LowMemory, free_percent: 20, min_free_percent: 25, ..Default::default() };
        let v = serde_json::to_value(ReportHold::from(memory)).unwrap();
        assert_eq!(v, serde_json::json!({"reason": "low_memory", "free_percent": 20, "min_free_percent": 25}));
    }
    use super::*;

    fn agent(name: &str, since: &str, background: &[&str]) -> Agent {
        Agent { name: name.into(), since: since.into(), mid_turn: false, background: background.iter().map(|b| b.to_string()).collect() }
    }

    fn first_boot() -> Boot {
        Boot { id: Some("boot-1".into()), at: Some("2030-01-01T09:30:00+00:00".into()) }
    }

    fn second_boot() -> Boot {
        Boot { id: Some("boot-2".into()), at: Some("2030-01-02T09:30:00+00:00".into()) }
    }

    fn running() -> Record {
        let mut record = Record::default();
        assert!(!record.on_host(&first_boot(), Some(10), chrono::Utc::now()), "a first run has nothing to wake");
        record.observe(
            vec![
                ("/w/idle".into(), Seen::Running(agent("Idle", "2030-01-02T03:00:00Z", &[]))),
                ("/w/older".into(), Seen::Running(agent("Older", "2030-01-01T03:00:00Z", &[]))),
                ("/w/watching".into(), Seen::Running(agent("Watching", "2029-12-30T03:00:00Z", &["`watch.sh`"]))),
            ],
            &mut HashMap::new(),
            Instant::now(),
        );
        record
    }

    #[test]
    fn a_restart_of_the_mac_or_the_host_leaves_every_agent_to_wake() {
        for (boot, host, machine) in [(second_boot(), 10, true), (first_boot(), 11, false)] {
            let mut record = running();
            assert!(!record.on_host(&first_boot(), Some(10), chrono::Utc::now()), "the window reopened; its agents still run");
            assert!(record.on_host(&boot, Some(host), chrono::Utc::now()));
            let restart = record.restart.clone().unwrap();
            assert_eq!(restart.sessions.iter().map(|s| s.agent.name.as_str()).collect::<Vec<_>>(), ["Watching", "Idle", "Older"]);
            assert_eq!((restart.booted_at.is_some(), restart.started, record.agents.len()), (machine, false, 0));
            assert!(!record.on_host(&boot, Some(host), chrono::Utc::now()), "found once");
        }
    }

    #[test]
    fn a_session_stopped_or_closed_on_purpose_is_forgotten_at_once_and_one_that_ended_after_a_while() {
        let mut record = running();
        let (mut ended, start) = (HashMap::new(), Instant::now());
        let seen = || vec![("/w/idle".to_string(), Seen::Stopped), ("/w/watching".to_string(), Seen::Ended)];
        record.observe(seen(), &mut ended, start);
        assert_eq!(record.agents.keys().collect::<Vec<_>>(), ["/w/watching"], "a shutdown can end agents just before the window");
        assert_eq!(record.agents["/w/watching"].background.len(), 1);
        record.observe(seen(), &mut ended, start + ENDED_FOR);
        assert!(record.agents.is_empty());
    }

    #[test]
    fn a_second_restart_keeps_what_the_first_left_unwoken_and_untold() {
        let mut record = running();
        record.on_host(&second_boot(), Some(20), chrono::Utc::now());
        let sessions = &mut record.restart.as_mut().unwrap().sessions;
        sessions[0].outcome = Outcome::Woken;
        sessions[1].outcome = Outcome::Told;
        record.observe(vec![("/w/watching".into(), Seen::Starting("Watching".into()))], &mut HashMap::new(), Instant::now());
        let third = Boot { id: Some("boot-3".into()), at: None };
        assert!(record.on_host(&third, Some(30), chrono::Utc::now()));
        let restart = record.restart.unwrap();
        let left: Vec<(&str, usize)> = restart.sessions.iter().map(|s| (s.key.as_str(), s.agent.background.len())).collect();
        assert_eq!(left, [("/w/watching", 1), ("/w/older", 0)]);
        assert!(restart.sessions.iter().all(|s| s.outcome == Outcome::Waiting));
    }

    #[test]
    fn a_boot_the_system_does_not_name_is_no_restart() {
        let mut record = running();
        let before = record.clone();
        assert!(!record.on_host(&Boot { id: None, at: None }, Some(10), chrono::Utc::now()));
        assert_eq!(record, before);
    }

    #[test]
    fn commands_are_forgotten_once_told_and_a_restart_once_done_with() {
        let now = chrono::Utc::now();
        let mut record = running();
        record.on_host(&second_boot(), Some(20), now);
        let restart = record.restart.as_mut().unwrap();
        restart.dismissed = true;
        restart.sessions.iter_mut().for_each(|s| s.outcome = Outcome::Woken);
        record.tidy(now);
        assert_eq!(record.restart.as_ref().unwrap().sessions[0].agent.background.len(), 1, "still to be told");
        record.restart.as_mut().unwrap().sessions[0].outcome = Outcome::Told;
        record.restart.as_mut().unwrap().dismissed = false;
        record.tidy(now);
        assert!(record.restart.as_ref().unwrap().sessions[0].agent.background.is_empty());
        record.tidy(now + chrono::Duration::days(2));
        assert!(record.restart.is_none());
    }

    #[test]
    fn starting_again_takes_the_failed_ones_too() {
        let mut record = running();
        record.on_host(&second_boot(), Some(20), chrono::Utc::now());
        let mut restart = record.restart.unwrap();
        restart.sessions.iter_mut().for_each(|s| s.outcome = Outcome::Told);
        assert!(!restart.start());
        restart.sessions[1].outcome = Outcome::Failed;
        assert!(restart.start() && restart.started);
        assert_eq!(restart.sessions[1].outcome, Outcome::Waiting);
    }

    #[test]
    fn the_message_says_what_ended() {
        let mut record = running();
        record.on_host(&second_boot(), Some(20), chrono::Utc::now());
        let mut restart = record.restart.unwrap();
        assert!(restart.sessions[0].has_news() && !restart.sessions[1].has_news());
        let text = restart.message(&restart.sessions[0]);
        assert!(text.contains("The Mac restarted at ") && text.contains("\n- `watch.sh`\n") && !text.contains("middle of a turn"), "{}", text);
        restart.sessions[1].agent.mid_turn = true;
        assert!(restart.message(&restart.sessions[1]).contains("middle of a turn"));
    }

    #[test]
    fn the_boot_time_and_a_commands_label_are_read() {
        assert_eq!(boot_time("{ sec = 1893576600, usec = 12 } Wed Jan  2 09:30:00 2030").as_deref(), Some("2030-01-02T09:30:00+00:00"));
        assert_eq!(boot_time("nonsense"), None);
        assert_eq!(label(Some("Watch the PRs"), "cd /w &&\n  ./watch.sh"), "Watch the PRs (`cd /w && ./watch.sh`)");
        assert_eq!(label(None, "make"), "`make`");
    }

    #[test]
    fn the_report_is_an_object_with_or_without_a_restart() {
        let none = serde_json::to_value(Report { restart: None }).unwrap();
        assert_eq!(none, serde_json::json!({"restart": null}));
        let mut record = running();
        record.on_host(&second_boot(), Some(20), chrono::Utc::now());
        let report = serde_json::to_value(Report { restart: record.restart.as_ref().map(Into::into) }).unwrap();
        assert_eq!((&report["restart"]["settled"], &report["restart"]["sessions"][0]["outcome"]), (&serde_json::json!(false), &serde_json::json!("waiting")));
        assert_eq!(report["restart"]["sessions"][0]["directory"], "/w/watching");
    }

    #[test]
    fn the_record_survives_the_disk() {
        let dir = std::env::temp_dir().join(format!("twapp-last-active-{}", uuid::Uuid::new_v4()));
        let path = dir.join("last-active.json");
        assert_eq!(read(&path), Ok(Record::default()));
        let mut record = running();
        record.on_host(&second_boot(), Some(20), chrono::Utc::now());
        save(&path, &record).unwrap();
        assert_eq!(read(&path), Ok(record));
        for unreadable in ["{", r#"{"version": 99}"#] {
            std::fs::write(&path, unreadable).unwrap();
            assert!(read(&path).is_err());
            assert_eq!(open(&path), Record::default());
            assert_eq!(std::fs::read_to_string(dir.join("last-active.json.bad")).unwrap(), unreadable, "kept, not written over");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
