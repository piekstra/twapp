use super::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};

const OWNER: &str = "U0OWNER001";
const OTHER: &str = "U0OTHER001";

#[derive(Default)]
struct FakeChannel {
    posts: RefCell<Vec<Reply>>,
    threads: RefCell<BTreeMap<String, Vec<Reply>>>,
    replies: RefCell<Vec<(String, String)>>,
    reactions: RefCell<Vec<(String, String, bool)>>,
    history_calls: Cell<u32>,
    fail_history: RefCell<Option<CallError>>,
    /// Replies in these threads fail, with this error, every time.
    fail_reply: RefCell<BTreeMap<String, String>>,
    /// The next reaction fails with this error.
    fail_react: RefCell<Option<CallError>>,
    /// Every reply hangs, as a call waiting on a keychain prompt does.
    hang_reply: Cell<bool>,
    /// Every reaction hangs.
    hang_react: Cell<bool>,
    /// Slack calls made, of any kind.
    calls: Cell<u32>,
}

impl Channel for &FakeChannel {
    fn history(&self, _: &Target, oldest: &str) -> Result<Vec<Reply>, CallError> {
        self.history_calls.set(self.history_calls.get() + 1);
        if let Some(e) = self.fail_history.borrow_mut().take() {
            return Err(e);
        }
        // Newest first, as slck prints it.
        let mut posts: Vec<Reply> = self.posts.borrow().iter().filter(|p| newer(&p.ts, oldest)).cloned().collect();
        posts.reverse();
        Ok(posts)
    }
    fn thread(&self, _: &Target, ts: &str, since: Option<&str>) -> Result<Vec<Reply>, CallError> {
        Ok(self.threads.borrow().get(ts).cloned().unwrap_or_default().into_iter().filter(|r| since.is_none_or(|s| newer(&r.ts, s))).collect())
    }
    fn reply(&self, _: &Target, ts: &str, text: &str) -> Result<(), CallError> {
        self.calls.set(self.calls.get() + 1);
        if self.hang_reply.get() {
            return Err(CallError::Hung("slck messages send gave no answer in 30 s".into()));
        }
        if let Some(e) = self.fail_reply.borrow().get(ts) {
            return Err(CallError::Failed(e.clone()));
        }
        self.replies.borrow_mut().push((ts.to_string(), text.to_string()));
        Ok(())
    }
    fn react(&self, _: &Target, ts: &str, name: &str) -> Result<(), CallError> {
        self.calls.set(self.calls.get() + 1);
        if self.hang_react.get() {
            return Err(CallError::Hung("slck messages react gave no answer in 30 s".into()));
        }
        // A message that is gone refuses reactions as well as replies.
        if let Some(e) = self.fail_reply.borrow().get(ts).filter(|e| e.contains("not_found")) {
            return Err(CallError::Failed(e.clone()));
        }
        if let Some(e) = self.fail_react.borrow_mut().take() {
            return Err(e);
        }
        self.reactions.borrow_mut().push((ts.to_string(), name.to_string(), true));
        Ok(())
    }
    fn unreact(&self, _: &Target, ts: &str, name: &str) -> Result<(), CallError> {
        self.reactions.borrow_mut().push((ts.to_string(), name.to_string(), false));
        Ok(())
    }
    fn permalink(&self, _: &Target, ts: &str) -> Result<String, CallError> {
        Ok(format!("https://example.slack.com/archives/C0REQ00001/p{}", ts.replace('.', "")))
    }
}

impl FakeChannel {
    fn post(&self, ts: &str, user: &str, text: &str) {
        self.posts.borrow_mut().push(Reply { ts: ts.into(), user: user.into(), text: text.into() });
    }
    fn answer(&self, thread: &str, ts: &str, user: &str, text: &str) {
        self.threads.borrow_mut().entry(thread.to_string()).or_default().push(Reply { ts: ts.into(), user: user.into(), text: text.into() });
    }
    fn replies_to(&self, ts: &str) -> Vec<String> {
        self.replies.borrow().iter().filter(|(t, _)| t == ts).map(|(_, text)| text.clone()).collect()
    }
    /// The reactions on `ts` at the end, in the order first added.
    fn reacted(&self, ts: &str) -> Vec<String> {
        let mut on: Vec<String> = Vec::new();
        for (t, name, add) in self.reactions.borrow().iter().filter(|(t, _, _)| t == ts) {
            let _ = t;
            if *add && !on.contains(name) {
                on.push(name.clone());
            } else if !*add {
                on.retain(|n| n != name);
            }
        }
        on
    }
}

