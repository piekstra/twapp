use super::*;
use std::cell::{Cell, RefCell};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/slck").join(name)).unwrap()
}

const OWNER: &str = "U0OWNER001";

fn decision(options: &[&str]) -> Ask {
    Ask {
        id: "d1".into(),
        kind: AskKind::Decision,
        title: "Which font?".into(),
        context: None,
        options: options.iter().map(|o| o.to_string()).collect(),
        command: None,
        after: None,
        reference: None,
        status: AskStatus::Open,
        created_at: chrono::Utc::now().to_rfc3339(),
        updated_at: None,
        closed_at: None,
        answer: None,
        closed_by: None,
        source: None,
    }
}

#[test]
fn reads_what_slck_prints() {
    assert_eq!(
        parse_sent(&fixture("sent.txt")),
        Some(Posted {
            ts: "1790000000.123456".into(),
            permalink: Some("https://example.slack.com/archives/C0TEST0001/p1790000000123456".into())
        })
    );
    assert_eq!(parse_sent("Message updated\n"), None);
    let thread = parse_thread(&fixture("thread.txt"));
    assert_eq!(thread.len(), 4);
    assert_eq!(thread[1], Reply { ts: "1790000060.000100".into(), user: "U0OTHER001".into(), text: "1".into() });
    assert_eq!(thread[2].text, "2. ¦ with a pipe");
    assert_eq!(thread[3], Reply { ts: "1790000180.000300".into(), user: OWNER.into(), text: String::new() });
    assert_eq!(
        parse_reactions(&fixture("reactions.txt")),
        vec![("eyes".to_string(), "U0OTHER001".to_string()), ("white_check_mark".to_string(), OWNER.to_string())]
    );
    assert!(parse_reactions("No reactions on message 1 in C1\n").is_empty());
}

#[test]
fn a_reply_picks_an_option_by_number_or_by_its_words() {
    let ask = decision(&["Small", "Large"]);
    assert_eq!(pick(&ask, "2"), "Large");
    assert_eq!(pick(&ask, " 1. "), "Small");
    assert_eq!(pick(&ask, "large"), "Large");
    assert_eq!(pick(&ask, "3"), "3");
    assert_eq!(pick(&ask, "Neither, use &lt;tiny&gt;"), "Neither, use <tiny>");
    assert_eq!(pick(&decision(&[]), "1"), "1");
}

#[test]
fn an_action_is_done_by_saying_so() {
    for yes in ["done", "Done.", "DONE!", ":white_check_mark:", "✅"] {
        assert!(says_done(yes), "{}", yes);
    }
    for no in ["not done", "later", "done?", ""] {
        assert!(!says_done(no), "{}", no);
    }
}

#[test]
fn the_message_names_the_session_and_cannot_mention_anyone_else() {
    let mut ask = decision(&["Small", "<!channel> Large"]);
    ask.context = Some("Fonts & sizes".into());
    let text = open_text(&ask, "clock <work>", OWNER);
    assert!(text.starts_with(":question: *Decision* · clock &lt;work&gt;\n*Which font?*\nFonts &amp; sizes\n"), "{}", text);
    assert!(text.contains("\n*1.* Small\n*2.* &lt;!channel&gt; Large"));
    assert!(text.ends_with(&format!("<@{}> reply in this thread to answer, with a number to pick that option; your first reply is the answer.", OWNER)));
    let mut action = decision(&[]);
    action.kind = AskKind::Action;
    action.command = Some("twapp install-gui ```x```".into());
    let text = open_text(&action, "s", OWNER);
    assert!(text.contains("\n```twapp install-gui '''x'''```"), "{}", text);
    assert!(text.ends_with("react with :white_check_mark: or reply \"done\" once it is done."));
}

