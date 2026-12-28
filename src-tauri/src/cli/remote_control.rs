//! `twapp remote-control`: which Claude sessions have Remote Control on, and
//! turning it back on where a login change ended it. The window decides and
//! types (`gui::remote_control`); this picks the sessions, one at a time, and
//! watches each until Claude Code reports itself connected. A session's link
//! is never printed: it opens the session for its account.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::hub_link;
use crate::gui::remote_control::Outcome;
use crate::status::claude::ClaudeStatusFile;
use crate::status::remote_control::{last_event, standing, Event, Link, Standing};
use crate::status::StatusRoots;

/// A session in the window whose Claude agent runs.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Found {
    name: String,
    dir: String,
    /// `None` when its files could not be read; `error` says why.
    state: Option<Standing>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Ended {
    Connected,
    /// A dry run found it ready.
    WouldRestore,
    Skipped,
    NotConfirmed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Report {
    name: String,
    dir: String,
    result: Ended,
    #[serde(skip_serializing_if = "Option::is_none")]
    why: Option<String>,
}

fn status_file(roots: &StatusRoots, pid: u64) -> Result<ClaudeStatusFile, String> {
    let text = std::fs::read_to_string(roots.claude_sessions.join(format!("{}.json", pid)))
        .map_err(|e| format!("Claude Code's status file for it could not be read: {}", e))?;
    serde_json::from_str(&text).map_err(|e| format!("Claude Code's status file for it could not be read: {}", e))
}

/// The window's sessions with a Claude agent running, from its snapshot.
fn running_claude(snapshot: &serde_json::Value, roots: &StatusRoots) -> Vec<Found> {
    let sessions = snapshot["sessions"].as_array().map(Vec::as_slice).unwrap_or_default();
    sessions
        .iter()
        .filter(|s| s["provider"] == "claude")
        .filter_map(|s| {
            let dir = s["key"].as_str()?;
            let pid = s["status"]["harness_pid"].as_u64()?;
            let read = || -> Result<Standing, String> {
                let file = status_file(roots, pid)?;
                let transcript = match (s["status"]["transcript_path"].as_str(), file.remote_control) {
                    (Some(path), _) => path,
                    // No conversation yet, so nothing to have lost.
                    (None, Link::Never) => return Ok(Standing::NeverUsed),
                    (None, Link::On) => return Ok(Standing::On),
                    (None, Link::Off) => return Err("its conversation file was not found".into()),
                };
                standing(&file, Path::new(transcript))
                    .map(|(standing, _)| standing)
                    .map_err(|e| format!("its conversation file could not be read: {}", e))
            };
            let read = read();
            Some(Found {
                name: super::view_name(Some(s), dir),
                dir: dir.to_string(),
                state: read.as_ref().ok().copied(),
                error: read.err(),
            })
        })
        .collect()
}

/// The sessions to say something about: the named ones, else those that had
/// Remote Control on and do not have it now, or whose files do not say.
/// `Ok`: the window is asked to restore it. `Err`: why it is skipped.
fn choose(found: Vec<Found>, named: &[String]) -> Vec<(Found, Result<(), String>)> {
    let answer = |f: Found| {
        let why = match (f.state, &f.error) {
            (Some(state), _) => state.refusal(!named.is_empty()).map(str::to_string),
            (None, error) => Some(error.clone().unwrap_or_default()),
        };
        (f, why.map_or(Ok(()), Err))
    };
    if named.is_empty() {
        return found.into_iter().filter(|f| !matches!(f.state, Some(Standing::On | Standing::NeverUsed))).map(answer).collect();
    }
    let mut seen = std::collections::HashSet::new();
    named
        .iter()
        .filter(|dir| seen.insert(dir.as_str()))
        .map(|dir| match found.iter().find(|f| f.dir == **dir) {
            Some(f) => answer(f.clone()),
            None => {
                let f = Found { name: dir.clone(), dir: dir.clone(), state: None, error: None };
                (f, Err("no Claude agent runs for it in the window".to_string()))
            }
        })
        .collect()
}

/// What a session's files say about the command just entered; `None`: nothing yet.
fn came_of(file: &ClaudeStatusFile, last: Option<Event>) -> Option<Result<(), String>> {
    if file.remote_control == Link::On && last == Some(Event::Connected) {
        return Some(Ok(()));
    }
    if file.status.as_deref() == Some("waiting") {
        return Some(Err(format!(
            "{} opened a dialog ({}); answer it in its terminal",
            crate::gui::remote_control::COMMAND,
            file.waiting_for.as_deref().unwrap_or("unnamed")
        )));
    }
    None
}

fn watch(roots: &StatusRoots, pid: u32, transcript: &Path, from: u64, timeout: Duration) -> (Result<(), String>, bool) {
    let until = Instant::now() + timeout;
    let (mut from, mut last) = (from, None);
    loop {
        if let Ok((event, end)) = last_event(transcript, from) {
            from = end;
            last = event.map(|l| l.event).or(last);
        }
        let Ok(file) = status_file(roots, pid.into()) else {
            return (Err("its agent stopped".into()), false);
        };
        if let Some(outcome) = came_of(&file, last) {
            let dialog = outcome.is_err();
            return (outcome, dialog);
        }
        if Instant::now() >= until {
            return (Err(format!("it did not report itself connected within {} s; its terminal shows why", timeout.as_secs())), false);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Go through the chosen sessions one at a time. `ask` has the window enter
/// the command; `watched` waits for what came of it and says whether that was
/// a dialog, which ends the run: the next session would open the same one.
fn go(
    chosen: Vec<(Found, Result<(), String>)>,
    mut ask: impl FnMut(&str) -> Result<Outcome, String>,
    mut watched: impl FnMut(u32, &Path, u64) -> (Result<(), String>, bool),
    mut each: impl FnMut(&Report),
) -> Vec<Report> {
    let mut halted: Option<String> = None;
    let mut reports = Vec::new();
    for (found, choice) in chosen {
        let (result, why) = match (choice, &halted) {
            (Err(why), _) => (Ended::Skipped, Some(why)),
            (Ok(()), Some(name)) => (Ended::Skipped, Some(format!("not tried: a dialog opened in {}", name))),
            (Ok(()), None) => match ask(&found.dir) {
                Ok(Outcome::Ready) => (Ended::WouldRestore, None),
                Ok(Outcome::Skipped { why }) => (Ended::Skipped, Some(why)),
                Ok(Outcome::Stopped { why }) | Err(why) => (Ended::NotConfirmed, Some(why)),
                Ok(Outcome::Entered { pid, transcript, from }) => match watched(pid, &transcript, from) {
                    (Ok(()), _) => (Ended::Connected, None),
                    (Err(why), dialog) => {
                        if dialog {
                            halted = Some(found.name.clone());
                        }
                        (Ended::NotConfirmed, Some(why))
                    }
                },
            },
        };
        let report = Report { name: found.name, dir: found.dir, result, why };
        each(&report);
        reports.push(report);
    }
    reports
}

fn line(r: &Report) -> String {
    let result = match r.result {
        Ended::Connected => "connected",
        Ended::WouldRestore => "would be restored",
        Ended::Skipped => "skipped",
        Ended::NotConfirmed => "not confirmed",
    };
    match &r.why {
        Some(why) => format!("{}: {}: {}\n  {}", r.name, result, why, r.dir),
        None => format!("{}: {}\n  {}", r.name, result, r.dir),
    }
}

fn exit_code(reports: &[Report]) -> i32 {
    if reports.iter().any(|r| r.result == Ended::NotConfirmed) {
        1
    } else if reports.iter().any(|r| r.result == Ended::Skipped) {
        2
    } else {
        0
    }
}

fn print_json(v: &impl Serialize) {
    println!("{}", serde_json::to_string_pretty(v).expect("names, paths and states serialize"));
}

pub fn cmd_restore(dirs: &[String], dry_run: bool, json: bool, timeout: u64) -> i32 {
    let roots = StatusRoots::from_home();
    let snapshot = match hub_link::snapshot() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Error: {}", e);
            return 1;
        }
    };
    let named: Vec<String> = dirs.iter().map(|d| super::target_dir(Some(d))).collect();
    let chosen = choose(running_claude(&snapshot, &roots), &named);
    let reports = go(
        chosen,
        |dir| hub_link::restore_remote_control(dir, dry_run, !named.is_empty()),
        |pid, transcript: &Path, from| watch(&roots, pid, &PathBuf::from(transcript), from, Duration::from_secs(timeout)),
        |r| {
            if !json {
                println!("{}", line(r));
            }
        },
    );
    if json {
        print_json(&serde_json::json!({ "dry_run": dry_run, "sessions": reports }));
    } else if reports.is_empty() {
        println!("No session in the window lost Remote Control to a login change.");
    }
    exit_code(&reports)
}

fn state_text(f: &Found) -> &str {
    match f.state {
        Some(Standing::On) => "on",
        Some(Standing::LostAtLogin) => "lost to a login change",
        Some(Standing::LostBeforeRestart) => "lost to a login change before its agent was last started",
        Some(Standing::TurnedOff) => "turned off by the user",
        Some(Standing::Tried) => "off; /remote-control was entered since and did not connect",
        Some(Standing::LostOtherwise) => "ended for a reason other than a login change",
        Some(Standing::Unknown) => "off; the conversation does not say how",
        Some(Standing::NeverUsed) => "never on",
        None => f.error.as_deref().unwrap_or("unknown"),
    }
}

pub fn cmd_list(json: bool) -> i32 {
    let snapshot = match hub_link::snapshot() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Error: {}", e);
            return 1;
        }
    };
    let found = running_claude(&snapshot, &StatusRoots::from_home());
    if json {
        print_json(&serde_json::json!({ "sessions": found }));
        return 0;
    }
    let (never, used): (Vec<_>, Vec<_>) = found.iter().partition(|f| f.state == Some(Standing::NeverUsed));
    for f in &used {
        println!("{}: {}\n  {}", f.name, state_text(f), f.dir);
    }
    println!("{} running Claude session(s) never had Remote Control on.", never.len());
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, state: Standing) -> Found {
        Found { name: name.into(), dir: format!("/w/{}", name), state: Some(state), error: None }
    }

    fn every() -> Vec<Found> {
        let mut all: Vec<Found> = [
            ("on", Standing::On),
            ("lost", Standing::LostAtLogin),
            ("restarted", Standing::LostBeforeRestart),
            ("off", Standing::TurnedOff),
            ("tried", Standing::Tried),
            ("policy", Standing::LostOtherwise),
            ("unknown", Standing::Unknown),
            ("never", Standing::NeverUsed),
        ]
        .map(|(n, s)| found(n, s))
        .into();
        all.push(Found { name: "unread".into(), dir: "/w/unread".into(), state: None, error: Some("its files are gone".into()) });
        all
    }

    #[test]
    fn only_sessions_that_lost_it_to_a_login_change_are_restored() {
        let picked = choose(every(), &[]);
        let restored: Vec<&str> = picked.iter().filter(|(_, c)| c.is_ok()).map(|(f, _)| f.name.as_str()).collect();
        assert_eq!(restored, ["lost"]);
        let skipped: Vec<&str> = picked.iter().filter(|(_, c)| c.is_err()).map(|(f, _)| f.name.as_str()).collect();
        assert_eq!(skipped, ["restarted", "off", "tried", "policy", "unknown", "unread"], "on and never on are not worth a line");
    }

    #[test]
    fn naming_a_session_restores_it_only_after_a_login_change() {
        let named: Vec<String> = ["on", "lost", "restarted", "off", "never", "elsewhere", "lost"].iter().map(|n| format!("/w/{}", n)).collect();
        let picked = choose(every(), &named);
        let got: Vec<(&str, bool)> = picked.iter().map(|(f, c)| (f.dir.as_str(), c.is_ok())).collect();
        assert_eq!(
            got,
            [("/w/on", false), ("/w/lost", true), ("/w/restarted", true), ("/w/off", false), ("/w/never", false), ("/w/elsewhere", false)]
        );
    }

    #[test]
    fn a_dialog_ends_the_run() {
        let chosen: Vec<_> = ["a", "b", "c", "d"].iter().map(|n| (found(n, Standing::LostAtLogin), Ok(()))).collect();
        let mut asked = Vec::new();
        let reports = go(
            chosen,
            |dir| {
                asked.push(dir.to_string());
                Ok(match dir {
                    "/w/a" => Outcome::Entered { pid: 1, transcript: "/t".into(), from: 0 },
                    "/w/b" => Outcome::Skipped { why: "a turn is running".into() },
                    _ => Outcome::Entered { pid: 2, transcript: "/t".into(), from: 0 },
                })
            },
            |pid, _, _| if pid == 1 { (Ok(()), false) } else { (Err("a dialog".into()), true) },
            |_| {},
        );
        assert_eq!(asked, ["/w/a", "/w/b", "/w/c"]);
        let results: Vec<Ended> = reports.iter().map(|r| r.result).collect();
        assert_eq!(results, [Ended::Connected, Ended::Skipped, Ended::NotConfirmed, Ended::Skipped]);
        assert_eq!(reports[3].why.as_deref(), Some("not tried: a dialog opened in c"));
        assert_eq!(exit_code(&reports), 1);
        assert_eq!(exit_code(&reports[..2]), 2);
        assert_eq!(exit_code(&reports[..1]), 0);
        assert_eq!(line(&reports[1]), "b: skipped: a turn is running\n  /w/b");
    }

    #[test]
    fn connected_needs_the_status_file_and_the_conversation() {
        let file = |json: &str| serde_json::from_str::<ClaudeStatusFile>(json).unwrap();
        let on = file(r#"{"pid":1,"status":"idle","bridgeSessionId":"example"}"#);
        assert_eq!(came_of(&on, Some(Event::Connected)), Some(Ok(())));
        assert_eq!(came_of(&on, Some(Event::Entered)), None);
        assert_eq!(came_of(&file(r#"{"pid":1,"status":"idle","bridgeSessionId":null}"#), Some(Event::Entered)), None);
        let dialog = came_of(&file(r#"{"pid":1,"status":"waiting","waitingFor":"dialog open"}"#), Some(Event::Entered));
        assert!(dialog.unwrap().unwrap_err().contains("opened a dialog (dialog open)"));
    }

    #[test]
    fn the_wait_for_a_connection_is_bounded() {
        let home = std::env::temp_dir().join(format!("twapp-rc-watch-{}", uuid::Uuid::new_v4()));
        let roots = StatusRoots::under(&home);
        std::fs::create_dir_all(&roots.claude_sessions).unwrap();
        std::fs::write(roots.claude_sessions.join("7.json"), r#"{"pid":7,"status":"idle","bridgeSessionId":null}"#).unwrap();
        let transcript = home.join("t.jsonl");
        std::fs::write(&transcript, "").unwrap();
        let (outcome, dialog) = watch(&roots, 7, &transcript, 0, Duration::ZERO);
        assert!(outcome.unwrap_err().contains("within 0 s"));
        assert!(!dialog);
        // Connected under another account: a notice follows the connection.
        std::fs::write(roots.claude_sessions.join("7.json"), r#"{"pid":7,"status":"idle","bridgeSessionId":"example"}"#).unwrap();
        let switched = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/remote_control/on-under-another-account.jsonl");
        assert_eq!(watch(&roots, 7, &switched, 0, Duration::ZERO), (Ok(()), false));
        assert_eq!(watch(&roots, 8, &transcript, 0, Duration::ZERO), (Err("its agent stopped".into()), false));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn neither_list_nor_report_carries_an_id_or_a_link() {
        let home = std::env::temp_dir().join(format!("twapp-rc-list-{}", uuid::Uuid::new_v4()));
        let roots = StatusRoots::under(&home);
        std::fs::create_dir_all(&roots.claude_sessions).unwrap();
        std::fs::write(roots.claude_sessions.join("7.json"), r#"{"pid":7,"status":"idle","bridgeSessionId":"secret-id"}"#).unwrap();
        std::fs::write(roots.claude_sessions.join("10.json"), r#"{"pid":10,"status":"idle"}"#).unwrap();
        let snapshot = serde_json::json!({ "sessions": [
            { "key": "/w/a", "name": "a", "provider": "claude", "status": { "harness_pid": 7, "transcript_path": "/none" } },
            { "key": "/w/b", "name": "b", "provider": "codex", "status": { "harness_pid": 8 } },
            { "key": "/w/c", "name": "c", "provider": "claude", "status": { "harness_pid": null } },
            { "key": "/w/d", "name": "d", "provider": "claude", "status": { "harness_pid": 9, "transcript_path": "/none" } },
            { "key": "/w/new", "name": "new", "provider": "claude", "status": { "harness_pid": 10 } },
        ] });
        let found = running_claude(&snapshot, &roots);
        assert_eq!(found.iter().map(|f| (f.name.as_str(), f.state)).collect::<Vec<_>>(), [("a", Some(Standing::On)), ("d", None), ("new", Some(Standing::NeverUsed))]);
        assert!(!serde_json::to_string(&found).unwrap().contains("secret-id"));
        let _ = std::fs::remove_dir_all(&home);
    }
}
