//! A journal of the user's work, one entry per work day, kept so days can be
//! looked back on and summarized into weeks, months and years.
//!
//! The window appends each session summary to an activity trail as it
//! arrives. Once a work day is over, the day's facts (the trail, prompts typed
//! that day, blockers, tangents, notes) are gathered from the session
//! directories and written with a model-written digest to
//! `days/<day>.json` and `days/<day>.md`. Weeks, months and years are
//! summarized from the days on request into `periods/`.
//!
//! Everything lives under `~/.local/share/twapp/journal/`.

pub mod cmd;
pub mod digest;
pub mod facts;
pub mod period;
pub mod render;
pub mod store;

use chrono::{DateTime, Duration, Local, NaiveDate, TimeZone, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

/// A work day starts at this local hour, so work past midnight counts toward
/// the day it continues.
pub const DAY_START_HOUR: i64 = 4;

pub fn default_root() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_default()
        .join(".local/share/twapp/journal")
}

/// The work day a moment falls on.
pub fn work_day(t: DateTime<Local>) -> NaiveDate {
    (t - Duration::hours(DAY_START_HOUR)).date_naive()
}

pub fn work_day_of(rfc3339: &str) -> Option<NaiveDate> {
    DateTime::parse_from_rfc3339(rfc3339)
        .ok()
        .map(|t| work_day(t.with_timezone(&Local)))
}

pub fn today() -> NaiveDate {
    work_day(Local::now())
}

/// When a work day starts and ends.
pub fn day_bounds(day: NaiveDate) -> (DateTime<Utc>, DateTime<Utc>) {
    let start = |d: NaiveDate| {
        let naive = d.and_hms_opt(0, 0, 0).unwrap_or_default() + Duration::hours(DAY_START_HOUR);
        Local
            .from_local_datetime(&naive)
            .earliest()
            .map(|t| t.with_timezone(&Utc))
            .unwrap_or_else(|| Utc.from_utc_datetime(&naive))
    };
    (start(day), start(day + Duration::days(1)))
}

/// One session summary, as the trail records it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Activity {
    pub at: String,
    pub key: String,
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_title: Option<String>,
    pub headline: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub doing: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tangent: Option<String>,
}

fn trail_path(root: &Path, day: NaiveDate) -> PathBuf {
    root.join("activity").join(format!("{}.jsonl", day))
}

/// The last headline and doing recorded per session, so a summary repeated
/// for the same work is not recorded twice.
static LAST: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// Append a summary to the day's trail unless it repeats the session's last
/// one. Returns whether it was written.
pub fn record(root: &Path, activity: &Activity) -> Result<bool, String> {
    let fingerprint = format!("{}\n{}", activity.headline, activity.doing);
    if activity.headline.trim().is_empty() {
        return Ok(false);
    }
    {
        let mut last = LAST.lock();
        let map = last.get_or_insert_with(HashMap::new);
        if map.get(&activity.key) == Some(&fingerprint) {
            return Ok(false);
        }
        map.insert(activity.key.clone(), fingerprint);
    }
    let day = work_day_of(&activity.at).unwrap_or_else(today);
    append(&trail_path(root, day), activity)?;
    Ok(true)
}

pub fn read_trail(root: &Path, day: NaiveDate) -> Vec<Activity> {
    read_lines(&trail_path(root, day))
}

/// How a program an agent ran ended, from its status feed. Kept apart from
/// the feed, which goes when its session is closed or after a day.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProgramRun {
    /// The feed's run id.
    pub run: String,
    /// When it ended.
    pub at: String,
    pub key: String,
    pub session: String,
    pub app: String,
    /// What it did, as it named it: "release api 2.4.1 to production".
    pub title: String,
    /// `done`, `failed`, `interrupted`, `waiting` when what it started waits
    /// on a person, or `lost` when it stopped without saying.
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msg: Option<String>,
}

impl ProgramRun {
    /// `None` for a command still running, one with no feed, and a program
    /// that does not name its work, such as a health check: its end alone says
    /// nothing about the day.
    pub fn of(key: &str, run: &crate::status::runs::Run) -> Option<ProgramRun> {
        use crate::status::feeds::FeedCondition;
        let feed = run.feed.as_ref()?;
        if run.state == crate::status::runs::RunState::Running || feed.condition == FeedCondition::Running {
            return None;
        }
        let outcome = match feed.end.as_ref().map(|e| (e.state.as_str(), e.exit)) {
            None => "lost",
            Some(("blocked", _)) => "waiting",
            Some(("idle", _)) => "interrupted",
            Some(("done", 0)) => "done",
            Some(_) => "failed",
        };
        Some(ProgramRun {
            run: feed.run.clone(),
            at: run.ended_at.clone()?,
            key: key.to_string(),
            session: String::new(),
            app: feed.app.clone(),
            title: feed.title.clone()?,
            outcome: outcome.to_string(),
            msg: feed.end.as_ref().map(|e| e.msg.clone()),
        })
    }
}

fn programs_path(root: &Path, day: NaiveDate) -> PathBuf {
    root.join("programs").join(format!("{}.jsonl", day))
}

/// Append a program's end to its day, once per run. Returns whether it was
/// written.
pub fn record_program(root: &Path, program: &ProgramRun) -> Result<bool, String> {
    let day = work_day_of(&program.at).unwrap_or_else(today);
    if read_programs(root, day).iter().any(|p| p.run == program.run) {
        return Ok(false);
    }
    append(&programs_path(root, day), program)?;
    Ok(true)
}

pub fn read_programs(root: &Path, day: NaiveDate) -> Vec<ProgramRun> {
    read_lines(&programs_path(root, day))
}

