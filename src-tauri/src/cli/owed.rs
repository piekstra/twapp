//! Messages a Codex session is owed: the user's answers, the outcome of an
//! approval, a blocker's update. In Claude Code a background command's exit
//! starts the session's next turn, so what a `wait` prints reaches it. In
//! Codex the exit starts nothing: the output sits unread until something
//! else starts a turn. So for a Codex session the message is kept here, in
//! `.twapp-turns.json` in the session directory, until the conversation shows
//! that the session has it; the window sends it (`gui::owed`).

use std::path::{Path, PathBuf};

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use super::asks::{self, Ask, AskKind};
use super::session::AgentProvider;

pub const FILE_NAME: &str = ".twapp-turns.json";

/// How long a message may take before the window says it has not arrived.
pub const LATE: TimeDelta = TimeDelta::minutes(3);

/// What a message is about, so it is owed once however many places offer it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum About {
    /// A decision, action or follow-up, as closed at this time.
    Ask { id: String, closed_at: String },
    /// An approval request, whose process has ended.
    Approval { id: String },
    /// A blocker's news that arrived at this time.
    Blocker { id: String, at: String },
    Message,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Owed {
    /// Random, and part of the text sent: finding it in the conversation
    /// shows that the session has the message.
    pub id: String,
    pub about: About,
    pub text: String,
    pub made_at: String,
    /// The conversation file watched for it, and from which byte.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollout: Option<PathBuf>,
    #[serde(default)]
    pub from: u64,
    /// When it was handed to Codex. It counts as delivered only once the
    /// conversation shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
    /// Failed tries since it was made or sent again, and what the last said.
    #[serde(default)]
    pub tries: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_try: Option<String>,
}

impl Owed {
    pub fn marker(&self) -> String {
        marker(&self.id)
    }

    /// The text as the session gets it.
    pub fn message(&self) -> String {
        format!("{}\n\n{}", self.text, self.marker())
    }
}

fn marker(id: &str) -> String {
    format!("[twapp message {}]", id)
}

pub fn past(at: Option<&str>, wait: TimeDelta, now: DateTime<Utc>) -> bool {
    at.and_then(|at| DateTime::parse_from_rfc3339(at).ok()).is_none_or(|at| now - at.with_timezone(&Utc) >= wait)
}

/// Whether the session's agent is Codex.
pub fn is_codex(dir: &Path) -> bool {
    super::session::read_session(dir).is_ok_and(|d| d.provider == Some(AgentProvider::Codex))
}

pub fn path_in(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// The messages owed, oldest first; a file that does not parse is an error,
/// so nothing is saved over what could not be read.
pub fn load(dir: &Path) -> Result<Vec<Owed>, String> {
    let path = path_in(dir);
    match std::fs::read_to_string(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("reading {}: {}", path.display(), e)),
        Ok(c) => serde_json::from_str(&c).map_err(|e| format!("{} does not parse ({}); fix or remove it", path.display(), e)),
    }
}

/// Change the list, under the lock every asks file is written with.
pub fn change<T>(dir: &Path, change: impl FnOnce(&mut Vec<Owed>) -> T) -> Result<T, String> {
    asks::with_lock(|| {
        let before = load(dir)?;
        let mut list = before.clone();
        let result = change(&mut list);
        if list != before {
            let path = path_in(dir);
            if list.is_empty() {
                std::fs::remove_file(&path).map_err(|e| e.to_string())?;
            } else {
                let json = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
                super::fsutil::write_atomic_private(&path, json).map_err(|e| e.to_string())?;
            }
        }
        Ok(result)
    })
}

/// Owe the session a message; the one already owed about the same thing
/// stands. Returns the entry, whose marker goes with the text wherever the
/// session may read it.
pub fn owe(dir: &Path, about: About, text: &str) -> Result<Owed, String> {
    change(dir, |list| {
        if about != About::Message {
            if let Some(owed) = list.iter().find(|o| o.about == about) {
                return owed.clone();
            }
        }
        let owed = Owed {
            id: uuid::Uuid::new_v4().simple().to_string()[..12].to_string(),
            about,
            text: text.trim().to_string(),
            made_at: Utc::now().to_rfc3339(),
            rollout: None,
            from: 0,
            sent_at: None,
            tries: 0,
            error: None,
            next_try: None,
        };
        list.push(owed.clone());
        owed
    })
}

/// Owe the outcome of a closed decision, action or follow-up. None when the
/// session has it: it was delivered, or its own agent closed the item.
pub fn owe_answer(dir: &Path, ask: &Ask, text: &str) -> Result<Option<Owed>, String> {
    if ask.delivered_at.is_some() || ask.closed_by.as_deref() == Some("agent") {
        return Ok(None);
    }
    let about = About::Ask { id: ask.id.clone(), closed_at: ask.closed_at.clone().unwrap_or_default() };
    owe(dir, about, text).map(Some)
}

