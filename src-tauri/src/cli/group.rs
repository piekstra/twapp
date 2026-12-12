//! Listing a session under the session that started it, after the fact.
//!
//! `twapp work` records the session it ran in as the new session's
//! `started_by`, and the window lists the new session under it. Sessions
//! made before that field existed have none. `twapp group --backfill` finds
//! their starters in Claude's transcripts: a `twapp work --name <name>` call
//! that a session's agent ran names the session it started. `twapp group
//! --under <dir>` sets one by hand.
//!
//! A match is proposed only when it is unambiguous: one session in the window
//! carries the name, it was made around the time of the call, it has no
//! starter yet, and it was not taken out of a group with `twapp ungroup`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::BufRead;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};

/// A session in the window, as far as grouping needs it.
#[derive(Debug, Clone, Default)]
pub struct Known {
    /// Its key (`hub::session_key`): the canonical directory.
    pub key: String,
    pub name: String,
    /// Every Claude conversation id it has had: the current one and those
    /// it replaced (`.twapp-session-history.json`).
    pub conversation_ids: Vec<String>,
    pub started_by: Option<String>,
    pub ungrouped: bool,
    pub created: Option<DateTime<Utc>>,
}

/// One `twapp work --name <name>` call found in a transcript.
#[derive(Debug, Clone, PartialEq)]
pub struct Launch {
    pub name: String,
    /// The transcript's file name without `.jsonl`: the conversation id.
    pub conversation_id: String,
    /// The directory the agent's shell started in.
    pub cwd: Option<String>,
    pub at: Option<DateTime<Utc>>,
}

/// What the backfill found for one session.
#[derive(Debug, Clone, PartialEq)]
pub enum Finding {
    /// List `session` under `under`.
    Group { session: String, under: String },
    /// The call names `under` as the starter, but `session` was made after
    /// twapp began recording starters, so having none was a choice.
    KeptApart { session: String, under: String },
    /// More than one session, or more than one starter, fits the name.
    Ambiguous { name: String, sessions: Vec<String> },
}

#[derive(Debug, PartialEq)]
enum Token {
    Word(String),
    /// `;`, `&`, `|` or a line break outside quotes: the end of a command.
    End,
}

/// Split a shell command line into words, honouring quotes and backslashes,
/// with command separators as their own token. Enough for reading the
/// arguments an agent gave `twapp work`; not a shell.
fn tokens(command: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                for q in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    word.push(q);
                }
            }
            '"' => {
                in_word = true;
                while let Some(q) = chars.next() {
                    match q {
                        '"' => break,
                        '\\' => {
                            if let Some(n) = chars.next() {
                                word.push(n);
                            }
                        }
                        _ => word.push(q),
                    }
                }
            }
            '\\' => {
                in_word = true;
                if let Some(n) = chars.next() {
                    if n != '\n' {
                        word.push(n);
                    }
                }
            }
            ';' | '&' | '|' | '\n' | '(' | ')' => {
                if in_word {
                    out.push(Token::Word(std::mem::take(&mut word)));
                    in_word = false;
                }
                out.push(Token::End);
            }
            c if c.is_whitespace() => {
                if in_word {
                    out.push(Token::Word(std::mem::take(&mut word)));
                    in_word = false;
                }
            }
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    if in_word {
        out.push(Token::Word(word));
    }
    out
}

/// The names of the sessions a shell command starts with `twapp work
/// --name <name>`, leaving out those started with `--separate` (which keeps
/// them out of the group) and names built from shell variables, which the
/// transcript does not show.
pub fn launched_names(command: &str) -> Vec<String> {
    let tokens = tokens(command);
    let mut names = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let starts_command = i == 0
            || matches!(&tokens[i - 1], Token::End)
            || matches!(&tokens[i - 1], Token::Word(w) if ["do", "then", "else"].contains(&w.as_str()));
        let is_work = starts_command
            && matches!(&tokens[i], Token::Word(w) if w == "twapp" || w.ends_with("/twapp"))
            && matches!(tokens.get(i + 1), Some(Token::Word(w)) if w == "work");
        if !is_work {
            i += 1;
            continue;
        }
        let mut args = Vec::new();
        let mut j = i + 2;
        while let Some(Token::Word(w)) = tokens.get(j) {
            args.push(w.as_str());
            j += 1;
        }
        i = j;
        if args.contains(&"--separate") {
            continue;
        }
        let name = args.iter().enumerate().find_map(|(k, a)| {
            if *a == "--name" {
                args.get(k + 1).map(|s| s.to_string())
            } else {
                a.strip_prefix("--name=").map(str::to_string)
            }
        });
        if let Some(name) = name.filter(|n| !n.is_empty() && !n.contains('$') && !n.contains('`')) {
            names.push(name);
        }
    }
    names
}

