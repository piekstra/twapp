//! "Check these" on the card's older asks: ask each one's session whether it
//! still stands. A session that is suspended is woken for it, under the same
//! limits as after a restart, and suspended again; sessions go one at a time.
//! Each settles its own asks with `twapp decision keep` or `drop`, so nothing
//! here closes an ask.
//!
//! A run lives in memory: a window that quits ends it, and what was not
//! checked stays open, as before.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use super::hub::Hub;
use super::last_active::{admit, conditions, Limits, Look, Timers, CALM, GONE_FOR, READY_WITHIN, START_WITHIN};
use crate::cli::asks::{self, Ask, AskKind};
use crate::status::State;

const TICK: Duration = Duration::from_secs(2);
/// How long a session may take to answer.
const ANSWER_WITHIN: Duration = Duration::from_secs(10 * 60);
/// How long it may sit at a permission prompt before the next one goes on.
const PROMPT_FOR: Duration = Duration::from_secs(60);
/// How long after the message a session that shows no turn is taken to have
/// had one the polls missed.
const TURN_SEEN_WITHIN: Duration = Duration::from_secs(60);

/// One ask the user wants checked.
#[derive(Debug, Clone, Deserialize)]
pub struct Item {
    pub key: String,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq)]
enum Stage {
    Waiting,
    Starting,
    Asked,
    Done,
    Failed(String),
}

#[derive(Debug, Clone)]
struct Session {
    key: String,
    name: String,
    asks: Vec<String>,
    stage: Stage,
    /// Woken for this, so it is suspended again after.
    woken: bool,
    asked_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Default)]
struct Run {
    sessions: Vec<Session>,
    /// Why the next one is not woken yet.
    hold: Option<String>,
    stopped: bool,
    dropped: usize,
    kept: usize,
}

impl Run {
    fn over(&self) -> bool {
        self.sessions.iter().all(|s| matches!(s.stage, Stage::Done | Stage::Failed(_)) || (self.stopped && s.stage == Stage::Waiting))
    }
}

/// What the window shows of a run.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct View {
    running: bool,
    stopped: bool,
    /// Sessions, and how many of them are through.
    total: usize,
    done: usize,
    /// The session being asked.
    current: Option<String>,
    hold: Option<String>,
    /// Asks their sessions closed, and asks they say still stand.
    dropped: usize,
    kept: usize,
    failed: Vec<Failed>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
struct Failed {
    key: String,
    name: String,
    error: String,
}

#[derive(Default)]
pub struct AskCheck(Mutex<Option<Run>>);

impl AskCheck {
    /// Start checking these asks. Refused while a run goes on.
    pub fn start(&self, items: Vec<Item>) -> Result<(), String> {
        let mut inner = self.0.lock();
        if inner.as_ref().is_some_and(|r| !r.over()) {
            return Err("asks are being checked already".into());
        }
        let mut sessions: Vec<Session> = Vec::new();
        for item in items {
            match sessions.iter_mut().find(|s| s.key == item.key) {
                Some(s) => s.asks.push(item.id),
                None => {
                    let name = crate::cli::session::read_session(Path::new(&item.key)).map(|d| d.name).unwrap_or_else(|_| item.key.clone());
                    sessions.push(Session { key: item.key, name, asks: vec![item.id], stage: Stage::Waiting, woken: false, asked_at: None });
                }
            }
        }
        if sessions.is_empty() {
            return Err("nothing to check".into());
        }
        *inner = Some(Run { sessions, ..Default::default() });
        Ok(())
    }

    /// Ask no further session; the one being asked finishes.
    pub fn stop(&self) {
        if let Some(run) = self.0.lock().as_mut() {
            run.stopped = true;
            run.hold = None;
        }
    }

    /// Forget a run that is over.
    pub fn dismiss(&self) {
        let mut inner = self.0.lock();
        if inner.as_ref().is_some_and(Run::over) {
            *inner = None;
        }
    }