fn append<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {}", parent.display(), e))?;
    }
    let line = serde_json::to_string(value).map_err(|e| e.to_string())?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("open {}: {}", path.display(), e))?;
    writeln!(file, "{}", line).map_err(|e| format!("write {}: {}", path.display(), e))
}

fn read_lines<T: serde::de::DeserializeOwned>(path: &Path) -> Vec<T> {
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    std::io::BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str(&line).ok())
        .collect()
}

/// Days with a trail, oldest first.
pub fn trail_days(root: &Path) -> Vec<NaiveDate> {
    let mut days: Vec<NaiveDate> = std::fs::read_dir(root.join("activity"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            name.strip_suffix(".jsonl")?.parse().ok()
        })
        .collect();
    days.sort();
    days
}

/// Parse a day as `YYYY-MM-DD`, `today` or `yesterday`.
pub fn parse_day(text: &str) -> Option<NaiveDate> {
    match text {
        "today" => Some(today()),
        "yesterday" => Some(today() - Duration::days(1)),
        other => other.parse().ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_past_midnight_counts_toward_the_day_before() {
        let late = Local.with_ymd_and_hms(2026, 9, 23, 1, 30, 0).unwrap();
        let morning = Local.with_ymd_and_hms(2026, 9, 23, 9, 0, 0).unwrap();
        assert_eq!(work_day(late).to_string(), "2026-09-22");
        assert_eq!(work_day(morning).to_string(), "2026-09-23");
        let (start, end) = day_bounds("2026-09-22".parse().unwrap());
        assert!(start < late.with_timezone(&Utc) && late.with_timezone(&Utc) < end);
        assert!(morning.with_timezone(&Utc) >= end);
    }

    fn ended(state: &str, feed: serde_json::Value) -> crate::status::runs::Run {
        let mut detail = serde_json::json!({
            "run": "r1", "app": "shipit", "version": "1.42.0", "title": "release api 2.4.1 to production", "condition": "ended",
            "root": null, "records": [], "links": [], "actions": [], "notes": [], "end": null, "children": [],
        });
        detail.as_object_mut().unwrap().extend(feed.as_object().unwrap().clone());
        serde_json::from_value(serde_json::json!({
            "id": "t", "task_id": null, "kind": "shell", "description": null, "command": "shipit release", "background": true,
            "started_at": "2026-09-22T10:00:00Z", "ended_at": "2026-09-22T10:05:00Z", "state": state, "exit_code": 0,
            "output_path": null, "last_event": null, "feed": detail,
        }))
        .unwrap()
    }

    #[test]
    fn a_program_is_kept_by_how_its_feed_says_it_ended() {
        let end = |state: &str, exit: i64| serde_json::json!({"end": {"state": state, "kind": null, "exit": exit, "msg": "m"}});
        let outcome = |run: &crate::status::runs::Run| ProgramRun::of("/s/a", run).map(|p| p.outcome);
        assert_eq!(outcome(&ended("done", end("done", 0))).as_deref(), Some("done"));
        assert_eq!(outcome(&ended("failed", end("error", 1))).as_deref(), Some("failed"));
        assert_eq!(outcome(&ended("stopped", end("idle", 130))).as_deref(), Some("interrupted"));
        assert_eq!(outcome(&ended("done", end("blocked", 0))).as_deref(), Some("waiting"));
        assert_eq!(outcome(&ended("stopped", serde_json::json!({"condition": "lost"}))).as_deref(), Some("lost"));
        assert_eq!(outcome(&ended("running", end("done", 0))), None, "the command goes on");
        assert_eq!(outcome(&ended("done", serde_json::json!({"condition": "running"}))), None, "the program outlives its command");
        let mut untitled = end("done", 0);
        untitled["title"] = serde_json::Value::Null;
        assert_eq!(outcome(&ended("done", untitled)), None, "a program that does not name its work");
        let mut plain = ended("done", end("done", 0));
        plain.feed = None;
        assert_eq!(outcome(&plain), None);
    }

    #[test]
    fn a_programs_end_is_recorded_once_on_its_day() {
        let root = std::env::temp_dir().join(format!("twapp-journal-{}", uuid::Uuid::new_v4()));
        let mut p = ProgramRun::of("/s/a", &ended("done", serde_json::json!({"end": {"state": "done", "kind": null, "exit": 0, "msg": "serves 2.4.1"}}))).unwrap();
        p.at = Local.with_ymd_and_hms(2026, 9, 23, 1, 0, 0).unwrap().to_rfc3339();
        assert!(record_program(&root, &p).unwrap());
        assert!(!record_program(&root, &p).unwrap());
        assert!(record_program(&root, &ProgramRun { run: "r2".into(), ..p.clone() }).unwrap());
        let day: NaiveDate = "2026-09-22".parse().unwrap();
        assert_eq!(read_programs(&root, day).iter().map(|p| p.run.as_str()).collect::<Vec<_>>(), ["r1", "r2"]);
        assert!(trail_days(&root).is_empty(), "a program's end alone makes no day with activity");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_trail_skips_a_repeated_summary() {
        let root = std::env::temp_dir().join(format!("twapp-journal-{}", uuid::Uuid::new_v4()));
        let at = Local.with_ymd_and_hms(2026, 9, 22, 10, 0, 0).unwrap().to_rfc3339();
        let a = Activity { at: at.clone(), key: "/s/trail-test".into(), session: "a".into(), headline: "Fix login".into(), ..Default::default() };
        assert!(record(&root, &a).unwrap());
        assert!(!record(&root, &a).unwrap());
        let b = Activity { headline: "Open the PR".into(), ..a.clone() };
        assert!(record(&root, &b).unwrap());
        let day: NaiveDate = "2026-09-22".parse().unwrap();
        assert_eq!(read_trail(&root, day).len(), 2);
        assert_eq!(trail_days(&root), vec![day]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