#[derive(Default)]
struct FakeDesk {
    candidates: Vec<Candidate>,
    routing: RefCell<VecDeque<Result<Routing, String>>>,
    route_calls: Cell<u32>,
    started: RefCell<Vec<(String, String, String)>>,
    fail_start: RefCell<Option<String>>,
    running: RefCell<HashSet<String>>,
    ready: RefCell<HashSet<String>>,
    woke: RefCell<Vec<String>>,
    sent: RefCell<Vec<(String, String)>>,
    fail_send: Cell<bool>,
}

impl Desk for FakeDesk {
    fn candidates(&self, _: &SlackRoute) -> Vec<Candidate> {
        self.candidates.clone()
    }
    fn route(&self, _: &SlackRoute, _: &str, _: &[Candidate]) -> Result<Routing, String> {
        self.route_calls.set(self.route_calls.get() + 1);
        self.routing.borrow_mut().pop_front().unwrap_or_else(|| Err("no answer scripted".into()))
    }
    fn start(&self, route: &SlackRoute, name: &str, brief: &str) -> Result<(String, String), String> {
        if let Some(e) = self.fail_start.borrow_mut().take() {
            return Err(e);
        }
        self.started.borrow_mut().push((route.name.clone(), name.to_string(), brief.to_string()));
        Ok((format!("/work/{}", name), name.to_string()))
    }
    fn name(&self, session: &str) -> Option<String> {
        self.candidates.iter().find(|c| c.key == session).map(|c| c.name.clone())
    }
    fn runs(&self, session: &str) -> bool {
        self.running.borrow().contains(session)
    }
    fn wake(&self, session: &str) -> Result<(), String> {
        self.woke.borrow_mut().push(session.to_string());
        Ok(())
    }
    fn ready(&self, session: &str) -> bool {
        self.runs(session) && self.ready.borrow().contains(session)
    }
    fn send(&self, session: &str, text: &str) -> Result<(), String> {
        if self.fail_send.get() {
            return Err("its agent stopped".into());
        }
        self.sent.borrow_mut().push((session.to_string(), text.to_string()));
        Ok(())
    }
}

impl FakeDesk {
    fn with(names: &[&str]) -> Self {
        let desk = Self {
            candidates: names
                .iter()
                .map(|n| Candidate { key: format!("/work/{}", n), name: n.to_string(), effort: None, state: "your_turn".into(), headline: format!("{} work", n), doing: String::new() })
                .collect(),
            ..Default::default()
        };
        for n in names {
            desk.running.borrow_mut().insert(format!("/work/{}", n));
            desk.ready.borrow_mut().insert(format!("/work/{}", n));
        }
        desk
    }
    fn answers(&self, routing: Routing) {
        self.routing.borrow_mut().push_back(Ok(routing));
    }
}

fn route() -> SlackRoute {
    SlackRoute {
        name: "crane".into(),
        workspace: "Crane".into(),
        profile: "crane".into(),
        channel: "C0DEC00001".into(),
        channel_name: Some("decisions".into()),
        owner: OWNER.into(),
        default: false,
        permission_dialogs: false,
        when: crate::cli::config::SlackWhen::Always,
        away_after: 5,
        efforts: vec![],
        repos: vec![],
        directories: vec![],
        names: vec![],
        people: vec![],
        invalid_people: vec![],
        remind: None,
        requests: Some(SlackRequests { channel: "C0REQ00001".into(), channel_name: Some("work-requests".into()), model: None }),
        invalid_requests: None,
        follow_ups: Default::default(),
        invalid_follow_ups: None,
    }
}

fn noon() -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339("2026-12-30T12:00:00Z").unwrap().with_timezone(&chrono::Utc)
}

/// A ts `secs` seconds after noon.
fn ts(secs: i64) -> String {
    format!("{}.000100", noon().timestamp() + secs)
}

struct World {
    dir: PathBuf,
}

impl World {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("twapp-requests-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }
    fn engine<'a>(&self, slack: &'a FakeChannel) -> Requests<&'a FakeChannel> {
        Requests::new(vec![route()], slack, self.dir.join("state/requests.json"))
    }
    fn state(&self) -> State {
        read_state(&self.dir.join("state/requests.json")).unwrap()
    }
    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("state/slack.log")).unwrap_or_default()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn after(secs: i64) -> chrono::DateTime<chrono::Utc> {
    noon() + chrono::Duration::seconds(secs)
}