#[test]
fn a_closed_message_says_how_and_where_it_ended() {
    let mut ask = decision(&[]);
    ask.close(AskStatus::Done, Some("Large"), "user");
    assert_eq!(closed_text(Some(&ask), AskKind::Decision, "s"), ":white_check_mark: *Decision* · s\n*Which font?*\nAnswered in twapp: Large");
    ask.close(AskStatus::Dropped, Some("not needed"), "agent");
    assert_eq!(closed_text(Some(&ask), AskKind::Decision, "s"), ":heavy_minus_sign: *Decision* · s\n*Which font?*\nDropped in the session. not needed");
    assert_eq!(closed_text(None, AskKind::Action, "s"), ":heavy_minus_sign: The session s removed this action.");
}

// --- The engine, against a fake Slack and window -------------------------------

#[derive(Default)]
struct FakeSlack {
    calls: RefCell<Vec<String>>,
    posted: Cell<u32>,
    texts: RefCell<HashMap<String, String>>,
    replies: RefCell<Vec<Reply>>,
    reactions: RefCell<Vec<(String, String)>>,
    fail: RefCell<Option<CallError>>,
}

impl FakeSlack {
    fn call(&self, what: String) -> Result<(), CallError> {
        self.calls.borrow_mut().push(what);
        match self.fail.borrow().clone() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
    fn text(&self, ts: &str) -> String {
        self.texts.borrow().get(ts).cloned().unwrap_or_default()
    }
}

impl Slack for &FakeSlack {
    fn post(&self, to: &Target, text: &str) -> Result<Posted, CallError> {
        self.call(format!("post {}", to.channel))?;
        self.posted.set(self.posted.get() + 1);
        let ts = format!("1790000000.{:06}", self.posted.get());
        self.texts.borrow_mut().insert(ts.clone(), text.to_string());
        Ok(Posted { permalink: Some(format!("https://example.slack.com/p{}", ts.replace('.', ""))), ts })
    }
    fn update(&self, to: &Target, ts: &str, text: &str) -> Result<(), CallError> {
        self.call(format!("update {} {}", to.channel, ts))?;
        self.texts.borrow_mut().insert(ts.to_string(), text.to_string());
        Ok(())
    }
    fn reply(&self, to: &Target, ts: &str, text: &str) -> Result<(), CallError> {
        self.call(format!("reply {} {} {}", to.channel, ts, text))
    }
    fn replies(&self, to: &Target, ts: &str, _since: Option<&str>) -> Result<Vec<Reply>, CallError> {
        self.call(format!("replies {} {}", to.channel, ts))?;
        Ok(self.replies.borrow().clone())
    }
    fn reactions(&self, to: &Target, ts: &str) -> Result<Vec<(String, String)>, CallError> {
        self.call(format!("reactions {} {}", to.channel, ts))?;
        Ok(self.reactions.borrow().clone())
    }
    fn permalink(&self, to: &Target, ts: &str) -> Result<String, CallError> {
        self.call(format!("permalink {} {}", to.channel, ts))?;
        Ok(format!("https://example.slack.com/p{}", ts.replace('.', "")))
    }
}

struct FakeHost {
    sessions: Vec<String>,
    effort: RefCell<Option<String>>,
    waits: Cell<bool>,
    sent: RefCell<Vec<(String, String)>>,
    shown: RefCell<HashMap<String, String>>,
}

impl Host for FakeHost {
    fn sessions(&self) -> Vec<String> {
        self.sessions.clone()
    }
    fn name(&self, _session: &str) -> String {
        "clock work".into()
    }
    fn effort(&self, _session: &str) -> Option<String> {
        self.effort.borrow().clone()
    }
    fn waits_for_input(&self, _session: &str) -> bool {
        self.waits.get()
    }
    fn send(&self, session: &str, text: &str) {
        self.sent.borrow_mut().push((session.to_string(), text.to_string()));
    }
    fn changed(&self) {}
    fn show_routes(&self, routes: HashMap<String, String>) {
        *self.shown.borrow_mut() = routes;
    }
}

struct World {
    dir: PathBuf,
    session: String,
    host: FakeHost,
}

impl World {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("twapp-slack-{}", uuid::Uuid::new_v4()));
        let session = dir.join("session");
        std::fs::create_dir_all(&session).unwrap();
        let session = session.to_string_lossy().to_string();
        let host = FakeHost {
            sessions: vec![session.clone()],
            effort: RefCell::new(Some("Clock work".into())),
            waits: Cell::new(false),
            sent: RefCell::default(),
            shown: RefCell::default(),
        };
        Self { dir, session, host }
    }
    fn engine<'a>(&self, slack: &'a FakeSlack) -> Engine<&'a FakeSlack> {
        Engine::new(vec![route("studio", "C0TEST0001", OWNER)], slack, self.dir.join("state/slack-asks.json"))
    }
    fn state(&self) -> State {
        load_state(&self.dir.join("state/slack-asks.json"))
    }
    fn add(&self, kind: AskKind, title: &str, options: &[&str]) -> Ask {
        let fields = asks::Fields { options: options.iter().map(|o| o.to_string()).collect(), ..Default::default() };
        asks::add(Path::new(&self.session), kind, title, fields).unwrap().0
    }
    fn ask(&self, id: &str) -> Ask {
        asks::load(Path::new(&self.session)).into_iter().find(|a| a.id == id).unwrap()
    }
}

