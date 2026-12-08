//! Quick tasks: sessions for one small piece of work that leave the window
//! once it is done. The agent says so with `twapp done`; the window archives
//! the session when that turn has ended, the user is not on it, and nothing
//! in it waits on the user.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::status::engine::State;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct QuickTask {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<Done>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Done {
    pub at: String,
    /// What was done and where it ended, in the agent's words.
    pub summary: String,
    /// Recorded by the session's own agent, during a turn that is still
    /// going: the session waits for that turn to end.
    #[serde(default)]
    pub in_turn: bool,
}

/// Added to the session context of a quick task. No double quotes or
/// backslashes, as with `hub::SESSION_CONTEXT`.
pub const CONTEXT: &str = "This session is a quick task: one small, self-contained piece of work that ends by archiving itself, \
so it leaves the user's session list once done. As soon as you understand what the work is, rename the session to a short name \
for it with twapp rename. Whether the work needs a ticket, and what finishing it involves, come from the user's own instructions \
and skills for the repository or organization it touches: follow them. When it goes through a ticket, carry it through every \
step their process names, such as review, merge, release, deploy and verification, and keep the ticket's status in step; \
opening a pull request does not finish it. While the work waits on someone, record a blocker and wait. When everything is \
finished and nothing is left to wait for, run twapp done --summary with what was done and where it ended, with full links to \
its pull requests and tickets, and end your turn with the same summary; the window archives the session after that turn. If the \
user asks for more afterwards, run twapp done --undo first. If the work turns out larger than one quick task, say so rather \
than cutting it short.";

/// Set only in the environment of a session's main tab, where its agent
/// runs, so `twapp done` from the agent can tell itself from a shell tab.
pub const AGENT_TAB_VAR: &str = "TWAPP_AGENT_TAB";

/// Whether `twapp done` for `key` comes from that session's agent, during
/// a turn: its main tab's environment names the session and marks the tab.
/// From a shell tab, another session or the user's own terminal, the window
/// archives the task once its agent is idle rather than after a turn ends.
pub fn from_agent(key: &str, session_key: Option<&str>, agent_tab: Option<&str>) -> bool {
    agent_tab == Some("1") && session_key.is_some_and(|k| crate::gui::hub::session_key(k) == key)
}

/// A quick task opened in the window again after it was archived as done
/// has more to do: clear the mark. Returns whether there was one.
pub fn reopened(dir: &Path) -> Result<bool, String> {
    match super::session::read_session(dir) {
        Ok(data) if data.quick_task.as_ref().is_some_and(|t| t.done.is_some()) => undo(dir),
        _ => Ok(false),
    }
}

/// Where quick tasks are created, inside the work directory.
pub const DIR_NAME: &str = "quick-tasks";

/// Create the directory for a new quick task named `slug` under `root`:
/// never one another task has, since quick tasks often share a name ("help
/// Sam") and an agent may start several at once. `create_dir` fails on a
/// directory that exists, so each one is claimed by exactly one caller.
pub fn claim_dir(root: &Path, slug: &str) -> std::io::Result<PathBuf> {
    let base = root.join(DIR_NAME);
    std::fs::create_dir_all(&base)?;
    let slug = if slug.is_empty() { "task" } else { slug };
    for n in 1.. {
        let dir = if n == 1 { base.join(slug) } else { base.join(format!("{}-{}", slug, n)) };
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!("an unused name")
}

/// A quick task the window archived after its agent marked it done.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompletedTask {
    pub key: String,
    pub name: String,
    pub done_at: String,
    pub summary: String,
    pub archived_at: String,
    /// Why the copy of its conversation in `.twapp-archive/` failed. The
    /// task is closed and listed all the same: Reopen resumes it from the
    /// harness's own transcript, which the copy only guards against cleanup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_error: Option<String>,
    /// Out of the window, with the copy of its conversation still being
    /// written. Listed from the moment it leaves the window, so a quit
    /// meanwhile loses nothing: the next start makes the copy again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub copying: bool,
}

/// How long the window lists a completed quick task.
const COMPLETED_DAYS: i64 = 30;

