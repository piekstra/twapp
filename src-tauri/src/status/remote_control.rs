//! Whether a Claude session has Remote Control on, and if not, how it went
//! off: Claude Code's status file says whether it is connected now, and the
//! transcript says what happened last. A login with another account ends
//! Remote Control in every session on the machine and nothing reconnects it;
//! a user who turned it off must keep it off, and the status file looks the
//! same after both.

use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// `bridgeSessionId` in the status file, without the id: it is part of the
/// session's link.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Link {
    /// The key is missing: not on since this process started.
    #[default]
    Never,
    /// The key is null: it was on in this process and is off.
    Off,
    On,
}

impl<'de> Deserialize<'de> for Link {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match Value::deserialize(d)? {
            Value::String(id) if !id.is_empty() => Self::On,
            _ => Self::Off,
        })
    }
}

/// What a transcript record says happened to Remote Control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Connected,
    /// The machine signed in to another account.
    LostAtLogin,
    /// Disconnected from the panel `/remote-control` opens.
    TurnedOff,
    /// Ended for another reason (the organization's policy, a server error).
    LostOtherwise,
    /// `/remote-control` was entered; what came of it is a later record.
    Entered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Last {
    pub event: Event,
    pub at: Option<DateTime<Utc>>,
}

/// The last thing the transcript records about Remote Control from byte
/// `from` on, and the byte the reading ended at.
pub fn last_event(transcript: &Path, from: u64) -> std::io::Result<(Option<Last>, u64)> {
    let mut file = BufReader::with_capacity(1024 * 1024, std::fs::File::open(transcript)?);
    file.seek(SeekFrom::Start(from))?;
    let (mut end, mut last, mut line) = (from, None, Vec::new());
    loop {
        line.clear();
        // A last line still being written is read again next time.
        if file.read_until(b'\n', &mut line)? == 0 || line.last() != Some(&b'\n') {
            return Ok((last, end));
        }
        end += line.len() as u64;
        last = event_of(&line).or(last);
    }
}

fn event_of(line: &[u8]) -> Option<Last> {
    // Transcripts run to hundreds of megabytes; only a line that may be one is parsed.
    static NAMED: std::sync::LazyLock<regex::bytes::Regex> =
        std::sync::LazyLock::new(|| regex::bytes::Regex::new("Remote Control|/remote-control").expect("a fixed pattern"));
    if !NAMED.is_match(line) {
        return None;
    }
    let record: Value = serde_json::from_slice(line).ok()?;
    if record["isSidechain"] == true {
        return None;
    }
    // What a user or a tool wrote is in `user` records too, so only the ones
    // that are exactly a local command's count.
    let text = match record["type"].as_str()? {
        "system" => record["content"].as_str()?,
        "user" => record["message"]["content"].as_str()?,
        _ => return None,
    }
    .trim();
    let printed = text.strip_prefix("<local-command-stdout>").and_then(|t| t.strip_suffix("</local-command-stdout>"));
    let event = match (record["subtype"].as_str(), printed) {
        (Some("bridge_status"), _) if text.starts_with("/remote-control is active") => Event::Connected,
        (_, Some("Login successful. Remote Control disconnected.")) => Event::LostAtLogin,
        (Some("local_command"), Some("Remote Control disconnected.")) => Event::TurnedOff,
        (Some("local_command"), None) if text.starts_with("<command-name>/remote-control</command-name>") => Event::Entered,
        (Some("informational"), _) if text.starts_with("Remote Control disconnected") && text.contains("signed-in claude.ai account or organization changed") => {
            Event::LostAtLogin
        }
        // Other notices start with "Remote Control" too, such as the one
        // after connecting under another account.
        (Some("informational"), _) if ["disconnected", "stopped", "was turned off"].iter().any(|end| text.strip_prefix("Remote Control ").is_some_and(|t| t.starts_with(end))) => {
            Event::LostOtherwise
        }
        _ => return None,
    };
    let at = record["timestamp"].as_str().and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.with_timezone(&Utc));
    Some(Last { event, at })
}

/// Where a session stands with Remote Control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    On,
    /// It was on in the running agent until a login change.
    LostAtLogin,
    /// It was on until a login change, and the agent was restarted since.
    LostBeforeRestart,
    TurnedOff,
    /// `/remote-control` was entered since it went off, and it is not on.
    Tried,
    LostOtherwise,
    /// Off, and the conversation does not say how.
    Unknown,
    NeverUsed,
}

impl Standing {
    pub fn of(link: Link, last: Option<Last>, started_at: Option<DateTime<Utc>>) -> Self {
        if link == Link::On {
            return Self::On;
        }
        match last.map(|l| (l.event, l.at)) {
            Some((Event::LostAtLogin, at)) => match (link, at, started_at) {
                (Link::Off, Some(at), Some(started)) if at >= started => Self::LostAtLogin,
                _ => Self::LostBeforeRestart,
            },
            Some((Event::TurnedOff, _)) => Self::TurnedOff,
            Some((Event::Entered, _)) => Self::Tried,
            Some((Event::LostOtherwise, _)) => Self::LostOtherwise,
            Some((Event::Connected, _)) => Self::Unknown,
            None if link == Link::Off => Self::Unknown,
            None => Self::NeverUsed,
        }
    }