/// Every `twapp work --name` call in one Claude transcript.
pub fn launches_in(transcript: &Path) -> Vec<Launch> {
    let Some(conversation_id) = transcript
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
    else {
        return Vec::new();
    };
    let Ok(file) = std::fs::File::open(transcript) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut cwd: Option<String> = None;
    for line in std::io::BufReader::new(file).lines() {
        let Ok(line) = line else { break };
        let wanted = line.contains("twapp work") && line.contains("--name");
        if !wanted && cwd.is_some() {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if cwd.is_none() {
            cwd = entry
                .get("cwd")
                .and_then(|v| v.as_str())
                .map(str::to_string);
        }
        if !wanted {
            continue;
        }
        let at = entry
            .get("timestamp")
            .and_then(|v| v.as_str())
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&Utc));
        let blocks = entry
            .pointer("/message/content")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        for block in blocks {
            if block.get("type").and_then(|v| v.as_str()) != Some("tool_use") {
                continue;
            }
            let id = block
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            if !id.is_empty() && !seen.insert(id) {
                continue;
            }
            let Some(command) = block.pointer("/input/command").and_then(|v| v.as_str()) else {
                continue;
            };
            for name in launched_names(command) {
                out.push(Launch {
                    name,
                    conversation_id: conversation_id.clone(),
                    cwd: entry
                        .get("cwd")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                        .or_else(|| cwd.clone()),
                    at,
                });
            }
        }
    }
    out
}

/// Every `twapp work --name` call in the Claude transcripts under
/// `~/.claude/projects`.
pub fn all_launches() -> Vec<Launch> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = Vec::new();
    if let Ok(projects) = std::fs::read_dir(home.join(".claude/projects")) {
        for project in projects.flatten() {
            if let Ok(entries) = std::fs::read_dir(project.path()) {
                files.extend(
                    entries
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("jsonl")),
                );
            }
        }
    }
    files.iter().flat_map(|f| launches_in(f)).collect()
}

/// The session a launch ran in: the one that has had its conversation, or
/// else the one whose directory holds the shell's starting directory.
fn starter_of<'a>(
    launch: &Launch,
    by_conversation: &HashMap<&str, &'a Known>,
    known: &'a [Known],
) -> Option<&'a Known> {
    if let Some(k) = by_conversation.get(launch.conversation_id.as_str()) {
        return Some(k);
    }
    let cwd = launch.cwd.as_deref()?.trim_end_matches('/');
    known
        .iter()
        .filter(|k| cwd == k.key || cwd.starts_with(&format!("{}/", k.key)))
        .max_by_key(|k| k.key.len())
}

/// How far a session's creation may be from the call that made it.
fn close_in_time(launch: &Launch, session: &Known) -> bool {
    match (launch.at, session.created) {
        (Some(at), Some(created)) => {
            created >= at - Duration::minutes(2) && created <= at + Duration::minutes(15)
        }
        // Without both times the match would rest on the name alone.
        _ => false,
    }
}

/// Whether listing `session` under `under` would make a loop: `under` is
/// `session` itself, or `session` is somewhere among `under`'s starters.
/// `starter_of` gives a session's starter. A chain longer than any real one
/// counts as a loop.
pub fn would_loop(session: &str, under: &str, starter_of: impl Fn(&str) -> Option<String>) -> bool {
    let mut cursor = Some(under.to_string());
    for _ in 0..1000 {
        match cursor {
            None => return false,
            Some(key) if key == session => return true,
            Some(key) => cursor = starter_of(&key),
        }
    }
    true
}

/// When twapp began recording `started_by` (the merge of the change that
/// added it). A session made since then that has no starter was started
/// with `--separate` or taken out of its group, perhaps before `ungrouped`
/// existed, so the backfill does not group it.
pub const STARTERS_RECORDED_SINCE: &str = "2026-12-11T18:01:54Z";

