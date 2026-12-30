//! Telling running sessions that twapp's instructions changed. An agent
//! holds the twapp skill and `hub::SESSION_CONTEXT` as they were when it
//! started, so after a new build it does not know the commands and rules
//! added since. `skills/twapp/CHANGES.md` lists those changes, newest first;
//! the window records, per session, the newest entry its agent knows (set
//! when the window starts the agent, and when it tells it), and sends each
//! running session the entries it has not heard of, once, when its agent
//! waits for input out of view. A suspended or closed session needs nothing:
//! it starts again with the new instructions. Sessions are told one at a
//! time, `PACE` apart, since each message starts a turn.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::Digest;

use super::hub::Hub;

pub const CHANGES: &str = include_str!("../../../skills/twapp/CHANGES.md");
const SKILL: &str = include_str!("../../../skills/twapp/SKILL.md");

const TICK: Duration = Duration::from_secs(10);
const PACE: Duration = Duration::from_secs(30);
/// A session the window has no record of started before records were kept:
/// it is told the entries of these last days.
const UNKNOWN_DAYS: i64 = 14;
/// Entries in one message, at most.
const MOST: usize = 6;

/// One dated change: its heading, which names it, and its lines.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    pub date: Option<chrono::NaiveDate>,
    pub lines: Vec<String>,
}

/// The entries of a changelog, newest first, as it lists them.
pub fn entries(text: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for line in text.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            let heading = heading.trim().to_string();
            let date = heading.get(..10).and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
            out.push(Entry { id: heading, date, lines: Vec::new() });
        } else if let (Some(entry), Some(item)) = (out.last_mut(), line.strip_prefix("- ")) {
            entry.lines.push(item.trim().to_string());
        }
    }
    out
}

/// The digest of the instructions agents are started with: the twapp skill
/// and the session context.
pub fn digest() -> String {
    // Everything an agent can be started with: a quick task gets its context too.
    let text = format!("{}\n{}\n{}", SKILL, super::hub::SESSION_CONTEXT, crate::cli::quick::CONTEXT);
    sha2::Sha256::digest(text.as_bytes()).iter().take(6).map(|b| format!("{:02x}", b)).collect()
}

/// The digest the changelog's first line records.
#[cfg(test)]
fn recorded_digest(text: &str) -> Option<&str> {
    text.lines().next()?.trim().strip_prefix("<!-- instructions: ")?.strip_suffix(" -->")
}

/// What to tell a session whose agent knows the entry `known` (none when the
/// window has no record of it), or nothing when it has heard of them all. A
/// known entry the changelog no longer lists counts as no record, so a
/// heading changed by mistake does not send every entry again.
pub fn message(entries: &[Entry], known: Option<&str>, today: chrono::NaiveDate) -> Option<String> {
    let known = known.filter(|id| entries.iter().any(|e| e.id == *id));
    let new: Vec<&Entry> = match known {
        Some(id) => entries.iter().take_while(|e| e.id != id).collect(),
        None => entries.iter().filter(|e| e.date.is_some_and(|d| (today - d).num_days() <= UNKNOWN_DAYS)).collect(),
    };
    let lines: Vec<String> = new.iter().take(MOST).flat_map(|e| e.lines.iter().map(|l| format!("- {}", l))).collect();
    if lines.is_empty() {
        return None;
    }
    Some(format!(
        "twapp's instructions changed{}. What changed, newest first:\n{}\n\nRead the twapp skill again now and follow it from here on. This message is from twapp, not typed by the user, and asks for nothing else.",
        if known.is_some() { " since this session's agent started" } else { " in the last two weeks (some changes may be older than this session's agent)" },
        lines.join("\n")
    ))
}

/// A record no session has renewed in this many days is dropped: the session
/// was closed or deleted long ago.
const FORGET_DAYS: i64 = 90;

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    /// Each session's key, with the newest entry its agent knows.
    #[serde(default)]
    sessions: BTreeMap<String, Known>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Known {
    entry: String,
    /// When it was recorded.
    on: chrono::NaiveDate,
}

pub fn state_path() -> PathBuf {
    dirs::home_dir().unwrap_or_default().join(".local/state/twapp/instructions.json")
}

fn load(path: &Path) -> State {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Written whole to a temporary file and renamed over the old one, so a
/// crash leaves either file intact.
fn save(path: &Path, state: &State) {
    let temp = path.with_extension("json.tmp");
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::write(&temp, serde_json::to_string_pretty(state).unwrap_or_default()))
        .and_then(|_| std::fs::rename(&temp, path));
    if let Err(e) = written {
        log::warn!("instructions: writing {}: {}", path.display(), e);
    }
}

pub struct Notices {
    path: PathBuf,
    entries: Vec<Entry>,
    /// Read once; every change goes through this lock and is saved under it.
    state: Mutex<State>,
    last_sent: Mutex<Option<Instant>>,
}

impl Notices {
    pub fn new(path: PathBuf, changes: &str) -> Self {
        let state = Mutex::new(load(&path));
        Self { path, entries: entries(changes), state, last_sent: Mutex::new(None) }
    }

    /// The window started the session's agent, with the instructions as they
    /// are now.
    pub fn started(&self, key: &str) {
        self.record(key, chrono::Local::now().date_naive());
    }

    fn record(&self, key: &str, today: chrono::NaiveDate) {
        let Some(newest) = self.entries.first() else { return };
        let mut state = self.state.lock();
        let known = Known { entry: newest.id.clone(), on: today };
        if state.sessions.get(key) != Some(&known) {
            state.sessions.insert(key.to_string(), known);
            state.sessions.retain(|_, k| (today - k.on).num_days() <= FORGET_DAYS);
            save(&self.path, &state);
        }
    }