    /// Why Remote Control is not turned back on here, or `None` when a login
    /// change ended it. `named`: the user or agent named this session.
    pub fn refusal(self, named: bool) -> Option<&'static str> {
        match self {
            Self::LostAtLogin => None,
            Self::LostBeforeRestart if named => None,
            Self::On => Some("Remote Control is already on"),
            Self::LostBeforeRestart => Some("its agent was restarted since the login change; name it with --dir to turn Remote Control back on"),
            Self::TurnedOff => Some("the user turned Remote Control off"),
            Self::Tried => Some("/remote-control was entered there since it went off and did not connect"),
            Self::LostOtherwise => Some("Remote Control ended for a reason other than a login change; its terminal says which"),
            Self::Unknown => Some("Remote Control is off and the conversation does not say how that happened"),
            Self::NeverUsed => Some("Remote Control was never on there"),
        }
    }
}

/// `Standing` of the agent process `file` describes, and the byte its
/// conversation was read to (0 when it is on, which needs no reading).
pub fn standing(file: &super::claude::ClaudeStatusFile, transcript: &Path) -> std::io::Result<(Standing, u64)> {
    let (last, end) = if file.remote_control == Link::On { (None, 0) } else { last_event(transcript, 0)? };
    let started = file.started_at.and_then(|ms| DateTime::from_timestamp_millis(ms as i64));
    Ok((Standing::of(file.remote_control, last, started), end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/remote_control").join(name)
    }

    fn event(name: &str) -> Option<Event> {
        last_event(&fixture(name), 0).unwrap().0.map(|l| l.event)
    }

    #[test]
    fn a_transcript_tells_a_login_change_from_turning_it_off() {
        assert_eq!(event("lost-at-login.jsonl"), Some(Event::LostAtLogin));
        assert_eq!(event("login-in-this-session.jsonl"), Some(Event::LostAtLogin));
        assert_eq!(event("turned-off.jsonl"), Some(Event::TurnedOff));
        assert_eq!(event("on-again.jsonl"), Some(Event::Connected));
        assert_eq!(event("on-under-another-account.jsonl"), Some(Event::Connected), "the notice after it ends nothing");
        assert_eq!(event("tried-since.jsonl"), Some(Event::Entered));
        assert_eq!(event("policy.jsonl"), Some(Event::LostOtherwise));
        assert_eq!(event("only-talked-about.jsonl"), None, "text in prompts, replies, tool results and subagents is not an event");
    }

    #[test]
    fn reading_goes_on_from_where_it_ended() {
        let path = std::env::temp_dir().join(format!("twapp-rc-{}.jsonl", uuid::Uuid::new_v4()));
        let lost = std::fs::read_to_string(fixture("lost-at-login.jsonl")).unwrap();
        std::fs::write(&path, &lost).unwrap();
        let (_, end) = last_event(&path, 0).unwrap();
        assert_eq!(end, lost.len() as u64);
        assert_eq!(last_event(&path, end).unwrap(), (None, end));
        let on = r#"{"type":"system","subtype":"bridge_status","content":"/remote-control is active"}"#;
        std::fs::write(&path, format!("{lost}{on}")).unwrap();
        assert_eq!(last_event(&path, end).unwrap(), (None, end), "half a line is not read yet");
        std::fs::write(&path, format!("{lost}{on}\n")).unwrap();
        assert_eq!(last_event(&path, end).unwrap().0.unwrap().event, Event::Connected);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn only_a_login_change_leaves_a_session_to_restore() {
        let started = DateTime::parse_from_rfc3339("2026-12-01T10:00:00Z").unwrap().with_timezone(&Utc);
        let at = |event, minutes| Some(Last { event, at: Some(started + chrono::TimeDelta::minutes(minutes)) });
        let of = |link, last| Standing::of(link, last, Some(started));

        assert_eq!(of(Link::Off, at(Event::LostAtLogin, 5)), Standing::LostAtLogin);
        assert_eq!(of(Link::Never, at(Event::LostAtLogin, -5)), Standing::LostBeforeRestart);
        assert_eq!(of(Link::Off, at(Event::LostAtLogin, -5)), Standing::LostBeforeRestart);
        assert_eq!(Standing::of(Link::Off, at(Event::LostAtLogin, 5), None), Standing::LostBeforeRestart);
        assert_eq!(of(Link::On, at(Event::LostAtLogin, 5)), Standing::On);
        assert_eq!(of(Link::Off, at(Event::TurnedOff, 5)), Standing::TurnedOff);
        assert_eq!(of(Link::Off, at(Event::Entered, 5)), Standing::Tried);
        assert_eq!(of(Link::Off, at(Event::LostOtherwise, 5)), Standing::LostOtherwise);
        assert_eq!(of(Link::Off, at(Event::Connected, 5)), Standing::Unknown);
        assert_eq!(of(Link::Off, None), Standing::Unknown);
        assert_eq!(of(Link::Never, None), Standing::NeverUsed);

        for named in [false, true] {
            assert_eq!(Standing::LostAtLogin.refusal(named), None);
            for s in [Standing::On, Standing::TurnedOff, Standing::Tried, Standing::LostOtherwise, Standing::Unknown, Standing::NeverUsed] {
                assert!(s.refusal(named).is_some(), "{:?}", s);
            }
        }
        assert!(Standing::LostBeforeRestart.refusal(false).unwrap().contains("--dir"));
        assert_eq!(Standing::LostBeforeRestart.refusal(true), None);
    }

    #[test]
    fn the_status_file_tells_null_from_missing() {
        let link = |json: &str| serde_json::from_str::<super::super::claude::ClaudeStatusFile>(json).unwrap().remote_control;
        assert_eq!(link(r#"{"pid":1}"#), Link::Never);
        assert_eq!(link(r#"{"pid":1,"bridgeSessionId":null}"#), Link::Off);
        assert_eq!(link(r#"{"pid":1,"bridgeSessionId":"example"}"#), Link::On);
    }
}