/// The session has these messages: take them off the list and record it on
/// what they are about.
pub fn settle(dir: &Path, ids: &[String]) -> Result<(), String> {
    let settled = change(dir, |list| {
        let (settled, rest): (Vec<Owed>, Vec<Owed>) = std::mem::take(list).into_iter().partition(|o| ids.contains(&o.id));
        *list = rest;
        settled
    })?;
    for owed in settled {
        let recorded = match &owed.about {
            About::Ask { id, closed_at } => asks::update(dir, id, |a| {
                if a.kind != AskKind::Approval && a.closed_at.as_deref() == Some(closed_at) {
                    a.delivered_at = Some(Utc::now().to_rfc3339());
                }
                Ok(())
            })
            .map(|_| ()),
            // Not when newer news has come: that one has not reached it.
            About::Blocker { id, at } => super::blockers::update(dir, id, |b| {
                if b.latest_news().is_none_or(|latest| latest <= *at) {
                    b.log("delivered", "", Some("window"));
                }
            })
            .map(|_| ()),
            About::Approval { .. } | About::Message => Ok(()),
        };
        // The item may have been removed since.
        if let Err(e) = recorded {
            log::info!("recording the delivery of {:?} in {}: {}", owed.about, dir.display(), e);
        }
    }
    Ok(())
}

/// Send again what has not arrived.
pub fn send_again(dir: &Path) -> Result<(), String> {
    let now = Utc::now().to_rfc3339();
    change(dir, |list| {
        for owed in list.iter_mut() {
            owed.sent_at = None;
            owed.error = None;
            owed.next_try = None;
            owed.tries = 0;
            owed.made_at = now.clone();
        }
    })
}

/// Messages that have not arrived for `LATE`, as the window shows them.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NotArrived {
    pub count: usize,
    pub since: String,
    /// The first message's first line.
    pub text: String,
    pub why: String,
}

/// What to show of a session whose agent `runs` and works on a turn
/// (`in_turn`). A message kept for the end of a turn is on its way.
pub fn not_arrived(dir: &Path, runs: bool, in_turn: bool, now: DateTime<Utc>) -> Option<NotArrived> {
    let list = match load(dir) {
        Ok(list) => list,
        Err(why) => return Some(NotArrived { count: 1, since: now.to_rfc3339(), text: String::new(), why }),
    };
    let late: Vec<&Owed> = list
        .iter()
        .filter(|o| !(runs && in_turn && o.sent_at.is_none()))
        .filter(|o| past(Some(o.sent_at.as_deref().unwrap_or(&o.made_at)), LATE, now))
        .collect();
    let first = late.first()?;
    let why = match (&first.error, &first.sent_at) {
        _ if !runs => "The session is not running; it is sent once it runs again.".to_string(),
        (Some(e), _) => e.clone(),
        (None, Some(_)) => "Codex took it but started no turn with it.".to_string(),
        (None, None) => "Codex has not taken it yet.".to_string(),
    };
    Some(NotArrived {
        count: late.len(),
        since: first.made_at.clone(),
        text: first.text.lines().next().unwrap_or_default().to_string(),
        why,
    })
}

#[cfg(test)]
pub fn codex_session() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("twapp-owed-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(".twapp-session.json"), r#"{"session_id":"","name":"pictures","ticket_key":null,"last_resumed":null,"provider":"codex"}"#).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_owed_once_and_shown_when_it_does_not_arrive() {
        let d = codex_session();
        assert!(is_codex(&d));
        let about = About::Approval { id: "ab12cd34".into() };
        let first = owe(&d, about.clone(), "Approved: Publish\n").unwrap();
        assert_eq!(owe(&d, about, "Approved: Publish").unwrap(), first, "already owed");
        assert_eq!(first.message(), format!("Approved: Publish\n\n[twapp message {}]", first.id));
        owe(&d, About::Message, "Later reply").unwrap();
        owe(&d, About::Message, "Later reply").unwrap();
        assert_eq!(load(&d).unwrap().len(), 3, "plain messages are each their own");

        let now = Utc::now();
        let late = now + LATE + TimeDelta::seconds(5);
        assert_eq!(not_arrived(&d, true, false, now), None, "on its way");
        assert_eq!(not_arrived(&d, true, true, late), None, "kept for the end of the turn");
        let shown = not_arrived(&d, true, false, late).unwrap();
        assert_eq!((shown.count, shown.text.as_str(), shown.why.as_str()), (3, "Approved: Publish", "Codex has not taken it yet."));
        assert!(not_arrived(&d, false, false, late).unwrap().why.contains("not running"));
        change(&d, |l| l[0].sent_at = Some(now.to_rfc3339())).unwrap();
        assert!(not_arrived(&d, true, true, late).unwrap().why.contains("started no turn"));

        send_again(&d).unwrap();
        assert_eq!(load(&d).unwrap()[0].sent_at, None);
        let ids: Vec<String> = load(&d).unwrap().into_iter().map(|o| o.id).collect();
        settle(&d, &ids).unwrap();
        assert!(!path_in(&d).exists(), "nothing owed, no file");
        std::fs::write(path_in(&d), "{").unwrap();
        assert!(owe(&d, About::Message, "x").is_err(), "an unreadable list is not replaced");
        assert!(not_arrived(&d, true, false, now).is_some());
        let _ = std::fs::remove_dir_all(&d);
    }
}