    pub fn view(&self) -> Option<View> {
        self.0.lock().as_ref().map(|run| View {
            running: !run.over(),
            stopped: run.stopped,
            total: run.sessions.len(),
            done: run.sessions.iter().filter(|s| matches!(s.stage, Stage::Done | Stage::Failed(_))).count(),
            current: run.sessions.iter().find(|s| matches!(s.stage, Stage::Starting | Stage::Asked)).map(|s| s.name.clone()),
            hold: run.hold.clone(),
            dropped: run.dropped,
            kept: run.kept,
            failed: run
                .sessions
                .iter()
                .filter_map(|s| match &s.stage {
                    Stage::Failed(error) => Some(Failed { key: s.key.clone(), name: s.name.clone(), error: error.clone() }),
                    _ => None,
                })
                .collect(),
        })
    }
}

/// What the window sees of the session at hand.
#[derive(Debug, Clone, Copy, Default)]
struct Seen {
    look: Look,
    /// How long ago it was asked.
    asked: Option<Duration>,
    /// How long it has sat at a permission prompt.
    prompt: Option<Duration>,
    /// It worked on a turn since it was asked.
    worked: bool,
    /// None of its asks is left to judge.
    settled: bool,
}

#[derive(Debug, PartialEq)]
enum Act {
    Wait,
    Wake,
    Ask,
    Finish,
    Fail(&'static str),
}

fn act(stage: &Stage, seen: Seen) -> Act {
    let look = seen.look;
    let Some(state) = look.state else { return Act::Fail("it is no longer in the window") };
    let ready = look.ready.is_some_and(|d| d >= CALM) || look.waits.is_some_and(|d| d >= READY_WITHIN + CALM);
    let stopped = look.gone.is_some_and(|d| d >= GONE_FOR);
    match stage {
        // Answered or dropped since the user asked for the check.
        Stage::Waiting if seen.settled => Act::Finish,
        Stage::Waiting if matches!(state, State::Suspended | State::Exited) => Act::Wake,
        Stage::Waiting | Stage::Starting if ready => Act::Ask,
        Stage::Waiting => Act::Wait,
        Stage::Starting if stopped => Act::Fail("its agent stopped again"),
        Stage::Starting if seen.prompt.is_some_and(|d| d >= PROMPT_FOR) => Act::Fail("it waits on a prompt"),
        Stage::Starting if look.started.is_some_and(|d| d >= START_WITHIN) => Act::Fail("it did not finish starting within 3 minutes"),
        Stage::Starting => Act::Wait,
        Stage::Asked if stopped || state == State::Suspended => Act::Fail("its agent stopped before it answered"),
        Stage::Asked if seen.prompt.is_some_and(|d| d >= PROMPT_FOR) => Act::Fail("it waits on a prompt"),
        Stage::Asked if look.waits.is_some_and(|d| d >= CALM) && (seen.settled || seen.worked || seen.asked.is_some_and(|d| d >= TURN_SEEN_WITHIN)) => Act::Finish,
        Stage::Asked if seen.asked.is_some_and(|d| d >= ANSWER_WITHIN) => Act::Fail("it did not answer within 10 minutes"),
        Stage::Asked => Act::Wait,
        Stage::Done | Stage::Failed(_) => Act::Wait,
    }
}

/// Whether the session said, since `asked`, that the ask still stands.
fn stands_since(ask: &Ask, asked: chrono::DateTime<chrono::Utc>) -> bool {
    [&ask.stands_at, &ask.updated_at].into_iter().flatten().any(|at| chrono::DateTime::parse_from_rfc3339(at).is_ok_and(|at| at >= asked))
}

/// The asks of `ids` that are open and not judged since `asked`.
fn left<'a>(asks: &'a [Ask], ids: &[String], asked: Option<chrono::DateTime<chrono::Utc>>) -> Vec<&'a Ask> {
    asks.iter()
        .filter(|a| ids.contains(&a.id) && a.is_open() && matches!(a.kind, AskKind::Decision | AskKind::Action))
        .filter(|a| !asked.is_some_and(|at| stands_since(a, at)))
        .collect()
}