#[test]
fn a_channel_is_followed_from_the_moment_twapp_first_reads_it() {
    let world = World::new();
    let slack = FakeChannel::default();
    slack.post(&ts(-60), OWNER, "an old post, written before");
    let desk = FakeDesk::with(&["Story 2"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    assert_eq!(slack.history_calls.get(), 0, "the first pass only notes where it starts");
    engine.tick(&desk, after(20));
    assert_eq!(desk.route_calls.get(), 0, "a post from before is left alone");
    assert!(world.log().contains("following the channel from now"));
}

#[test]
fn the_owners_request_goes_to_the_session_that_owns_it_and_others_posts_are_left() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Picture book: story 2", "KDP publishing CLI"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(5), OTHER, "can someone look at my thing");
    slack.post(&ts(10), OWNER, "Story 2 needs a softer ending &amp; a new cover ¦ both");
    desk.answers(Routing::Session { key: "/work/Picture book: story 2".into(), name: "x".into(), why: "It writes story 2.".into() });
    engine.tick(&desk, after(20));

    assert_eq!(desk.route_calls.get(), 1, "the other person's post is not routed");
    assert!(world.log().contains(&format!("left a post by {} at {}", OTHER, ts(5))), "{}", world.log());
    assert_eq!(slack.replies_to(&ts(10)), vec!["This goes to *Picture book: story 2*: It writes story 2.".to_string()]);
    let sent = desk.sent.borrow();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "/work/Picture book: story 2");
    assert!(sent[0].1.contains("> Story 2 needs a softer ending & a new cover | both"), "the post as written: {}", sent[0].1);
    assert!(sent[0].1.contains("Crane #work-requests, https://example.slack.com/archives/"), "{}", sent[0].1);
    assert!(sent[0].1.contains("because it writes story 2"), "{}", sent[0].1);
    assert_eq!(slack.reacted(&ts(10)), vec![SENT.to_string()], ":eyes: while routing, then the check once the session has it");
    assert!(slack.reacted(&ts(5)).is_empty(), "nothing marks another person's post");
}

#[test]
fn a_busy_session_gets_the_request_when_its_turn_ends_and_a_stopped_one_is_woken_once() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Busy", "Stopped"]);
    desk.ready.borrow_mut().remove("/work/Busy");
    desk.running.borrow_mut().remove("/work/Stopped");
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "for the busy one");
    slack.post(&ts(11), OWNER, "for the stopped one");
    desk.answers(Routing::Session { key: "/work/Busy".into(), name: "x".into(), why: "".into() });
    desk.answers(Routing::Session { key: "/work/Stopped".into(), name: "x".into(), why: "".into() });
    engine.tick(&desk, after(20));
    assert_eq!(desk.route_calls.get(), 1, "one routing call a pass");
    engine.tick(&desk, after(40));
    engine.tick(&desk, after(60));

    assert_eq!(slack.replies_to(&ts(10)), vec!["This goes to *Busy*. It gets it when its current turn ends.".to_string()]);
    assert!(desk.sent.borrow().is_empty());
    assert_eq!(*desk.woke.borrow(), vec!["/work/Stopped".to_string()], "woken once, not on every pass");
    assert_eq!(slack.reacted(&ts(10)), vec![SEEN.to_string()]);

    desk.ready.borrow_mut().insert("/work/Busy".into());
    desk.running.borrow_mut().insert("/work/Stopped".into());
    engine.tick(&desk, after(80));
    let sent: Vec<String> = desk.sent.borrow().iter().map(|(k, _)| k.clone()).collect();
    assert_eq!(sent, vec!["/work/Busy".to_string(), "/work/Stopped".to_string()]);
    assert_eq!(slack.reacted(&ts(10)), vec![SENT.to_string()]);
    assert_eq!(slack.reacted(&ts(11)), vec![SENT.to_string()]);
}

#[test]
fn a_request_no_session_owns_starts_one_pinned_to_the_route_with_the_post_as_its_brief() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "We may need a Mascot model and likeness effort as well");
    desk.answers(Routing::New { name: "Mascot model and likeness".into(), why: "none models Mascot".into() });
    engine.tick(&desk, after(20));

    let started = desk.started.borrow();
    assert_eq!((started[0].0.as_str(), started[0].1.as_str()), ("crane", "Mascot model and likeness"));
    assert!(started[0].2.contains("> We may need a Mascot model and likeness effort as well"), "{}", started[0].2);
    assert!(started[0].2.contains("twapp started this session for it"));
    assert_eq!(slack.replies_to(&ts(10)), vec!["Started a new session for this: *Mascot model and likeness*.".to_string()]);
    assert_eq!(slack.reacted(&ts(10)), vec![SENT.to_string()]);
    assert!(desk.sent.borrow().is_empty(), "the brief is its first message; nothing else is sent");
}