fn route(name: &str, channel: &str, owner: &str) -> SlackRoute {
    SlackRoute {
        name: name.into(),
        workspace: format!("{} space", name),
        profile: name.into(),
        channel: channel.into(),
        channel_name: Some("decisions".into()),
        owner: owner.into(),
        default: false,
        efforts: vec!["Clock*".into()],
        repos: vec![],
        directories: vec![],
        names: vec![],
    }
}

fn earlier() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now() - chrono::Duration::minutes(1)
}

#[test]
fn posts_each_decision_and_action_raised_since_posting_started_once() {
    let world = World::new();
    let before = world.add(AskKind::Decision, "Raised before posting started?", &[]);
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(slack.posted.get(), 0, "an item raised before posting started is not posted");

    let state = world.state();
    let decision = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    let action = world.add(AskKind::Action, "Approve the build", &[]);
    world.add(AskKind::Followup, "Tidy the fonts", &[]);
    assert!(state.routes.contains_key("studio"));
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    let posts = world.state().posts;
    assert_eq!(posts.iter().map(|p| p.ask.as_str()).collect::<Vec<_>>(), vec![decision.id.as_str(), action.id.as_str()]);
    assert!(!posts.iter().any(|p| p.ask == before.id));
    assert!(slack.text(&posts[0].ts).contains("*1.* Small\n*2.* Large"));
}

#[test]
fn the_owners_reply_is_recorded_acknowledged_and_sent_to_the_session_once_it_waits() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, chrono::Utc::now());
    let ts = world.state().posts[0].ts.clone();

    *slack.replies.borrow_mut() = vec![
        Reply { ts: ts.clone(), user: "U0BOT00001".into(), text: "the question".into() },
        Reply { ts: "1790000100.000001".into(), user: "U0OTHER001".into(), text: "1".into() },
        Reply { ts: "1790000200.000001".into(), user: OWNER.into(), text: "2".into() },
        Reply { ts: "1790000300.000001".into(), user: OWNER.into(), text: "1".into() },
    ];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());

    let answered = world.ask(&ask.id);
    assert_eq!((answered.status, answered.answer.as_deref(), answered.closed_by.as_deref()), (AskStatus::Done, Some("Large"), Some("slack")));
    assert_eq!(answered.source.as_deref(), Some("slack:U0OWNER001 https://example.slack.com/p1790000200000001"));
    assert!(slack.calls.borrow().contains(&format!("reply C0TEST0001 {} Recorded for clock work.", ts)));
    assert!(slack.text(&ts).ends_with("Answered in Slack: Large"), "{}", slack.text(&ts));
    assert!(world.host.sent.borrow().is_empty(), "nothing is sent while the session works");

    world.host.waits.set(true);
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    let sent = world.host.sent.borrow().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].1,
        "Decision on: Which font?\nMy answer: Large\n\n(From slack:U0OWNER001 https://example.slack.com/p1790000200000001; recorded with `twapp decision`; carry on with it.)"
    );
    let post = &world.state().posts[0];
    assert!(post.finished());

    let calls = slack.calls.borrow().len();
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(slack.calls.borrow().len(), calls, "a finished post is not read again");
}