fn message(asks: &[&Ask], woken: bool) -> String {
    let mut text = String::from(
        "twapp asks this for the user, who pressed \"Check these\" on old open items; nobody typed it. Do these items of yours still stand?\n",
    );
    for a in asks {
        let day = a.created_at.get(..10).unwrap_or("");
        text.push_str(&format!("- {} {} (asked {}): {}\n", a.kind.noun(), a.id, day, a.title));
    }
    text.push_str(
        "Judge each from what you know and, where a quick look settles it, from the facts. Then run one command for each:\n\
         - it still needs the user: `twapp decision keep <id>` (`twapp action keep <id>` for an action)\n\
         - it is settled or no longer needed: `twapp decision drop <id> --note \"<why>\"` (`twapp action drop` for an action)\n\
         Do not drop one only because it is old. If you cannot tell, keep it. Do not answer one for the user. \
         Do nothing else in this turn: start no other work, watchers or waits.",
    );
    if woken {
        text.push_str(" This session was suspended, and is suspended again once the turn ends.");
    }
    text
}

pub fn check_loop(hub: Arc<Hub>) {
    let mut timers = Timers::default();
    let mut at_hand = AtHand::default();
    loop {
        std::thread::sleep(TICK);
        if tick(&hub, &mut timers, &mut at_hand) {
            hub.emit_changed();
        }
    }
}

/// Times of the session being asked.
#[derive(Default)]
struct AtHand {
    asked: Option<Instant>,
    prompt: Option<Instant>,
    worked: bool,
}