#[test]
fn an_unsure_route_asks_in_the_thread_and_the_owners_reply_decides() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2", "Story review system", "KDP publishing CLI"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "the review page should show the new story");
    desk.answers(Routing::Ask { keys: vec!["/work/Story review system".into(), "/work/Story 2".into()], name: "Review page shows new story".into(), why: "Two sessions might.".into() });
    engine.tick(&desk, after(20));
    assert_eq!(
        slack.replies_to(&ts(10)),
        vec!["Which session is this for? Two sessions might.\n1. *Story review system*\n2. *Story 2*\n3. A new session, *Review page shows new story*\nReply with a number, `new`, `skip`, or a session's name.".to_string()]
    );
    assert_eq!(world.state().channels["crane"].requests[0].stage, Stage::Asking);

    slack.answer(&ts(10), &ts(30), OTHER, "1");
    slack.answer(&ts(10), &ts(31), OWNER, "hmm, whichever");
    engine.tick(&desk, after(40));
    assert!(desk.sent.borrow().is_empty(), "another person's reply picks nothing");
    assert!(slack.replies_to(&ts(10))[1].starts_with("I can't tell which that is: reply with a number from 1 to 3"), "{:?}", slack.replies_to(&ts(10)));

    slack.answer(&ts(10), &ts(50), OWNER, "2.");
    engine.tick(&desk, after(45));
    assert!(desk.sent.borrow().is_empty(), "the thread is read every 20 seconds");
    engine.tick(&desk, after(60));
    assert_eq!(desk.sent.borrow()[0].0, "/work/Story 2");
    assert_eq!(slack.replies_to(&ts(10)).last().unwrap(), "This goes to *Story 2*.");
}

#[test]
fn the_owner_can_answer_a_question_with_new_skip_or_a_name() {
    let names = ["Story 2", "Story review system", "KDP publishing CLI"];
    let all: Vec<(String, String)> = names.iter().map(|n| (format!("/work/{}", n), n.to_string())).collect();
    let offered = vec!["/work/Story review system".to_string(), "/work/Story 2".to_string()];
    assert_eq!(pick("1", &offered, &all), Some(Pick::Session("/work/Story review system".into())));
    assert_eq!(pick(" 3 ", &offered, &all), Some(Pick::New));
    assert_eq!(pick("4", &offered, &all), None);
    assert_eq!(pick("0", &offered, &all), None);
    assert_eq!(pick("New!", &offered, &all), Some(Pick::New));
    assert_eq!(pick("skip", &offered, &all), Some(Pick::Skip));
    assert_eq!(pick("No.", &offered, &all), Some(Pick::Skip));
    assert_eq!(pick("kdp publishing cli", &offered, &all), Some(Pick::Session("/work/KDP publishing CLI".into())), "any open session, offered or not");
    assert_eq!(pick("review", &offered, &all), Some(Pick::Session("/work/Story review system".into())), "a part of one name only");
    assert_eq!(pick("story", &offered, &all), None, "a part of two names is neither");
    assert_eq!(pick("KD", &offered, &all), None, "too short to name one");
}

#[test]
fn skip_leaves_the_request_and_new_starts_a_session() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "first");
    slack.post(&ts(11), OWNER, "second");
    desk.answers(Routing::Ask { keys: vec!["/work/Story 2".into()], name: "First thing".into(), why: "".into() });
    desk.answers(Routing::Ask { keys: vec!["/work/Story 2".into()], name: "Second thing".into(), why: "".into() });
    engine.tick(&desk, after(20));
    engine.tick(&desk, after(40));
    slack.answer(&ts(10), &ts(50), OWNER, "skip");
    slack.answer(&ts(11), &ts(51), OWNER, "new");
    engine.tick(&desk, after(70));

    let state = world.state();
    assert_eq!(state.channels["crane"].requests[0].stage, Stage::Dropped);
    assert_eq!(slack.replies_to(&ts(10)).last().unwrap(), "Left it; no session gets this.");
    assert!(slack.reacted(&ts(10)).is_empty());
    assert_eq!(desk.started.borrow()[0].1, "Second thing");
    assert_eq!(state.channels["crane"].requests[1].stage, Stage::Placed);
}

#[test]
fn the_owners_later_replies_follow_the_request_to_its_session_for_two_days() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "a softer ending");
    desk.answers(Routing::Session { key: "/work/Story 2".into(), name: "x".into(), why: "".into() });
    engine.tick(&desk, after(20));
    slack.answer(&ts(10), &ts(100), OWNER, "and keep the dog in it");
    slack.answer(&ts(10), &ts(101), OTHER, "+1");
    engine.tick(&desk, after(200));

    let sent = desk.sent.borrow().clone();
    assert_eq!(sent.len(), 2);
    assert!(sent[1].1.starts_with("The user's reply in the Slack thread of their request (https://"), "{}", sent[1].1);
    assert!(sent[1].1.contains("> and keep the dog in it"));
    assert!(!sent[1].1.contains("+1"), "another person's reply stays in Slack");
    assert_eq!(slack.reacted(&ts(100)), vec![SENT.to_string()]);

    slack.answer(&ts(10), &ts(200_000), OWNER, "too late");
    engine.tick(&desk, after(49 * 3600));
    assert_eq!(desk.sent.borrow().len(), 2, "past two days the thread is no longer read");
}