#[test]
fn an_action_is_done_by_the_owners_check_mark_only() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Action, "Approve the build", &[]);
    engine.tick(&world.host, chrono::Utc::now());

    *slack.reactions.borrow_mut() = vec![("white_check_mark".into(), "U0OTHER001".into())];
    *slack.replies.borrow_mut() = vec![Reply { ts: "1790000100.000001".into(), user: OWNER.into(), text: "on it".into() }];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.ask(&ask.id).is_open(), "another person's check mark and a reply that is not done leave it open");

    slack.replies.borrow_mut().clear();
    *slack.reactions.borrow_mut() = vec![("heavy_check_mark".into(), OWNER.into())];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    let done = world.ask(&ask.id);
    assert_eq!((done.status, done.closed_by.as_deref()), (AskStatus::Done, Some("slack")));
    assert_eq!(done.source.as_deref(), Some("slack:U0OWNER001 https://example.slack.com/p1790000000000001"));
}

#[test]
fn the_message_follows_an_item_answered_changed_or_removed_elsewhere() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let first = world.add(AskKind::Decision, "Which font?", &["Small"]);
    let second = world.add(AskKind::Decision, "Which colour?", &[]);
    engine.tick(&world.host, chrono::Utc::now());
    let posts = world.state().posts;

    world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    asks::update(Path::new(&world.session), &second.id, |a| {
        a.close(AskStatus::Done, Some("Red"), "user");
        Ok(())
    })
    .unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(slack.text(&posts[0].ts).contains("*2.* Large"), "a changed item's message is updated");
    assert!(slack.text(&posts[1].ts).ends_with("Answered in twapp: Red"));
    assert!(world.state().posts[1].finished());
    assert!(!slack.calls.borrow().iter().any(|c| c.starts_with("reply")), "an answer given elsewhere is not acknowledged in the thread");

    asks::remove(Path::new(&world.session), &first.id).unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(slack.text(&posts[0].ts), ":heavy_minus_sign: The session clock work removed this decision.");
}

#[test]
fn a_hung_call_stops_every_call_until_resumed() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    world.add(AskKind::Decision, "Which font?", &[]);
    *slack.fail.borrow_mut() = Some(CallError::Hung("slck messages send did not answer".into()));
    engine.tick(&world.host, chrono::Utc::now());
    let error = world.state().routes["studio"].error.clone().unwrap();
    assert!(error.stopped);

    *slack.fail.borrow_mut() = None;
    let calls = slack.calls.borrow().len();
    engine.retry_at.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(slack.calls.borrow().len(), calls, "no call while stopped");

    // What `twapp slack resume` does.
    let mut state = world.state();
    state.routes.get_mut("studio").unwrap().error = None;
    save_state(&engine.state_path, &state);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.state().posts.len(), 1);
}

#[test]
fn three_failures_in_a_row_stop_calls() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    world.add(AskKind::Decision, "Which font?", &[]);
    *slack.fail.borrow_mut() = Some(CallError::Failed("exited with 1".into()));
    for count in 1..=3 {
        engine.retry_at.clear();
        engine.tick(&world.host, chrono::Utc::now());
        let error = world.state().routes["studio"].error.clone().unwrap();
        assert_eq!((error.count, error.stopped), (count, count == 3));
    }
}

#[test]
fn new_settings_start_calls_again_from_then() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let mut state = world.state();
    state.routes.get_mut("studio").unwrap().error = Some(CallFailure { at: "2026-12-11T12:00:00Z".into(), message: "hung".into(), count: 1, stopped: true });
    save_state(&engine.state_path, &state);
    world.add(AskKind::Decision, "Raised before the change?", &[]);
    engine.routes[0].channel = "C0TEST0002".into();
    engine.tick(&world.host, chrono::Utc::now());
    let raised = world.add(AskKind::Decision, "Which font?", &[]);
    engine.tick(&world.host, chrono::Utc::now());
    let state = world.state();
    assert!(state.routes["studio"].error.is_none());
    assert_eq!(state.posts.iter().map(|p| (p.ask.as_str(), p.channel.as_str())).collect::<Vec<_>>(), vec![(raised.id.as_str(), "C0TEST0002")]);
}