/// The completed tasks still worth listing, newest first.
pub fn recent_completed(tasks: Vec<CompletedTask>, now: chrono::DateTime<chrono::Utc>) -> Vec<CompletedTask> {
    let cutoff = now - chrono::Duration::days(COMPLETED_DAYS);
    let mut dated: Vec<(chrono::DateTime<chrono::Utc>, CompletedTask)> = tasks
        .into_iter()
        .filter_map(|t| Some((chrono::DateTime::parse_from_rfc3339(&t.archived_at).ok()?.to_utc(), t)))
        .filter(|(at, _)| *at >= cutoff)
        .collect();
    dated.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    dated.into_iter().map(|(_, t)| t).collect()
}

/// Open items that mean the work is not finished: blockers it waits on,
/// and decisions and actions it needs from the user.
fn unfinished(dir: &Path) -> Vec<String> {
    let blockers = super::blockers::load(dir)
        .into_iter()
        .filter(|b| b.is_open())
        .map(|b| format!("blocker {}: {}", b.id, b.title));
    let asks = super::asks::open_asks(dir)
        .into_iter()
        .filter(|a| a.kind != super::asks::AskKind::Followup)
        .map(|a| format!("{} {}: {}", a.kind.noun(), a.id, a.title));
    blockers.chain(asks).collect()
}

/// Whether anything in the session still waits on the user or on someone
/// else, follow-ups included: the session stays until they are handled.
pub fn waiting(dir: &Path) -> bool {
    super::blockers::load(dir).iter().any(|b| b.is_open()) || !super::asks::open_asks(dir).is_empty()
}

pub fn mark_done(dir: &Path, summary: &str, in_turn: bool) -> Result<Done, String> {
    let mut data = super::session::read_session(dir)?;
    let Some(task) = data.quick_task.as_mut() else {
        return Err("this session is not a quick task; twapp archive puts a session away".to_string());
    };
    let summary = summary.trim();
    if summary.is_empty() {
        return Err("say what was done in --summary".to_string());
    }
    let open = unfinished(dir);
    if !open.is_empty() {
        return Err(format!(
            "the work still waits on these; resolve, answer or drop them first:\n  {}",
            open.join("\n  ")
        ));
    }
    let done = Done { at: chrono::Utc::now().to_rfc3339(), summary: summary.to_string(), in_turn };
    task.done = Some(done.clone());
    super::session::write_session(dir, &data)?;
    Ok(done)
}

/// Clear a quick task's done mark. Returns whether it had one.
pub fn undo(dir: &Path) -> Result<bool, String> {
    let mut data = super::session::read_session(dir)?;
    if data.quick_task.as_mut().and_then(|t| t.done.take()).is_none() {
        return Ok(false);
    }
    super::session::write_session(dir, &data)?;
    Ok(true)
}

/// Whether the window may archive a quick task marked done: the user is not
/// on it, nothing in it waits, its agent is not at work, and when its own
/// agent marked it done, the turn that did so has ended. A time that does
/// not parse counts as the turn still going.
pub fn ready_to_archive(done: &Done, state: State, since: &str, on_screen: bool, waiting: bool) -> bool {
    if on_screen || waiting {
        return false;
    }
    let parse = |t: &str| chrono::DateTime::parse_from_rfc3339(t).ok();
    let turn_ended = || matches!((parse(since), parse(&done.at)), (Some(s), Some(d)) if s >= d);
    match state {
        State::YourTurn | State::Errored => !done.in_turn || turn_ended(),
        State::Shell | State::Exited | State::Suspended => true,
        State::Starting | State::Working | State::NeedsApproval => false,
    }
}