fn made_since_starters_were_recorded(session: &Known) -> bool {
    let since = DateTime::parse_from_rfc3339(STARTERS_RECORDED_SINCE)
        .map(|t| t.with_timezone(&Utc))
        .ok();
    matches!((session.created, since), (Some(c), Some(s)) if c >= s)
}

/// Work out which sessions to list under which, from the calls found.
pub fn plan(known: &[Known], launches: &[Launch]) -> Vec<Finding> {
    let by_conversation: HashMap<&str, &Known> = known
        .iter()
        .flat_map(|k| {
            k.conversation_ids
                .iter()
                .filter(|id| !id.is_empty())
                .map(move |id| (id.as_str(), k))
        })
        .collect();
    let by_key: HashMap<&str, &Known> = known.iter().map(|k| (k.key.as_str(), k)).collect();

    // For each session, every starter a call points to.
    let mut starters: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut ambiguous: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for launch in launches {
        let Some(starter) = starter_of(launch, &by_conversation, known) else {
            continue;
        };
        let candidates: Vec<&Known> = known
            .iter()
            .filter(|k| k.name == launch.name && k.key != starter.key && close_in_time(launch, k))
            .collect();
        match candidates.as_slice() {
            [] => {}
            [one] => {
                let list = starters.entry(one.key.clone()).or_default();
                if !list.contains(&starter.key) {
                    list.push(starter.key.clone());
                }
            }
            many => {
                ambiguous
                    .entry(launch.name.clone())
                    .or_default()
                    .extend(many.iter().map(|k| k.key.clone()));
            }
        }
    }

    let mut planned: BTreeMap<String, String> = BTreeMap::new();
    let mut findings = Vec::new();
    for (session, under) in starters {
        let Some(k) = by_key.get(session.as_str()) else {
            continue;
        };
        if k.started_by.is_some() || k.ungrouped {
            continue;
        }
        if under.len() > 1 {
            findings.push(Finding::Ambiguous {
                name: k.name.clone(),
                sessions: under,
            });
            continue;
        }
        let starter_of = |key: &str| {
            planned
                .get(key)
                .cloned()
                .or_else(|| by_key.get(key).and_then(|k| k.started_by.clone()))
        };
        if would_loop(&session, &under[0], starter_of) {
            continue;
        }
        if made_since_starters_were_recorded(k) {
            findings.push(Finding::KeptApart {
                session,
                under: under[0].clone(),
            });
            continue;
        }
        planned.insert(session.clone(), under[0].clone());
        findings.push(Finding::Group {
            session,
            under: under[0].clone(),
        });
    }
    for (name, mut sessions) in ambiguous {
        sessions.sort();
        sessions.dedup();
        if sessions.iter().all(|s| {
            by_key
                .get(s.as_str())
                .is_some_and(|k| k.started_by.is_some() || k.ungrouped)
        }) {
            continue;
        }
        findings.push(Finding::Ambiguous { name, sessions });
    }
    findings
}