#[test]
fn a_routing_call_that_keeps_failing_asks_in_the_thread_instead() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2", "KDP publishing CLI"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "Fix the cover. It is too dark");
    for i in 1..=ROUTE_TRIES as i64 {
        engine.tick(&desk, after(20 * i));
    }
    assert_eq!(desk.route_calls.get(), ROUTE_TRIES);
    let asked = slack.replies_to(&ts(10));
    assert_eq!(asked.len(), 1);
    assert!(asked[0].starts_with("Which session is this for? twapp could not pick one itself.\n1. *Story 2*\n2. *KDP publishing CLI*\n3. A new session, *Fix the cover*"), "{}", asked[0]);
    assert_eq!(slack.reacted(&ts(10)), vec![SEEN.to_string()], ":eyes: once, not on every try");
}

#[test]
fn a_session_that_cannot_start_says_so_in_the_thread_and_new_tries_again() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&[]);
    *desk.fail_start.borrow_mut() = Some("Claude is configured but its command was not found on PATH".into());
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "a new thing");
    desk.answers(Routing::New { name: "New thing".into(), why: "".into() });
    engine.tick(&desk, after(20));
    assert!(slack.replies_to(&ts(10))[0].starts_with("twapp could not start a session for this: Claude is configured"), "{:?}", slack.replies_to(&ts(10)));
    slack.answer(&ts(10), &ts(30), OWNER, "new");
    engine.tick(&desk, after(40));
    assert_eq!(desk.started.borrow()[0].1, "New thing");
}

#[test]
fn a_failing_channel_backs_off_and_one_that_hangs_waits_half_an_hour() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    *slack.fail_history.borrow_mut() = Some(CallError::Failed("slck messages history exited with 1: missing_scope".into()));
    engine.tick(&desk, after(20));
    let channel = world.state().channels["crane"].clone();
    assert_eq!((channel.failures, channel.error.as_deref()), (1, Some("slck messages history exited with 1: missing_scope")));
    engine.tick(&desk, after(40));
    assert_eq!(slack.history_calls.get(), 1, "no call before the wait is over");
    engine.tick(&desk, after(90));
    assert_eq!(slack.history_calls.get(), 2);
    assert_eq!(world.state().channels["crane"].failures, 0, "a call that works clears it");

    *slack.fail_history.borrow_mut() = Some(CallError::Hung("slck messages history did not answer within 30s".into()));
    engine.tick(&desk, after(110));
    engine.tick(&desk, after(110 + 29 * 60));
    assert_eq!(slack.history_calls.get(), 3, "no call for half an hour after one hung");
}

#[test]
fn a_route_without_a_requests_channel_is_not_read_and_a_new_channel_starts_from_now() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2"]);
    let mut engine = Requests::new(vec![SlackRoute { requests: None, ..route() }], &slack, world.dir.join("state/requests.json"));
    engine.tick(&desk, noon());
    engine.tick(&desk, after(20));
    assert_eq!(slack.history_calls.get(), 0);

    let mut engine = world.engine(&slack);
    engine.tick(&desk, after(40));
    engine.tick(&desk, after(60));
    assert_eq!(slack.history_calls.get(), 1);
    let mut moved = route();
    moved.requests.as_mut().unwrap().channel = "C0REQ00002".into();
    engine.routes = vec![moved];
    engine.tick(&desk, after(80));
    assert_eq!(slack.history_calls.get(), 1, "a changed channel is followed from now, like a new one");
    assert_eq!(world.state().channels["crane"].channel, "C0REQ00002");
}

#[test]
fn the_request_message_tells_the_session_whose_words_these_are() {
    let mut request = Request::new(&Reply { ts: ts(1), user: OWNER.into(), text: "line one".into() }, noon());
    request.link = Some("https://x.slack.com/p1".into());
    request.why = Some("KDP publishes the books.".into());
    let r = route();
    let message = request_message(&r, r.requests.as_ref().unwrap(), &request);
    assert!(message.starts_with("A request the user wrote in Slack (Crane #work-requests, https://x.slack.com/p1), sent to this session by twapp, because KDP publishes the books:"), "{}", message);
    assert!(message.contains("act on it as if they had typed it here"));
    assert!(message.contains("twapp decision"));
}

