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
        self.replies.borrow_mut().push((ts.to_string(), text.to_string()));
        Ok(())
    }
    fn react(&self, _: &Target, ts: &str, name: &str) -> Result<(), CallError> {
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
    fn send(&self, session: &str, text: &str) {
        self.sent.borrow_mut().push((session.to_string(), text.to_string()));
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
        read_state(&self.dir.join("state/requests.json"))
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
