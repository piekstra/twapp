//! Whether the user is at the Mac, for `slack_asks` routes with `when: away`
//! (`cli::slack`). The window reads the signals (`gui::presence`); what they
//! mean is decided here, on a clock passed in.

use std::time::Duration;

use chrono::{DateTime, Utc};

/// What the window knows of the user's whereabouts. The default, nothing
/// known, counts as away: an ask nobody sees is worse than one seen twice.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Signals {
    /// Since the last key press, click, or movement of a mouse or trackpad.
    pub idle: Option<Duration>,
    /// The screen is locked, or another user's session is on it.
    pub locked: bool,
    pub display_asleep: bool,
    /// When the user last wrote to a session through Remote Control.
    pub remote_prompt: Option<DateTime<Utc>>,
}

/// Why the user counts as away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Away {
    Unknown,
    Locked,
    DisplayAsleep,
    /// Their last act was a message through Remote Control.
    Remote,
    Idle,
}

impl Away {
    pub fn why(self) -> &'static str {
        match self {
            Self::Unknown => "whether you are at the Mac is not known",
            Self::Locked => "the screen is locked",
            Self::DisplayAsleep => "the display is asleep",
            Self::Remote => "your last message came through Remote Control",
            Self::Idle => "the keyboard and mouse are idle",
        }
    }
}

impl Signals {
    /// Why the user is away from the Mac; none while they are at it. The
    /// newest act counts: a message sent through Remote Control means away
    /// until the keyboard or mouse is used after it.
    pub fn away(&self, now: DateTime<Utc>, after: Duration) -> Option<Away> {
        let Some(idle) = self.idle else { return Some(Away::Unknown) };
        if self.locked {
            return Some(Away::Locked);
        }
        if self.display_asleep {
            return Some(Away::DisplayAsleep);
        }
        let last_input = chrono::Duration::from_std(idle).ok().and_then(|idle| now.checked_sub_signed(idle));
        if self.remote_prompt.is_some_and(|sent| last_input.is_none_or(|used| sent > used)) {
            return Some(Away::Remote);
        }
        (idle >= after).then_some(Away::Idle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AFTER: Duration = Duration::from_secs(5 * 60);

    fn now() -> DateTime<Utc> {
        "2026-12-28T12:00:00Z".parse().unwrap()
    }

    fn idle(seconds: u64) -> Signals {
        Signals { idle: Some(Duration::from_secs(seconds)), ..Default::default() }
    }

    #[test]
    fn at_the_mac_until_the_keyboard_and_mouse_rest_for_the_time_set() {
        assert_eq!(idle(0).away(now(), AFTER), None);
        assert_eq!(idle(299).away(now(), AFTER), None);
        assert_eq!(idle(300).away(now(), AFTER), Some(Away::Idle));
        assert_eq!(idle(300).away(now(), Duration::from_secs(600)), None);
    }

    #[test]
    fn a_locked_or_dark_screen_is_away_however_recent_the_last_key() {
        assert_eq!(Signals { locked: true, ..idle(1) }.away(now(), AFTER), Some(Away::Locked));
        assert_eq!(Signals { display_asleep: true, ..idle(1) }.away(now(), AFTER), Some(Away::DisplayAsleep));
    }

    #[test]
    fn a_remote_message_is_away_until_the_mac_is_used_after_it() {
        let sent = |ago: i64, idle_for: u64| Signals { remote_prompt: Some(now() - chrono::Duration::seconds(ago)), ..idle(idle_for) };
        assert_eq!(sent(30, 60).away(now(), AFTER), Some(Away::Remote), "left a minute ago, wrote from the phone since");
        assert_eq!(sent(30, 5).away(now(), AFTER), None, "back at the keyboard since");
        assert_eq!(sent(3600, 60).away(now(), AFTER), None);
    }

    #[test]
    fn what_is_not_known_counts_as_away() {
        assert_eq!(Signals::default().away(now(), AFTER), Some(Away::Unknown));
        assert_eq!(Signals { idle: Some(Duration::MAX), ..Default::default() }.away(now(), AFTER), Some(Away::Idle));
    }
}