#[test]
fn a_session_without_a_route_posts_nothing_and_is_shown_none() {
    let world = World::new();
    *world.host.effort.borrow_mut() = Some("Other work".into());
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    world.add(AskKind::Decision, "Which font?", &[]);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(slack.posted.get(), 0);
    assert_eq!(world.host.shown.borrow().get(&world.session).map(String::as_str), Some("none"));

    let mut personal = route("personal", "C0TEST0009", "U0PERSON01");
    personal.efforts.clear();
    personal.default = true;
    engine.routes.push(personal);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.host.shown.borrow().get(&world.session).map(String::as_str), Some("personal space #decisions"));
    assert_eq!(slack.posted.get(), 0, "an item raised before its route appeared is not posted");
}

#[test]
fn an_answer_counts_only_from_the_owner_of_the_route_it_was_posted_on() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    let mut personal = route("personal", "C0TEST0009", "U0PERSON01");
    personal.efforts.clear();
    personal.default = true;
    engine.routes.push(personal);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &[]);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.state().posts[0].route, "studio");
    assert!(slack.calls.borrow().contains(&"post C0TEST0001".to_string()));

    *slack.replies.borrow_mut() = vec![Reply { ts: "1790000100.000001".into(), user: "U0PERSON01".into(), text: "yes".into() }];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.ask(&ask.id).is_open(), "the owner of another route does not answer it");

    // A post whose route changed is no longer read.
    engine.routes[0].owner = "U0PERSON01".into();
    engine.polled.clear();
    let calls = slack.calls.borrow().len();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(!slack.calls.borrow()[calls..].iter().any(|c| c.starts_with("replies")));
    assert!(world.ask(&ask.id).is_open());
}

#[test]
fn a_hung_route_leaves_the_others_running() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    let mut personal = route("personal", "C0TEST0009", "U0PERSON01");
    personal.efforts.clear();
    personal.default = true;
    engine.routes.push(personal);
    engine.tick(&world.host, earlier());
    world.add(AskKind::Decision, "Which font?", &[]);
    *slack.fail.borrow_mut() = Some(CallError::Hung("slck messages send did not answer".into()));
    engine.tick(&world.host, chrono::Utc::now());
    let state = world.state();
    assert!(state.routes["studio"].error.as_ref().is_some_and(|e| e.stopped));
    assert!(state.routes["personal"].error.is_none());
}

#[test]
fn routes_match_by_effort_name_directory_or_repository_then_default() {
    let mut studio = route("studio", "C1", "U1");
    studio.efforts = vec!["Brand*".into()];
    studio.names = vec!["*pixel*".into()];
    studio.directories = vec!["/work/studio*".into()];
    studio.repos = vec!["owner/app".into(), "tool-cli".into()];
    let mut personal = route("personal", "C2", "U2");
    personal.efforts.clear();
    let facts = |dir: &'static str, name: &'static str, effort: Option<&'static str>, repos: &'static [String]| SessionFacts { dir, name, effort, repos };
    let none: &[String] = &[];
    let routes = vec![studio.clone(), personal.clone()];
    let name_of = |f: &SessionFacts| route_for(&routes, f).map(|r| r.name.clone());
    assert_eq!(name_of(&facts("/x", "y", Some("brand launch"), none)), Some("studio".into()));
    assert_eq!(name_of(&facts("/x", "Pixel art", None, none)), Some("studio".into()));
    assert_eq!(name_of(&facts("/work/studio-site", "y", None, none)), Some("studio".into()));
    let repos: &'static [String] = Box::leak(Box::new(["other/tool-cli".to_string()]));
    assert_eq!(name_of(&facts("/x", "y", None, repos)), Some("studio".into()));
    let repos: &'static [String] = Box::leak(Box::new(["other/app".to_string()]));
    assert_eq!(name_of(&facts("/x", "y", None, repos)), None, "a pattern with an owner matches that owner only");
    personal.default = true;
    let routes = vec![studio, personal];
    assert_eq!(route_for(&routes, &facts("/x", "y", None, none)).map(|r| r.name.as_str()), Some("personal"));
}