/// The window's sessions, read from their session files.
pub fn known_sessions(keys: &[String]) -> Vec<Known> {
    keys.iter()
        .filter_map(|key| {
            let dir = Path::new(key);
            let data = super::session::read_session(dir).ok()?;
            let mut ids = vec![data.session_id.clone()];
            for event in super::session_attribution::read_history(dir) {
                ids.push(event.old_session_id);
                ids.push(event.new_session_id);
            }
            ids.retain(|id| !id.is_empty());
            ids.sort();
            ids.dedup();
            Some(Known {
                key: key.clone(),
                name: data.name.clone(),
                conversation_ids: ids,
                started_by: data.started_by.clone(),
                ungrouped: data.ungrouped.unwrap_or(false),
                created: DateTime::parse_from_rfc3339(&data.created)
                    .ok()
                    .map(|t| t.with_timezone(&Utc)),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Option<DateTime<Utc>> {
        Some(DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc))
    }

    fn session(key: &str, name: &str, ids: &[&str], created: &str) -> Known {
        Known {
            key: key.into(),
            name: name.into(),
            conversation_ids: ids.iter().map(|s| s.to_string()).collect(),
            created: at(created),
            ..Default::default()
        }
    }

    fn launch(name: &str, conversation: &str, cwd: &str, when: &str) -> Launch {
        Launch {
            name: name.into(),
            conversation_id: conversation.into(),
            cwd: Some(cwd.into()),
            at: at(when),
        }
    }

    #[test]
    fn the_names_a_command_starts_are_read_from_its_twapp_work_calls() {
        assert_eq!(
            launched_names(
                r#"cd /w && twapp work --name "Build a thing" --background 2>&1 | tail -1"#
            ),
            ["Build a thing"]
        );
        assert_eq!(
            launched_names(
                "twapp work --name=one --provider claude; twapp work --name 'two words'"
            ),
            ["one", "two words"]
        );
        assert_eq!(
            launched_names("/opt/bin/twapp work --background --name three"),
            ["three"]
        );
        assert!(launched_names("twapp work --name kept-apart --separate").is_empty());
        assert!(launched_names(r#"for n in a b; do twapp work --name "$n"; done"#).is_empty());
        assert!(launched_names("twapp work --help | head").is_empty());
        assert!(launched_names("echo twapp work --name x is how").is_empty());
        assert_eq!(
            launched_names("for i in 1; do twapp work --name kept; done"),
            ["kept"]
        );
    }

    #[test]
    fn a_session_is_listed_under_the_session_whose_conversation_started_it() {
        let known = [
            session(
                "/w/lead",
                "lead",
                &["c-old", "c-lead"],
                "2026-11-01T00:00:00Z",
            ),
            session("/w/child", "child", &["c-child"], "2026-11-12T20:07:33Z"),
        ];
        let found = plan(
            &known,
            &[launch(
                "child",
                "c-old",
                "/elsewhere",
                "2026-11-12T20:07:30Z",
            )],
        );
        assert_eq!(
            found,
            [Finding::Group {
                session: "/w/child".into(),
                under: "/w/lead".into()
            }]
        );
    }

    #[test]
    fn without_a_known_conversation_the_shell_s_directory_names_the_starter() {
        let known = [
            session("/w/lead", "lead", &[], "2026-11-01T00:00:00Z"),
            session("/w/lead/sub", "nested", &[], "2026-11-01T00:00:00Z"),
            session("/w/child", "child", &[], "2026-11-12T20:07:33Z"),
        ];
        let found = plan(
            &known,
            &[launch(
                "child",
                "unknown",
                "/w/lead/docs",
                "2026-11-12T20:07:30Z",
            )],
        );
        assert_eq!(
            found,
            [Finding::Group {
                session: "/w/child".into(),
                under: "/w/lead".into()
            }]
        );
        assert!(plan(
            &known,
            &[launch(
                "child",
                "unknown",
                "/w/leader",
                "2026-11-12T20:07:30Z"
            )]
        )
        .is_empty());
    }

    #[test]
    fn a_session_made_long_before_or_after_the_call_is_not_matched() {
        let known = [
            session("/w/lead", "lead", &["c-lead"], "2026-11-01T00:00:00Z"),
            session("/w/child", "child", &[], "2026-11-13T09:00:00Z"),
        ];
        assert!(plan(
            &known,
            &[launch("child", "c-lead", "/w/lead", "2026-11-12T20:07:30Z")]
        )
        .is_empty());
    }

    #[test]
    fn grouped_and_ungrouped_sessions_are_left_as_they_are() {
        let mut grouped = session("/w/a", "a", &[], "2026-11-12T20:07:33Z");
        grouped.started_by = Some("/w/other".into());
        let mut apart = session("/w/b", "b", &[], "2026-11-12T20:07:33Z");
        apart.ungrouped = true;
        let known = [
            session("/w/lead", "lead", &["c-lead"], "2026-11-01T00:00:00Z"),
            grouped,
            apart,
        ];
        let launches = [
            launch("a", "c-lead", "/w/lead", "2026-11-12T20:07:30Z"),
            launch("b", "c-lead", "/w/lead", "2026-11-12T20:07:30Z"),
        ];
        assert!(plan(&known, &launches).is_empty());
    }

    #[test]
    fn two_sessions_with_the_name_or_two_starters_are_reported_not_grouped() {
        let known = [
            session("/w/lead", "lead", &["c-lead"], "2026-11-01T00:00:00Z"),
            session("/w/other", "other", &["c-other"], "2026-11-01T00:00:00Z"),
            session("/w/x1", "x", &[], "2026-11-12T20:07:33Z"),
            session("/w/x2", "x", &[], "2026-11-12T20:08:00Z"),
            session("/w/y", "y", &[], "2026-11-12T20:07:33Z"),
        ];
        let launches = [
            launch("x", "c-lead", "/w/lead", "2026-11-12T20:07:30Z"),
            launch("y", "c-lead", "/w/lead", "2026-11-12T20:07:30Z"),
            launch("y", "c-other", "/w/other", "2026-11-12T20:07:31Z"),
        ];
        let found = plan(&known, &launches);
        assert!(found.contains(&Finding::Ambiguous {
            name: "x".into(),
            sessions: vec!["/w/x1".into(), "/w/x2".into()]
        }));
        assert!(found.contains(&Finding::Ambiguous {
            name: "y".into(),
            sessions: vec!["/w/lead".into(), "/w/other".into()]
        }));
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn a_loop_is_found_however_deep() {
        let starters: HashMap<&str, &str> =
            [("/a", "/b"), ("/b", "/c"), ("/x", "/x2"), ("/x2", "/x")].into();
        let starter_of = |k: &str| starters.get(k).map(|s| s.to_string());
        for (session, under, loops) in [
            ("/a", "/a", true),
            ("/c", "/a", true),
            ("/b", "/a", true),
            ("/a", "/c", false),
            ("/new", "/a", false),
            ("/new", "/x", true),
        ] {
            assert_eq!(
                would_loop(session, under, starter_of),
                loops,
                "{session} under {under}"
            );
        }
    }

    #[test]
    fn a_session_without_both_times_is_not_matched() {
        let mut undated = session("/w/child", "child", &[], "2026-11-12T20:07:33Z");
        undated.created = None;
        let known = [
            session("/w/lead", "lead", &["c-lead"], "2026-11-01T00:00:00Z"),
            undated,
        ];
        assert!(plan(
            &known,
            &[launch("child", "c-lead", "/w/lead", "2026-11-12T20:07:30Z")]
        )
        .is_empty());
        let known = [
            session("/w/lead", "lead", &["c-lead"], "2026-11-01T00:00:00Z"),
            session("/w/child", "child", &[], "2026-11-12T20:07:33Z"),
        ];
        let mut untimed = launch("child", "c-lead", "/w/lead", "2026-11-12T20:07:30Z");
        untimed.at = None;
        assert!(plan(&known, &[untimed]).is_empty());
    }

    #[test]
    fn a_session_made_since_starters_were_recorded_is_reported_not_grouped() {
        let known = [
            session("/w/lead", "lead", &["c-lead"], "2026-12-01T00:00:00Z"),
            session("/w/child", "child", &[], "2026-12-11T20:00:10Z"),
        ];
        let found = plan(
            &known,
            &[launch("child", "c-lead", "/w/lead", "2026-12-11T20:00:00Z")],
        );
        assert_eq!(
            found,
            [Finding::KeptApart {
                session: "/w/child".into(),
                under: "/w/lead".into()
            }]
        );
    }

    #[test]
    fn a_match_that_would_make_a_loop_is_skipped() {
        let mut lead = session("/w/lead", "lead", &["c-lead"], "2026-11-12T20:07:33Z");
        lead.started_by = Some("/w/child".into());
        let known = [
            lead,
            session("/w/child", "child", &["c-child"], "2026-11-12T20:07:33Z"),
        ];
        assert!(plan(
            &known,
            &[launch("child", "c-lead", "/w/lead", "2026-11-12T20:07:30Z")]
        )
        .is_empty());
    }

    #[test]
    fn calls_are_read_from_a_transcript_once_each() {
        let dir = std::env::temp_dir().join(format!("twapp-group-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("conv-1.jsonl");
        let call = serde_json::json!({"type": "assistant", "cwd": "/w/lead", "timestamp": "2026-11-12T20:07:30Z",
            "message": {"content": [{"type": "tool_use", "id": "t1", "name": "Bash",
                "input": {"command": "twapp work --name \"child\" --background"}}]}});
        let lines = [
            serde_json::json!({"type": "user", "cwd": "/w/lead"}).to_string(),
            call.to_string(),
            call.to_string(),
        ];
        std::fs::write(&path, lines.join("\n")).unwrap();
        let found = launches_in(&path);
        assert_eq!(
            found,
            [launch("child", "conv-1", "/w/lead", "2026-11-12T20:07:30Z")]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