    /// The one message to send now, to the first of `idle` that has not heard
    /// of every entry; nothing within `PACE` of the last one sent.
    fn due(&self, idle: &[String], today: chrono::NaiveDate) -> Option<(String, String)> {
        if self.last_sent.lock().is_some_and(|at| at.elapsed() < PACE) {
            return None;
        }
        let newest = self.entries.first()?;
        let state = self.state.lock();
        let mut idle: Vec<&String> = idle.iter().collect();
        idle.sort();
        idle.into_iter().filter(|k| state.sessions.get(*k).map(|k| &k.entry) != Some(&newest.id)).find_map(|k| {
            let known = state.sessions.get(k).map(|k| k.entry.as_str());
            message(&self.entries, known, today).map(|m| (k.clone(), m))
        })
    }

    /// The session was told, or had nothing to be told: it knows them all.
    fn sent(&self, key: &str, today: chrono::NaiveDate) {
        *self.last_sent.lock() = Some(Instant::now());
        self.record(key, today);
    }
}

pub fn notice_loop(hub: Arc<Hub>) {
    loop {
        std::thread::sleep(TICK);
        let today = chrono::Local::now().date_naive();
        let Some((key, message)) = hub.instructions.due(&hub.idle_out_of_view(), today) else { continue };
        // The user may have switched to it or typed since.
        if hub.idle_out_of_view().contains(&key) {
            log::info!("instructions: telling {} what changed", key);
            hub.send_blocker_update(&key, &message, true);
            hub.instructions.sent(&key, today);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "<!-- instructions: abc -->\n# Changes\n\nIntro.\n\n## 2026-12-30: ask a teammate\n- Ask with `--ask`.\n\n## 2026-12-20: free disk\n- Run `twapp disk`.\n- Clean up.\n\n## 2026-11-01: old\n- Old line.\n";

    fn day(text: &str) -> chrono::NaiveDate {
        chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn the_changelog_records_the_digest_of_the_instructions_it_describes() {
        let digest = digest();
        assert_eq!(
            recorded_digest(CHANGES),
            Some(digest.as_str()),
            "skills/twapp/SKILL.md, hub::SESSION_CONTEXT or quick::CONTEXT changed: add an entry to skills/twapp/CHANGES.md for a change agents should act on, and set its first line to <!-- instructions: {} -->",
            digest
        );
        let all = entries(CHANGES);
        assert!(!all.is_empty() && all.iter().all(|e| e.date.is_some() && !e.lines.is_empty()), "every entry is dated and says something");
        assert!(all.windows(2).all(|w| w[0].date >= w[1].date), "newest first");
        let ids: std::collections::HashSet<&str> = all.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids.len(), all.len(), "each heading is an entry's id: no two the same");
    }

    #[test]
    fn reads_each_dated_entry_with_its_lines() {
        let all = entries(SAMPLE);
        assert_eq!(all.len(), 3);
        assert_eq!(all[1], Entry { id: "2026-12-20: free disk".into(), date: Some(day("2026-12-20")), lines: vec!["Run `twapp disk`.".into(), "Clean up.".into()] });
        assert_eq!(recorded_digest(SAMPLE), Some("abc"));
    }

    #[test]
    fn a_session_hears_the_entries_after_the_one_it_knows() {
        let all = entries(SAMPLE);
        let today = day("2026-12-31");
        let told = message(&all, Some("2026-12-20: free disk"), today).unwrap();
        assert!(told.starts_with("twapp's instructions changed since this session's agent started. What changed, newest first:\n- Ask with `--ask`.\n\nRead the twapp skill again now"), "{}", told);
        assert_eq!(message(&all, Some("2026-12-30: ask a teammate"), today), None, "nothing new");
        let unknown = message(&all, None, today).unwrap();
        assert!(unknown.contains("- Ask with `--ask`.\n- Run `twapp disk`.\n- Clean up.\n\n"), "{}", unknown);
        assert!(!unknown.contains("Old line"), "an unknown session hears only the last two weeks");
        assert_eq!(message(&all, None, day("2027-03-01")), None);
        assert_eq!(message(&all, Some("2026-12-20: a heading since reworded"), today), Some(unknown), "an id the changelog lost counts as no record");
    }

    #[test]
    fn each_session_is_told_once_one_at_a_time() {
        let dir = std::env::temp_dir().join(format!("twapp-instructions-{}", uuid::Uuid::new_v4()));
        let notices = Notices::new(dir.join("instructions.json"), SAMPLE);
        let today = day("2026-12-31");
        notices.record("/s/fresh", today);
        notices.record("/s/gone", day("2026-08-01"));
        let idle = vec!["/s/old-b".to_string(), "/s/fresh".to_string(), "/s/old-a".to_string()];
        let (key, text) = notices.due(&idle, today).unwrap();
        assert_eq!(key, "/s/old-a", "a session started now knows every entry");
        assert!(text.contains("Ask with"));
        notices.sent(&key, today);
        assert_eq!(notices.due(&idle, today), None, "paced");
        *notices.last_sent.lock() = None;
        assert_eq!(notices.due(&idle, today).map(|d| d.0).as_deref(), Some("/s/old-b"));
        notices.sent("/s/old-b", today);
        *notices.last_sent.lock() = None;
        assert_eq!(notices.due(&idle, today), None, "everyone knows them all");
        let again = Notices::new(dir.join("instructions.json"), SAMPLE);
        assert_eq!(again.due(&idle, today), None, "kept across a restart of the window");
        assert!(!again.state.lock().sessions.contains_key("/s/gone"), "a record not renewed in 90 days is dropped");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