#[test]
fn wildcards_match_any_run_and_ignore_case() {
    assert!(wildcard("*pixoo*", "The Pixoo panel"));
    assert!(wildcard("a*c", "abbbc"));
    assert!(wildcard("*", ""));
    assert!(!wildcard("a*c", "abd"));
    assert!(!wildcard("abc", "abcd"));
}

#[test]
fn reads_the_repositories_in_a_session_directory_and_its_worktrees() {
    let dir = std::env::temp_dir().join(format!("twapp-slack-repos-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join(".git/config"), "[core]\n\turl = nope\n[remote \"origin\"]\n\turl = git@github.com:owner/app.git\n[remote \"fork\"]\n\turl = https://github.com/someone/app\n").unwrap();
    std::fs::create_dir_all(dir.join(".git/worktrees/wt")).unwrap();
    std::fs::write(dir.join(".git/worktrees/wt/commondir"), "../..\n").unwrap();
    std::fs::create_dir_all(dir.join("wt")).unwrap();
    std::fs::write(dir.join("wt/.git"), format!("gitdir: {}\n", dir.join(".git/worktrees/wt").display())).unwrap();
    std::fs::create_dir_all(dir.join("other/.git")).unwrap();
    std::fs::write(dir.join("other/.git/config"), "[remote \"origin\"]\n\turl = ssh://git@example.com/team/tool-cli/\n").unwrap();
    let mut repos = repos_of(&dir);
    repos.sort();
    assert_eq!(repos, vec!["owner/app", "someone/app", "team/tool-cli"]);
    assert_eq!(repos_of(&dir.join("wt")), vec!["owner/app", "someone/app"]);
}

#[test]
fn ts_order_keeps_the_microseconds() {
    assert!(newer("1790000000.000002", "1790000000.000001"));
    assert!(!newer("1790000000.000001", "1790000000.000001"));
    assert!(newer("1790000001.000000", "1790000000.999999"));
}

/// One real round trip through slck, to check that what it prints still
/// parses: posts a message, reads its thread, its reactions and its
/// permalink, replies in the thread and edits the message. Run by hand with
/// TWAPP_SLACK_PROFILE and TWAPP_SLACK_CHANNEL set to a channel meant for it.
#[test]
#[ignore]
fn slck_round_trip() {
    let to = Target {
        profile: std::env::var("TWAPP_SLACK_PROFILE").expect("TWAPP_SLACK_PROFILE"),
        channel: std::env::var("TWAPP_SLACK_CHANNEL").expect("TWAPP_SLACK_CHANNEL"),
    };
    let posted = Slck.post(&to, "twapp check of its Slack calls (posting, reading, editing). Nothing to answer.").unwrap();
    println!("posted {:?}", posted);
    assert!(posted.permalink.as_deref().is_some_and(|l| l.starts_with("https://")));
    let thread = Slck.replies(&to, &posted.ts, None).unwrap();
    println!("thread {:?}", thread);
    assert_eq!(thread.first().map(|r| r.ts.as_str()), Some(posted.ts.as_str()));
    Slck.reply(&to, &posted.ts, "twapp check: a reply in the thread.").unwrap();
    let thread = Slck.replies(&to, &posted.ts, Some(&posted.ts)).unwrap();
    println!("thread since the post {:?}", thread);
    assert!(thread.iter().any(|r| r.ts != posted.ts && r.text.contains("a reply in the thread")));
    println!("reactions {:?}", Slck.reactions(&to, &posted.ts).unwrap());
    let link = Slck.permalink(&to, &thread.last().unwrap().ts).unwrap();
    println!("reply link {}", link);
    Slck.update(&to, &posted.ts, ":white_check_mark: twapp check of its Slack calls: done. Nothing to answer.").unwrap();
}