pub fn cmd_done(dir: Option<&str>, summary: Option<&str>, undo_done: bool) -> i32 {
    let dir = dir.map(PathBuf::from).unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let key = crate::gui::hub::session_key(&dir.to_string_lossy());
    let dir = PathBuf::from(&key);
    if undo_done {
        return match undo(&dir) {
            Ok(true) => {
                super::hub_link::notify_changed();
                println!("No longer done; the session stays in the window.");
                0
            }
            Ok(false) => {
                println!("It was not marked done.");
                0
            }
            Err(e) => {
                eprintln!("Error: {}", e);
                1
            }
        };
    }
    let in_turn = from_agent(
        &key,
        std::env::var("TWAPP_SESSION_KEY").ok().as_deref(),
        std::env::var(AGENT_TAB_VAR).ok().as_deref(),
    );
    match mark_done(&dir, summary.unwrap_or_default(), in_turn) {
        Ok(_) => {
            super::hub_link::notify_changed();
            if in_turn {
                println!("Marked done. End your turn with the same summary: the window archives this session once the turn ends, unless the user is on it or a follow-up is open.");
            } else {
                println!("Marked done. The window archives the session once its agent is idle, unless the user is on it or a follow-up is open.");
            }
            0
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(at: &str, in_turn: bool) -> Done {
        Done { at: at.to_string(), summary: "s".to_string(), in_turn }
    }

    #[test]
    fn a_task_marked_done_in_its_turn_waits_for_the_turn_to_end() {
        let d = done("2026-12-07T10:00:05Z", true);
        let before = "2026-12-07T10:00:00Z";
        let after = "2026-12-07T10:00:09Z";
        assert!(!ready_to_archive(&d, State::Working, before, false, false));
        assert!(!ready_to_archive(&d, State::YourTurn, before, false, false), "a state read before the turn began");
        assert!(ready_to_archive(&d, State::YourTurn, after, false, false));
        assert!(!ready_to_archive(&d, State::YourTurn, after, true, false), "the user is on it");
        assert!(!ready_to_archive(&d, State::YourTurn, after, false, true), "something in it waits");
        assert!(!ready_to_archive(&d, State::NeedsApproval, after, false, false));
    }

    #[test]
    fn turn_times_compare_as_times_whatever_their_form() {
        // What chrono writes, with an offset and fractional seconds, against
        // the same instant and a later one written other ways.
        let d = done(&chrono::DateTime::parse_from_rfc3339("2026-12-07T10:00:05.123456+00:00").unwrap().to_rfc3339(), true);
        assert!(!ready_to_archive(&d, State::YourTurn, "2026-12-07T10:00:05Z", false, false), "a second earlier");
        assert!(ready_to_archive(&d, State::YourTurn, "2026-12-07T10:00:06Z", false, false));
        assert!(ready_to_archive(&d, State::YourTurn, "2026-12-07T05:00:06-05:00", false, false));
        assert!(ready_to_archive(&d, State::YourTurn, &chrono::Utc::now().to_rfc3339(), false, false));
        assert!(!ready_to_archive(&d, State::YourTurn, "not a time", false, false));
    }

    #[test]
    fn a_task_marked_done_from_outside_goes_once_idle() {
        let d = done("2026-12-07T10:00:05Z", false);
        assert!(ready_to_archive(&d, State::YourTurn, "2026-12-07T09:00:00Z", false, false));
        assert!(ready_to_archive(&d, State::Suspended, "2026-12-01T09:00:00Z", false, false));
        assert!(!ready_to_archive(&d, State::Starting, "2026-12-07T10:00:09Z", false, false));
    }

    #[test]
    fn a_new_task_never_reuses_a_directory() {
        let root = std::env::temp_dir().join(format!("twapp-quick-{}", uuid::Uuid::new_v4()));
        assert_eq!(claim_dir(&root, "help-sam").unwrap(), root.join("quick-tasks/help-sam"));
        assert_eq!(claim_dir(&root, "help-sam").unwrap(), root.join("quick-tasks/help-sam-2"));
        assert_eq!(claim_dir(&root, "").unwrap(), root.join("quick-tasks/task"));
        // Several started at once each get a directory of their own.
        let claimed: Vec<PathBuf> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8).map(|_| s.spawn(|| claim_dir(&root, "help-ana").unwrap())).collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let distinct: std::collections::HashSet<_> = claimed.iter().collect();
        assert_eq!(distinct.len(), 8);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn completed_tasks_are_listed_for_a_month_newest_first() {
        let task = |key: &str, archived_at: &str| CompletedTask {
            key: key.into(),
            name: key.into(),
            done_at: archived_at.into(),
            summary: String::new(),
            archived_at: archived_at.into(),
            archive_error: None,
            copying: false,
        };
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-07T12:00:00Z").unwrap().to_utc();
        let kept = recent_completed(
            vec![
                task("/old", "2026-10-01T00:00:00Z"),
                task("/a", "2026-12-01T00:00:00Z"),
                task("/b", "2026-12-07T11:00:00.5+00:00"),
                task("/c", "2026-12-07T06:30:00-05:00"),
                task("/bad", "yesterday"),
            ],
            now,
        );
        assert_eq!(kept.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["/c", "/b", "/a"]);
    }

    #[test]
    fn done_is_refused_while_the_work_waits_and_for_other_sessions() {
        let dir = std::env::temp_dir().join(format!("twapp-quick-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut data: super::super::session::SessionData =
            serde_json::from_value(serde_json::json!({"session_id": "a", "name": "help sam"})).unwrap();
        super::super::session::write_session(&dir, &data).unwrap();
        assert!(mark_done(&dir, "migrated", true).unwrap_err().contains("not a quick task"));

        data.quick_task = Some(QuickTask::default());
        super::super::session::write_session(&dir, &data).unwrap();
        super::super::asks::add(&dir, super::super::asks::AskKind::Decision, "Which database?", Default::default()).unwrap();
        let refused = mark_done(&dir, "migrated", true).unwrap_err();
        assert!(refused.contains("Which database?"), "{}", refused);

        let id = super::super::asks::open_asks(&dir)[0].id.clone();
        super::super::asks::update(&dir, &id, |a| {
            a.close(super::super::asks::AskStatus::Dropped, None, "user");
            Ok(())
        })
        .unwrap();
        super::super::asks::add(&dir, super::super::asks::AskKind::Followup, "Tidy the old table", Default::default()).unwrap();
        assert!(mark_done(&dir, "  ", true).is_err());
        let d = mark_done(&dir, "migrated", true).unwrap();
        assert_eq!(super::super::session::read_session(&dir).unwrap().quick_task.unwrap().done, Some(d));
        assert!(waiting(&dir), "an open follow-up keeps it in the window");

        assert!(undo(&dir).unwrap());
        assert!(!undo(&dir).unwrap());
        assert_eq!(super::super::session::read_session(&dir).unwrap().quick_task, Some(QuickTask::default()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_agents_own_tab_marks_done_in_a_turn() {
        let dir = std::env::temp_dir().join(format!("twapp-quick-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = crate::gui::hub::session_key(&dir.to_string_lossy());
        assert!(from_agent(&key, Some(&key), Some("1")));
        assert!(!from_agent(&key, Some(&key), None), "a shell tab of the same session");
        assert!(!from_agent(&key, Some("/elsewhere"), Some("1")), "another session's agent");
        assert!(!from_agent(&key, None, None), "the user's own terminal");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_a_done_task_again_clears_its_mark() {
        let dir = std::env::temp_dir().join(format!("twapp-quick-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!reopened(&dir).unwrap(), "no session file");
        let mut data: super::super::session::SessionData =
            serde_json::from_value(serde_json::json!({"session_id": "a", "name": "help sam"})).unwrap();
        super::super::session::write_session(&dir, &data).unwrap();
        assert!(!reopened(&dir).unwrap(), "not a quick task");
        data.quick_task = Some(QuickTask { done: Some(done("2026-12-07T10:00:05Z", true)) });
        super::super::session::write_session(&dir, &data).unwrap();
        assert!(reopened(&dir).unwrap());
        assert_eq!(super::super::session::read_session(&dir).unwrap().quick_task, Some(QuickTask::default()));
        assert!(!reopened(&dir).unwrap(), "already cleared");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_context_reads_inside_a_toml_string() {
        assert!(!CONTEXT.contains('"') && !CONTEXT.contains('\\'));
    }
}