#[test]
fn the_status_lists_each_channel_and_where_its_requests_went() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2"]);
    let routes = vec![route(), SlackRoute { name: "home".into(), requests: None, ..route() }];
    assert!(describe(&routes, &State::default(), noon()).contains("crane: Crane #work-requests, requests from U0OWNER001 only\n  not read yet"));
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "a softer ending\nfor story 2");
    slack.post(&ts(11), OWNER, "something else");
    desk.answers(Routing::Session { key: "/work/Story 2".into(), name: "x".into(), why: "".into() });
    engine.tick(&desk, after(20));
    let shown = describe(&routes, &world.state(), after(30));
    assert!(shown.contains("  a softer ending for story 2: sent to Story 2\n"), "{}", shown);
    assert!(shown.contains("something else: being routed\n"), "{}", shown);
    assert!(!shown.contains("home"), "a route without a channel is not listed");
    assert!(describe(&[SlackRoute { requests: None, ..route() }], &State::default(), noon()).starts_with("No route has a requests channel."));
}

#[test]
fn what_the_owner_writes_after_answering_a_question_follows_the_request() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2", "KDP publishing CLI"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "the cover");
    desk.answers(Routing::Ask { keys: vec!["/work/Story 2".into(), "/work/KDP publishing CLI".into()], name: "Cover".into(), why: "".into() });
    engine.tick(&desk, after(20));
    slack.answer(&ts(10), &ts(30), OWNER, "2");
    slack.answer(&ts(10), &ts(31), OWNER, "and it is for the paperback");
    engine.tick(&desk, after(40));

    let sent = desk.sent.borrow();
    assert_eq!(sent.len(), 1, "both in one message");
    assert_eq!(sent[0].0, "/work/KDP publishing CLI");
    let request_at = sent[0].1.find("> the cover").unwrap();
    let later_at = sent[0].1.find("> and it is for the paperback").expect("the reply after the answer goes too");
    assert!(request_at < later_at, "the request first: {}", sent[0].1);
    assert_eq!(slack.reacted(&ts(31)), vec![SENT.to_string()]);
}

#[test]
fn a_request_whose_calls_fail_waits_alone_and_one_whose_post_is_gone_is_given_up() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "deleted before it was routed");
    slack.post(&ts(11), OWNER, "a rate limit on its thread");
    slack.post(&ts(12), OWNER, "fine");
    slack.fail_reply.borrow_mut().insert(ts(10), "slck messages react exited with 1: message_not_found".into());
    slack.fail_reply.borrow_mut().insert(ts(11), "slck messages send exited with 1: ratelimited".into());
    for _ in 0..3 {
        desk.answers(Routing::Session { key: "/work/Story 2".into(), name: "x".into(), why: "".into() });
    }
    engine.tick(&desk, after(20));
    engine.tick(&desk, after(40));
    engine.tick(&desk, after(60));

    let state = world.state();
    let requests = &state.channels["crane"].requests;
    assert_eq!(requests[0].stage, Stage::Dropped, "its post is gone");
    assert_eq!(desk.route_calls.get(), 2, "a gone post is not routed");
    assert_eq!(requests[1].stage, Stage::Placed, "where it goes is recorded before the thread is told");
    assert_eq!(requests[1].failures, 1);
    assert!(requests[1].retry_at.is_some(), "it waits before its next try");
    assert_eq!(requests[1].confirm.as_deref(), Some("This goes to *Story 2*."), "the thread is still to be told");
    assert_eq!(requests[2].stage, Stage::Placed, "the request behind them goes on");
    assert_eq!(state.channels["crane"].failures, 0, "the channel itself is fine");
    assert!(world.log().contains("gave up on the request at"), "{}", world.log());
    let sent: Vec<String> = desk.sent.borrow().iter().map(|(_, t)| t.clone()).collect();
    assert!(sent.iter().any(|t| t.contains("> a rate limit on its thread")), "its session has it although its thread cannot be told");

    for i in 0..6 {
        engine.tick(&desk, after(3600 * (i + 1)));
    }
    let request = world.state().channels["crane"].requests[1].clone();
    assert_eq!((request.stage, request.unfollowed, request.confirm), (Stage::Placed, true, None), "after five failures its thread is left, not the request");
    assert!(world.log().contains("stopped following the thread of"), "{}", world.log());
}

#[test]
fn a_reply_that_cannot_be_posted_keeps_the_owners_answer() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2", "KDP publishing CLI"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "the cover");
    desk.answers(Routing::Ask { keys: vec!["/work/Story 2".into(), "/work/KDP publishing CLI".into()], name: "Cover".into(), why: "".into() });
    engine.tick(&desk, after(20));
    slack.answer(&ts(10), &ts(30), OWNER, "2");
    slack.fail_reply.borrow_mut().insert(ts(10), "slck messages send exited with 1: ratelimited".into());
    engine.tick(&desk, after(40));
    assert_eq!(desk.sent.borrow()[0].0, "/work/KDP publishing CLI", "the answer is applied although the thread could not be told");
    slack.fail_reply.borrow_mut().clear();
    engine.tick(&desk, after(400));
    assert_eq!(slack.replies_to(&ts(10)).last().unwrap(), "This goes to *KDP publishing CLI*.", "and the thread is told once it can be");
    assert_eq!(desk.sent.borrow().len(), 1);
}