/// One step of a run. Returns whether what the window shows changed.
fn tick(hub: &Hub, timers: &mut Timers, at_hand: &mut AtHand) -> bool {
    let before = hub.ask_check.view();
    if !before.as_ref().is_some_and(|v| v.running) {
        return false;
    }
    let (sessions, stopped) = match hub.ask_check.0.lock().as_ref() {
        Some(run) => (run.sessions.clone(), run.stopped),
        None => return false,
    };
    // The one at hand, else the first that can be asked now: a session that
    // is busy with a turn holds up no other.
    let active = sessions.iter().position(|s| matches!(s.stage, Stage::Starting | Stage::Asked));
    let candidates: Vec<usize> = match active {
        Some(i) => vec![i],
        None if stopped => Vec::new(),
        None => (0..sessions.len()).filter(|i| sessions[*i].stage == Stage::Waiting).collect(),
    };
    for i in candidates {
        let s = &sessions[i];
        let look = timers.look(hub, &s.key);
        let open = asks::load(Path::new(&s.key));
        if s.stage == Stage::Asked {
            at_hand.worked |= look.state == Some(State::Working);
        }
        if look.state == Some(State::NeedsApproval) {
            at_hand.prompt.get_or_insert_with(Instant::now);
        } else {
            at_hand.prompt = None;
        }
        let of_mine = matches!(s.stage, Stage::Starting | Stage::Asked);
        let seen = Seen {
            look,
            asked: at_hand.asked.filter(|_| of_mine).map(|t| t.elapsed()),
            prompt: at_hand.prompt.filter(|_| of_mine).map(|t| t.elapsed()),
            worked: at_hand.worked,
            settled: left(&open, &s.asks, s.asked_at).is_empty(),
        };
        let change = |f: &dyn Fn(&mut Run, usize)| {
            if let Some(run) = hub.ask_check.0.lock().as_mut() {
                f(run, i);
            }
        };
        match act(&s.stage, seen) {
            Act::Wait if active.is_none() => continue,
            Act::Wait => {}
            Act::Wake => {
                let (room, hold) = admit(1, 0, timers.last_start.map(|t| t.elapsed()), conditions, Limits::from_config());
                let hold = hold.map(|h| h.text());
                change(&|run, _| run.hold = hold.clone());
                if room == 0 {
                    // One that already runs may still be asked meanwhile.
                    continue;
                }
                *at_hand = AtHand::default();
                timers.last_start = Some(Instant::now());
                timers.starting.insert(s.key.clone(), Instant::now());
                change(&|run, i| (run.sessions[i].stage, run.sessions[i].woken) = (Stage::Starting, true));
                hub.emit_changed();
                if let Err(e) = hub.wake(&s.key, false) {
                    change(&|run, i| run.sessions[i].stage = Stage::Failed(e.clone()));
                }
            }
            Act::Ask => {
                let now = chrono::Utc::now();
                let text = message(&left(&open, &s.asks, None), s.woken);
                *at_hand = AtHand { asked: Some(Instant::now()), ..Default::default() };
                change(&|run, i| (run.sessions[i].stage, run.sessions[i].asked_at, run.hold) = (Stage::Asked, Some(now), None));
                hub.send_blocker_update(&s.key, &text, true);
            }
            outcome @ (Act::Finish | Act::Fail(_)) => {
                let still: Vec<String> = match s.asked_at {
                    Some(at) => open.iter().filter(|a| s.asks.contains(&a.id) && a.is_open() && stands_since(a, at)).map(|a| a.id.clone()).collect(),
                    None => Vec::new(),
                };
                // Raising one again says it stands, as `keep` does.
                for id in &still {
                    if let Err(e) = asks::keep(Path::new(&s.key), id) {
                        log::warn!("checking old asks of {}: {}", s.key, e);
                    }
                }
                let closed = s.asks.iter().filter(|id| !open.iter().any(|a| a.id == **id && a.is_open())).count();
                let unanswered = left(&open, &s.asks, s.asked_at).len();
                let stage = match outcome {
                    Act::Fail(why) => Stage::Failed(why.into()),
                    _ if unanswered > 0 => Stage::Failed(format!("it left {} unanswered", unanswered)),
                    _ => Stage::Done,
                };
                change(&|run, i| {
                    run.sessions[i].stage = stage.clone();
                    run.kept += still.len();
                    run.dropped += closed;
                });
                timers.starting.remove(&s.key);
                *at_hand = AtHand::default();
                // Refused when the session is busy after all, and left alone
                // once the user is on it.
                if s.woken && !hub.on_screen(&s.key) && hub.waits_for_input(&s.key) {
                    if let Err(e) = hub.suspend(&s.key, false) {
                        log::info!("checking old asks: {} stays awake: {}", s.key, e);
                    }
                }
            }
        }
        break;
    }
    hub.ask_check.view() != before
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Option<Duration> {
        Some(Duration::from_secs(n))
    }

    #[test]
    fn a_session_is_woken_asked_once_and_finished_when_its_turn_ends() {
        let at = |state| Look { state: Some(state), ..Default::default() };
        let seen = |look| Seen { look, ..Default::default() };
        let idle = Look { waits: secs(8), ready: Some(CALM), ..at(State::YourTurn) };
        for (stage, seen, expected) in [
            (Stage::Waiting, seen(at(State::Suspended)), Act::Wake),
            (Stage::Waiting, Seen { settled: true, ..seen(at(State::Suspended)) }, Act::Finish),
            (Stage::Waiting, seen(at(State::Working)), Act::Wait),
            (Stage::Waiting, seen(idle), Act::Ask),
            (Stage::Waiting, Seen::default(), Act::Fail("it is no longer in the window")),
            (Stage::Starting, seen(Look { started: secs(20), ..at(State::Starting) }), Act::Wait),
            (Stage::Starting, seen(Look { waits: secs(8), ready: secs(1), started: secs(20), ..at(State::YourTurn) }), Act::Wait),
            (Stage::Starting, seen(idle), Act::Ask),
            (Stage::Starting, seen(Look { gone: Some(GONE_FOR), ..at(State::Shell) }), Act::Fail("its agent stopped again")),
            (Stage::Starting, seen(Look { started: Some(START_WITHIN), ..at(State::Starting) }), Act::Fail("it did not finish starting within 3 minutes")),
            (Stage::Asked, Seen { asked: secs(4), ..seen(idle) }, Act::Wait),
            (Stage::Asked, Seen { asked: secs(30), worked: true, ..seen(at(State::Working)) }, Act::Wait),
            (Stage::Asked, Seen { asked: secs(30), worked: true, settled: true, ..seen(at(State::Working)) }, Act::Wait),
            (Stage::Asked, Seen { asked: secs(40), worked: true, ..seen(idle) }, Act::Finish),
            (Stage::Asked, Seen { asked: Some(TURN_SEEN_WITHIN), ..seen(idle) }, Act::Finish),
            (Stage::Asked, Seen { asked: secs(20), prompt: secs(10), ..seen(at(State::NeedsApproval)) }, Act::Wait),
            (Stage::Asked, Seen { asked: secs(90), prompt: Some(PROMPT_FOR), ..seen(at(State::NeedsApproval)) }, Act::Fail("it waits on a prompt")),
            (Stage::Asked, Seen { asked: Some(ANSWER_WITHIN), ..seen(at(State::Working)) }, Act::Fail("it did not answer within 10 minutes")),
            (Stage::Asked, seen(at(State::Suspended)), Act::Fail("its agent stopped before it answered")),
        ] {
            assert_eq!(act(&stage, seen), expected, "{:?} {:?}", stage, seen);
        }
    }

    fn dir() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("twapp-ask-check-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn what_a_session_kept_raised_again_or_closed_is_judged() {
        let d = dir();
        let add = |title: &str| asks::add(&d, AskKind::Decision, title, Default::default()).unwrap().0.id;
        let ids = vec![add("Which font?"), add("Which color?"), add("Which size?"), add("Which grid?")];
        let asked = chrono::Utc::now();
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(left(&asks::load(&d), &ids, Some(asked)).len(), 4);
        asks::keep(&d, &ids[0]).unwrap();
        add("Which color?");
        asks::update(&d, &ids[2], |a| {
            a.close(asks::AskStatus::Dropped, Some("the font has one size"), "agent");
            Ok(())
        })
        .unwrap();
        let open = asks::load(&d);
        assert_eq!(left(&open, &ids, Some(asked)).iter().map(|a| a.id.clone()).collect::<Vec<_>>(), ids[3..]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_message_names_each_ask_and_how_to_settle_it() {
        let d = dir();
        let (ask, _) = asks::add(&d, AskKind::Decision, "Which font?", Default::default()).unwrap();
        let text = message(&[&ask], true);
        assert!(text.contains(&format!("- decision {} (asked {}): Which font?\n", ask.id, &ask.created_at[..10])), "{}", text);
        assert!(text.contains("twapp decision keep <id>") && text.contains("Do not drop one only because it is old."));
        assert!(text.ends_with("is suspended again once the turn ends."));
        assert!(!message(&[&ask], false).contains("suspended"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_run_groups_asks_by_session_and_can_be_stopped() {
        let item = |key: &str, id: &str| Item { key: key.into(), id: id.into() };
        let check = AskCheck::default();
        assert!(check.start(Vec::new()).is_err());
        check.start(vec![item("/work/a", "1"), item("/work/b", "2"), item("/work/a", "3")]).unwrap();
        assert!(check.start(vec![item("/work/c", "4")]).is_err(), "one run at a time");
        check.dismiss();
        let view = check.view().unwrap();
        assert_eq!((view.total, view.done, view.running), (2, 0, true));
        check.stop();
        assert!(!check.view().unwrap().running);
        check.dismiss();
        assert_eq!(check.view(), None);
    }
}