#[test]
fn a_later_reply_that_was_deleted_drops_only_its_own_mark() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "one");
    desk.answers(Routing::Session { key: "/work/Story 2".into(), name: "x".into(), why: "".into() });
    engine.tick(&desk, after(20));
    slack.answer(&ts(10), &ts(100), OWNER, "deleted soon");
    slack.fail_reply.borrow_mut().insert(ts(100), "slck messages react exited with 1: message_not_found".into());
    engine.tick(&desk, after(200));
    let request = world.state().channels["crane"].requests[0].clone();
    assert_eq!(desk.sent.borrow().len(), 2);
    assert!(request.unmarked.is_empty() && !request.unfollowed && request.failures == 0, "{:?}", request);
    slack.answer(&ts(10), &ts(300), OWNER, "still followed");
    engine.tick(&desk, after(400));
    assert_eq!(desk.sent.borrow().len(), 3);
}

#[test]
fn a_reaction_already_there_counts_and_one_that_failed_is_added_later() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "one");
    *slack.fail_react.borrow_mut() = Some(CallError::Failed("slck messages react exited with 1: already_reacted".into()));
    desk.answers(Routing::Session { key: "/work/Story 2".into(), name: "x".into(), why: "".into() });
    engine.tick(&desk, after(20));
    assert_eq!(desk.sent.borrow().len(), 1, "already_reacted stops nothing");

    slack.post(&ts(30), OWNER, "two");
    desk.answers(Routing::Session { key: "/work/Story 2".into(), name: "x".into(), why: "".into() });
    engine.tick(&desk, after(40));
    // The check on "two" fails once.
    slack.answer(&ts(30), &ts(50), OWNER, "more");
    *slack.fail_react.borrow_mut() = Some(CallError::Failed("slck messages react exited with 1: ratelimited".into()));
    engine.tick(&desk, after(200));
    assert_eq!(desk.sent.borrow().len(), 3, "the reply was sent once");
    assert!(slack.reacted(&ts(50)).is_empty());
    engine.tick(&desk, after(400));
    assert_eq!(slack.reacted(&ts(50)), vec![SENT.to_string()], "added on a later pass");
    assert_eq!(desk.sent.borrow().len(), 3, "and the reply not sent again");
}

#[test]
fn a_message_the_session_could_not_take_is_kept_for_the_next_pass() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2"]);
    desk.fail_send.set(true);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "one");
    desk.answers(Routing::Session { key: "/work/Story 2".into(), name: "x".into(), why: "".into() });
    engine.tick(&desk, after(20));
    assert!(desk.sent.borrow().is_empty());
    assert_eq!(world.state().channels["crane"].requests[0].owed.len(), 1);
    assert_eq!(slack.reacted(&ts(10)), vec![SEEN.to_string()], "no check before it has it");
    desk.fail_send.set(false);
    engine.tick(&desk, after(40));
    assert_eq!(desk.sent.borrow().len(), 1);
    assert_eq!(slack.reacted(&ts(10)), vec![SENT.to_string()]);
}

#[test]
fn a_window_that_stopped_while_starting_a_session_asks_instead_of_starting_another() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&[]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    let mut request = Request::new(&Reply { ts: ts(10), user: OWNER.into(), text: "a new thing".into() }, noon());
    request.stage = Stage::Starting;
    let mut state = world.state();
    state.channels.get_mut("crane").unwrap().requests.push(request);
    save_state(&world.dir.join("state/requests.json"), &state).unwrap();
    engine.tick(&desk, after(20));

    assert!(desk.started.borrow().is_empty());
    assert!(slack.replies_to(&ts(10))[0].starts_with("twapp stopped while it started a session for this."));
    assert_eq!(world.state().channels["crane"].requests[0].stage, Stage::Asking);
}

#[test]
fn a_new_sessions_start_is_saved_before_it_starts() {
    let world = World::new();
    let slack = FakeChannel::default();
    let path = world.dir.join("state/requests.json");
    struct Peek<'a>(FakeDesk, &'a Path, RefCell<Option<Stage>>);
    impl Desk for Peek<'_> {
        fn candidates(&self, r: &SlackRoute) -> Vec<Candidate> { self.0.candidates(r) }
        fn route(&self, r: &SlackRoute, q: &str, c: &[Candidate]) -> Result<Routing, String> { self.0.route(r, q, c) }
        fn start(&self, r: &SlackRoute, n: &str, b: &str) -> Result<(String, String), String> {
            *self.2.borrow_mut() = Some(read_state(self.1).unwrap().channels["crane"].requests[0].stage);
            self.0.start(r, n, b)
        }
        fn name(&self, s: &str) -> Option<String> { self.0.name(s) }
        fn runs(&self, s: &str) -> bool { self.0.runs(s) }
        fn wake(&self, s: &str) -> Result<(), String> { self.0.wake(s) }
        fn ready(&self, s: &str) -> bool { self.0.ready(s) }
        fn send(&self, s: &str, t: &str) -> Result<(), String> { self.0.send(s, t) }
    }
    let desk = Peek(FakeDesk::with(&[]), &path, RefCell::new(None));
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "a new thing");
    desk.0.answers(Routing::New { name: "New thing".into(), why: "".into() });
    engine.tick(&desk, after(20));
    assert_eq!(*desk.2.borrow(), Some(Stage::Starting));
    assert_eq!(world.state().channels["crane"].requests[0].stage, Stage::Placed);
}

#[test]
fn a_state_file_that_does_not_parse_is_moved_aside_and_logged() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&[]);
    std::fs::create_dir_all(world.dir.join("state")).unwrap();
    std::fs::write(world.dir.join("state/requests.json"), "{ not json").unwrap();
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    let aside: Vec<_> = std::fs::read_dir(world.dir.join("state")).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with("requests.json.bad-")).collect();
    assert_eq!(aside.len(), 1);
    assert!(world.log().contains("does not parse"), "{}", world.log());
    assert!(world.state().channels["crane"].cursor.is_some(), "followed from now");
}

#[test]
fn the_status_says_why_a_requests_value_reads_no_channel() {
    let wrong = SlackRoute { requests: None, invalid_requests: Some("work-requests".into()), ..route() };
    let shown = describe(&[wrong], &State::default(), noon());
    assert_eq!(shown, "crane: requests: work-requests is not a channel id (one that starts with C or G), so no channel is read\n");
}

#[test]
fn a_skip_whose_thread_is_gone_is_given_up_once() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2", "KDP publishing CLI"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "the cover");
    desk.answers(Routing::Ask { keys: vec!["/work/Story 2".into()], name: "Cover".into(), why: "".into() });
    engine.tick(&desk, after(20));
    slack.answer(&ts(10), &ts(30), OWNER, "skip");
    slack.fail_reply.borrow_mut().insert(ts(10), "slck messages send exited with 1: thread_not_found".into());
    engine.tick(&desk, after(40));
    let request = world.state().channels["crane"].requests[0].clone();
    assert_eq!((request.stage, request.confirm), (Stage::Dropped, None));
    let calls = slack.calls.get();
    engine.tick(&desk, after(60));
    engine.tick(&desk, after(3600));
    assert_eq!(slack.calls.get(), calls, "no Slack call for it after giving up");
}

#[test]
fn after_a_call_hangs_the_session_still_gets_its_message_and_slack_is_left_alone() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "one");
    slack.hang_reply.set(true);
    desk.answers(Routing::Session { key: "/work/Story 2".into(), name: "x".into(), why: "".into() });
    let before = slack.calls.get();
    engine.tick(&desk, after(20));
    assert_eq!(desk.sent.borrow().len(), 1, "sent although the thread could not be told");
    // The :eyes: reaction, then the reply that hung; no ✅ after it.
    assert_eq!(slack.calls.get() - before, 2);
    let state = world.state();
    assert!(state.channels["crane"].retry_at.is_some(), "the channel waits");
    assert_eq!(state.channels["crane"].requests[0].unmarked, vec![ts(10)], "the ✅ waits too");
}

#[test]
fn a_hang_after_an_ordinary_failure_still_backs_the_channel_off() {
    let world = World::new();
    let slack = FakeChannel::default();
    let desk = FakeDesk::with(&["Story 2"]);
    let mut engine = world.engine(&slack);
    engine.tick(&desk, noon());
    slack.post(&ts(10), OWNER, "one");
    engine.tick(&desk, after(1));
    slack.fail_reply.borrow_mut().insert(ts(10), "slck messages send exited with 1: ratelimited".into());
    slack.hang_react.set(true);
    desk.answers(Routing::Session { key: "/work/Story 2".into(), name: "x".into(), why: "".into() });
    engine.tick(&desk, after(20));
    let state = world.state();
    let channel = &state.channels["crane"];
    let retry = at(channel.retry_at.as_deref()).expect("the channel backs off");
    assert!(retry - after(20) >= chrono::Duration::minutes(30), "for half an hour: {:?}", channel.retry_at);
    assert_eq!(desk.sent.borrow().len(), 1);
}
