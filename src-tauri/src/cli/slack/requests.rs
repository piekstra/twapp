//! Requests channels: a Slack route's `requests:` channel, where its owner
//! writes requests for the sessions instead of typing them into one.
//!
//! The window reads the channel's new top-level posts (`slck messages
//! history -o table`, from where it last read; a channel it has never read
//! is followed from the moment it starts). A post by anyone but the route's
//! owner is logged and left. Each of the owner's posts gets :eyes:, and one
//! model call (`summary::route`) picks where it goes among the sessions
//! open in the window whose asks go to that route:
//!
//! - a session that owns its subject: the post goes to it as a message once
//!   its turn has ended (woken first when its agent is not running), and the
//!   thread says where it went;
//! - no session: a new one starts with the post as its brief, pinned to the
//!   route (`SessionData::slack_route`), so its decisions come back to the
//!   same workspace;
//! - unsure: the thread asks, listing the likely sessions and a new one by
//!   number, and the owner's reply there (a number, `new`, `skip`, or a
//!   session's name) decides.
//!
//! :white_check_mark: marks a post the session has; the owner's later replies
//! in its thread go to the same session for `FOLLOW_FOR`, each marked the
//! same way once sent. A routing call that fails is tried `ROUTE_TRIES`
//! times, then the thread asks.
//!
//! State: `requests.json` beside the decisions' `state.json` (owner-only,
//! written by the window alone); each step is logged to `slack.log`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{backoff, escape, log_line, newer, parse_thread, private_dir, unescape, CallError, Reply, Slck, Target};
use crate::cli::config::{SlackRequests, SlackRoute};
use crate::summary::route::{Candidate, Routing};

/// How long the owner's later replies in a placed request's thread still go
/// to its session.
pub const FOLLOW_FOR: chrono::Duration = chrono::Duration::hours(48);
/// How often a thread is read: one asking the owner, and one followed for
/// later replies.
const READ_ASKING: chrono::Duration = chrono::Duration::seconds(20);
const READ_FOLLOWED: chrono::Duration = chrono::Duration::minutes(2);
/// Routing calls that may fail before the thread asks instead.
pub const ROUTE_TRIES: u32 = 3;
/// How long a finished request is kept.
const KEEP: chrono::Duration = chrono::Duration::days(30);
/// How many top-level posts one read takes; more wait for the next.
const HISTORY_LIMIT: &str = "50";
/// Reactions: seen and being routed, and the session has it.
pub const SEEN: &str = "eyes";
pub const SENT: &str = "white_check_mark";

// --- State ---------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// Each route's channel, by route name.
    #[serde(default)]
    pub channels: BTreeMap<String, ChannelState>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChannelState {
    pub channel: String,
    /// The newest top-level post read.
    pub cursor: Option<String>,
    #[serde(default)]
    pub requests: Vec<Request>,
    /// The last failed call, and when calls start again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub failures: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_at: Option<String>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Not routed yet.
    New,
    /// The thread asks the owner where it goes.
    Asking,
    /// It goes to `session`.
    Placed,
    /// The owner said to leave it.
    Dropped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub ts: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// When it was read.
    pub at: String,
    pub stage: Stage,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tries: u32,
    /// The sessions the thread offered, in order; a new session comes after.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offered: Vec<String>,
    /// The name a new session gets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Where it went, and when.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placed_at: Option<String>,
    /// Messages for the session not sent yet, each with the ts of the post
    /// or reply it carries, marked sent once it goes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owed: Vec<Owed>,
    /// Whether the window woke the session for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub woke: bool,
    /// The newest reply in its thread read, and when it was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_until: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Owed {
    pub ts: String,
    pub text: String,
}

impl Request {
    fn new(reply: &Reply, now: chrono::DateTime<chrono::Utc>) -> Self {
        Self {
            ts: reply.ts.clone(),
            text: from_table(&reply.text),
            link: None,
            at: now.to_rfc3339(),
            stage: Stage::New,
            tries: 0,
            offered: Vec::new(),
            new_name: None,
            why: None,
            session: None,
            session_name: None,
            placed_at: None,
            owed: Vec::new(),
            woke: false,
            read_until: None,
            read_at: None,
        }
    }

    /// Whether its thread is still read for later replies.
    fn followed(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        match self.stage {
            Stage::Asking => at(Some(&self.at)).is_some_and(|t| now - t < FOLLOW_FOR),
            Stage::Placed => at(self.placed_at.as_deref()).is_some_and(|t| now - t < FOLLOW_FOR),
            _ => false,
        }
    }

    fn finished(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        self.stage != Stage::New && self.owed.is_empty() && !self.followed(now)
    }
}

fn at(text: Option<&str>) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(text?).ok().map(|t| t.with_timezone(&chrono::Utc))
}

/// A table cell's text as written: the table puts "¦" for "|", and Slack
/// escapes `&`, `<` and `>`.
fn from_table(text: &str) -> String {
    unescape(&text.replace('¦', "|")).trim().to_string()
}

/// `{secs}.000000`, the ts of a moment, for a channel followed from then.
fn ts_of(now: chrono::DateTime<chrono::Utc>) -> String {
    format!("{}.000000", now.timestamp())
}

pub fn state_path() -> PathBuf {
    super::state_dir().join("requests.json")
}

pub fn read_state(path: &Path) -> State {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_state(path: &Path, state: &State) -> Result<(), String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    private_dir(dir).map_err(|e| format!("making {}: {}", dir.display(), e))?;
    let json = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
    crate::cli::fsutil::write_atomic_private(path, json).map_err(|e| format!("saving {}: {}", path.display(), e))
}

// --- What it needs ---------------------------------------------------------------

/// The Slack calls a requests channel takes.
pub trait Channel {
    /// The channel's top-level posts after `oldest`, oldest first.
    fn history(&self, to: &Target, oldest: &str) -> Result<Vec<Reply>, CallError>;
    /// A thread's messages after `since`, the parent included when Slack
    /// returns it.
    fn thread(&self, to: &Target, ts: &str, since: Option<&str>) -> Result<Vec<Reply>, CallError>;
    fn reply(&self, to: &Target, ts: &str, text: &str) -> Result<(), CallError>;
    fn react(&self, to: &Target, ts: &str, name: &str) -> Result<(), CallError>;
    fn unreact(&self, to: &Target, ts: &str, name: &str) -> Result<(), CallError>;
    fn permalink(&self, to: &Target, ts: &str) -> Result<String, CallError>;
}

/// What the window does for a request.
pub trait Desk {
    /// The sessions open in the window whose asks go to the route.
    fn candidates(&self, route: &SlackRoute) -> Vec<Candidate>;
    /// One model call: where the request goes.
    fn route(&self, route: &SlackRoute, request: &str, candidates: &[Candidate]) -> Result<Routing, String>;
    /// Start a session named `name` (or a free variant) on `brief`, pinned
    /// to the route, in the background. Returns its key and name.
    fn start(&self, route: &SlackRoute, name: &str, brief: &str) -> Result<(String, String), String>;
    fn name(&self, session: &str) -> Option<String>;
    /// Its agent runs.
    fn runs(&self, session: &str) -> bool;
    /// Start its agent, in the background.
    fn wake(&self, session: &str) -> Result<(), String>;
    /// It can take a message now: its turn has ended, or it is a Codex
    /// session, which the window queues one for.
    fn ready(&self, session: &str) -> bool;
    fn send(&self, session: &str, text: &str);
}

// --- Messages ------------------------------------------------------------------

fn place_of(route: &SlackRoute, requests: &SlackRequests, link: Option<&str>) -> String {
    let channel = requests.channel_name.as_deref().map(|n| format!("#{}", n)).unwrap_or_else(|| requests.channel.clone());
    match link {
        Some(link) => format!("{} {}, {}", route.workspace, channel, link),
        None => format!("{} {}", route.workspace, channel),
    }
}

/// The request, for a session that owns its subject.
pub fn request_message(route: &SlackRoute, requests: &SlackRequests, request: &Request) -> String {
    let because = request.why.as_deref().filter(|w| !w.is_empty()).map(|w| format!(", because {}", lower_first(w))).unwrap_or_default();
    format!(
        "A request the user wrote in Slack ({}), sent to this session by twapp{}:\n\n{}\n\n\
It is the user's own request: act on it as if they had typed it here. Their later replies in its Slack thread come here too. \
If it is not this session's work, say so and say which session or new piece of work it belongs to. \
Ask them anything about it with twapp decision, which reaches them in Slack.",
        place_of(route, requests, request.link.as_deref()),
        because,
        quoted(&request.text)
    )
}

/// The brief of a session started for the request.
pub fn brief(route: &SlackRoute, requests: &SlackRequests, request: &Request) -> String {
    format!(
        "The user wrote this request in Slack ({}), and twapp started this session for it, as no open session owns its subject:\n\n{}\n\n\
It is the user's own request: act on it as if they had typed it here. Rename the session if its name does not fit (twapp rename). \
Their later replies in its Slack thread come here too. Ask them anything about it with twapp decision, which reaches them in Slack.",
        place_of(route, requests, request.link.as_deref()),
        quoted(&request.text)
    )
}

fn later_message(request: &Request, reply: &str) -> String {
    let link = request.link.as_deref().map(|l| format!(" ({})", l)).unwrap_or_default();
    format!("The user's reply in the Slack thread of their request{}:\n\n{}", link, quoted(reply))
}

fn quoted(text: &str) -> String {
    text.lines().map(|l| format!("> {}", l)).collect::<Vec<_>>().join("\n")
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if chars.clone().next().is_some_and(|c| c.is_lowercase()) => first.to_lowercase().chain(chars).collect(),
        _ => text.to_string(),
    }
    .trim_end_matches('.')
    .to_string()
}

fn bold(name: &str) -> String {
    format!("*{}*", escape(name).replace('*', ""))
}

fn question(request: &Request, names: &[String], why: Option<&str>) -> String {
    let mut text = String::from("Which session is this for?");
    if let Some(why) = why.filter(|w| !w.is_empty()) {
        text.push(' ');
        text.push_str(&escape(why));
    }
    text.push('\n');
    for (i, name) in names.iter().enumerate() {
        text.push_str(&format!("{}. {}\n", i + 1, bold(name)));
    }
    let new = request.new_name.as_deref().unwrap_or("Request from Slack");
    text.push_str(&format!("{}. A new session, {}\n", names.len() + 1, bold(new)));
    text.push_str("Reply with a number, `new`, `skip`, or a session's name.");
    text
}

/// What an owner's reply to the question picks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Session(String),
    New,
    Skip,
}

/// A number from the list, `new`, `skip` (or `no`, `none`, `cancel`), or
/// the name of one of `all` that the reply names alone, in any case.
pub fn pick(reply: &str, offered: &[String], all: &[(String, String)]) -> Option<Pick> {
    let word = reply.trim().trim_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace()).to_lowercase();
    if let Ok(n) = word.parse::<usize>() {
        return match n {
            0 => None,
            n if n <= offered.len() => Some(Pick::Session(offered[n - 1].clone())),
            n if n == offered.len() + 1 => Some(Pick::New),
            _ => None,
        };
    }
    match word.as_str() {
        "" => return None,
        "new" | "new session" | "a new session" | "a new one" => return Some(Pick::New),
        "skip" | "no" | "none" | "cancel" | "leave it" | "drop it" => return Some(Pick::Skip),
        _ => {}
    }
    let exact: Vec<&(String, String)> = all.iter().filter(|(_, name)| name.to_lowercase() == word).collect();
    if let [(key, _)] = exact.as_slice() {
        return Some(Pick::Session(key.clone()));
    }
    let within: Vec<&(String, String)> = all.iter().filter(|(_, name)| word.chars().count() >= 4 && name.to_lowercase().contains(&word)).collect();
    match within.as_slice() {
        [(key, _)] => Some(Pick::Session(key.clone())),
        _ => None,
    }
}

// --- The engine ------------------------------------------------------------------

pub struct Requests<C: Channel> {
    pub routes: Vec<SlackRoute>,
    pub slack: C,
    pub state_path: PathBuf,
}

impl<C: Channel> Requests<C> {
    pub fn new(routes: Vec<SlackRoute>, slack: C, state_path: PathBuf) -> Self {
        Self { routes, slack, state_path }
    }

    fn log(&self, line: &str) {
        // `slack.log`, beside `state.json`.
        log_line(&self.state_path.with_file_name("state.json"), line);
    }

    /// One pass over every route with a requests channel.
    pub fn tick(&mut self, desk: &dyn Desk, now: chrono::DateTime<chrono::Utc>) {
        let mut state = read_state(&self.state_path);
        let before = state.clone();
        let routes: Vec<SlackRoute> = self.routes.iter().filter(|r| r.requests.is_some()).cloned().collect();
        state.channels.retain(|name, _| routes.iter().any(|r| &r.name == name));
        for route in &routes {
            let requests = route.requests.clone().unwrap_or_else(|| unreachable!());
            let channel = state.channels.entry(route.name.clone()).or_default();
            if channel.channel != requests.channel {
                // A new channel is followed from now.
                *channel = ChannelState { channel: requests.channel.clone(), ..Default::default() };
            }
            if at(channel.retry_at.as_deref()).is_some_and(|t| t > now) {
                continue;
            }
            let result = self.pass(route, &requests, channel, desk, now);
            match result {
                Ok(()) => {
                    channel.error = None;
                    channel.failures = 0;
                    channel.retry_at = None;
                }
                Err(e) => {
                    channel.failures += 1;
                    let wait = match &e {
                        // Perhaps a keychain prompt: never raise another soon.
                        CallError::Hung(_) => super::BACKOFF_MOST,
                        _ => backoff(channel.failures),
                    };
                    let message = e.message().to_string();
                    self.log(&format!("requests in {} #{}: {}; trying again in {} min", route.name, requests.channel, message, wait.as_secs() / 60));
                    channel.error = Some(message);
                    channel.retry_at = Some((now + chrono::Duration::from_std(wait).unwrap_or_default()).to_rfc3339());
                }
            }
            channel.requests.retain(|r| !(r.finished(now) && at(Some(&r.at)).is_some_and(|t| now - t > KEEP)));
        }
        if state != before {
            if let Err(e) = save_state(&self.state_path, &state) {
                self.log(&format!("requests: {}", e));
            }
        }
    }

    fn pass(&self, route: &SlackRoute, requests: &SlackRequests, channel: &mut ChannelState, desk: &dyn Desk, now: chrono::DateTime<chrono::Utc>) -> Result<(), CallError> {
        let to = Target { profile: route.profile.clone(), channel: requests.channel.clone() };
        let Some(cursor) = channel.cursor.clone() else {
            channel.cursor = Some(ts_of(now));
            self.log(&format!("requests in {} #{}: following the channel from now", route.name, requests.channel));
            return Ok(());
        };
        let mut posts = self.slack.history(&to, &cursor)?;
        posts.sort_by_key(|p| super::ts_key(&p.ts));
        for post in posts.into_iter().filter(|p| newer(&p.ts, &cursor)) {
            channel.cursor = Some(post.ts.clone());
            if post.user != route.owner {
                self.log(&format!("requests in {} #{}: left a post by {} at {}: only the route's owner writes requests", route.name, requests.channel, post.user, post.ts));
                continue;
            }
            if from_table(&post.text).is_empty() {
                continue;
            }
            self.log(&format!("requests in {} #{}: a request at {}", route.name, requests.channel, post.ts));
            channel.requests.push(Request::new(&post, now));
        }
        // One routing call a pass: the rest wait, so a burst of posts never
        // holds up the threads.
        let mut routed = false;
        for index in 0..channel.requests.len() {
            let request = &mut channel.requests[index];
            match request.stage {
                Stage::New if !routed => {
                    routed = true;
                    self.route(route, requests, &to, request, desk, now)?;
                }
                Stage::New => {}
                Stage::Asking => {
                    if request.followed(now) && due(request, READ_ASKING, now) {
                        self.read_answer(route, requests, &to, request, desk, now)?;
                    }
                }
                Stage::Placed => {
                    if request.followed(now) && due(request, READ_FOLLOWED, now) {
                        self.read_later(route, &to, request, now)?;
                    }
                    self.deliver(route, &to, request, desk)?;
                }
                Stage::Dropped => {}
            }
        }
        Ok(())
    }

    fn route(&self, route: &SlackRoute, requests: &SlackRequests, to: &Target, request: &mut Request, desk: &dyn Desk, now: chrono::DateTime<chrono::Utc>) -> Result<(), CallError> {
        if request.tries == 0 && request.link.is_none() {
            self.slack.react(to, &request.ts, SEEN).or_else(already)?;
            request.link = self.slack.permalink(to, &request.ts).ok();
        }
        let candidates = desk.candidates(route);
        match desk.route(route, &request.text, &candidates) {
            Ok(Routing::Session { key, name, why }) => {
                request.new_name = Some(name);
                request.why = Some(why);
                self.place(route, requests, to, request, &key, desk, now)
            }
            Ok(Routing::New { name, why }) => {
                request.new_name = Some(name);
                request.why = Some(why);
                self.start(route, requests, to, request, desk, now)
            }
            Ok(Routing::Ask { keys, name, why }) => {
                request.new_name = Some(name);
                self.ask(route, to, request, keys, Some(why), &candidates, now)
            }
            Err(e) => {
                request.tries += 1;
                self.log(&format!("requests in {}: routing the request at {} failed ({} of {}): {}", route.name, request.ts, request.tries, ROUTE_TRIES, e));
                if request.tries < ROUTE_TRIES {
                    return Ok(());
                }
                request.new_name = Some(crate::summary::route::name_from(&request.text));
                let keys = candidates.iter().take(crate::summary::route::ASK_AT_MOST + 2).map(|c| c.key.clone()).collect();
                self.ask(route, to, request, keys, Some("twapp could not pick one itself.".to_string()), &candidates, now)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn ask(&self, route: &SlackRoute, to: &Target, request: &mut Request, keys: Vec<String>, why: Option<String>, candidates: &[Candidate], now: chrono::DateTime<chrono::Utc>) -> Result<(), CallError> {
        let names: Vec<String> = keys.iter().map(|k| candidates.iter().find(|c| &c.key == k).map(|c| c.name.clone()).unwrap_or_else(|| k.clone())).collect();
        self.slack.reply(to, &request.ts, &question(request, &names, why.as_deref()))?;
        request.offered = keys;
        request.why = why;
        request.stage = Stage::Asking;
        request.read_until = None;
        request.read_at = Some(now.to_rfc3339());
        self.log(&format!("requests in {}: asked in the thread of {} where it goes", route.name, request.ts));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn place(&self, route: &SlackRoute, requests: &SlackRequests, to: &Target, request: &mut Request, key: &str, desk: &dyn Desk, now: chrono::DateTime<chrono::Utc>) -> Result<(), CallError> {
        let name = desk.name(key).unwrap_or_else(|| key.to_string());
        let mut text = format!("This goes to {}", bold(&name));
        if let Some(why) = request.why.as_deref().filter(|w| !w.is_empty()) {
            text.push_str(&format!(": {}", escape(why)));
        }
        if !text.ends_with('.') {
            text.push('.');
        }
        if !desk.ready(key) {
            text.push_str(" It gets it when its current turn ends.");
        }
        self.slack.reply(to, &request.ts, &text)?;
        request.session = Some(key.to_string());
        request.session_name = Some(name.clone());
        request.placed_at = Some(now.to_rfc3339());
        request.stage = Stage::Placed;
        request.read_at = Some(now.to_rfc3339());
        request.owed.push(Owed { ts: request.ts.clone(), text: request_message(route, requests, request) });
        self.log(&format!("requests in {}: the request at {} goes to {}", route.name, request.ts, key));
        self.deliver(route, to, request, desk)
    }

    fn start(&self, route: &SlackRoute, requests: &SlackRequests, to: &Target, request: &mut Request, desk: &dyn Desk, now: chrono::DateTime<chrono::Utc>) -> Result<(), CallError> {
        let wanted = request.new_name.clone().unwrap_or_else(|| crate::summary::route::name_from(&request.text));
        let (key, name) = match desk.start(route, &wanted, &brief(route, requests, request)) {
            Ok(started) => started,
            Err(e) => {
                self.log(&format!("requests in {}: starting a session for {} failed: {}", route.name, request.ts, e));
                self.slack.reply(to, &request.ts, &format!("twapp could not start a session for this: {}. Reply `new` to try again, or with a session's name.", escape(&e)))?;
                request.stage = Stage::Asking;
                request.offered = Vec::new();
                request.read_at = Some(now.to_rfc3339());
                return Ok(());
            }
        };
        self.log(&format!("requests in {}: started {} for the request at {}", route.name, key, request.ts));
        request.session = Some(key);
        request.session_name = Some(name.clone());
        request.placed_at = Some(now.to_rfc3339());
        request.stage = Stage::Placed;
        request.read_at = Some(now.to_rfc3339());
        self.slack.reply(to, &request.ts, &format!("Started a new session for this: {}.", bold(&name)))?;
        self.mark_sent(to, &request.ts)
    }

    fn mark_sent(&self, to: &Target, ts: &str) -> Result<(), CallError> {
        self.slack.react(to, ts, SENT).or_else(already)?;
        // :eyes: is only on the post itself; a reply never had it.
        let _ = self.slack.unreact(to, ts, SEEN);
        Ok(())
    }

    fn read_answer(&self, route: &SlackRoute, requests: &SlackRequests, to: &Target, request: &mut Request, desk: &dyn Desk, now: chrono::DateTime<chrono::Utc>) -> Result<(), CallError> {
        let replies = self.owner_replies(route, to, request, now)?;
        let candidates = desk.candidates(route);
        let all: Vec<(String, String)> = candidates.iter().map(|c| (c.key.clone(), c.name.clone())).collect();
        for reply in replies {
            match pick(&reply.text, &request.offered, &all) {
                Some(Pick::Session(key)) => {
                    request.why = None;
                    return self.place(route, requests, to, request, &key, desk, now);
                }
                Some(Pick::New) => return self.start(route, requests, to, request, desk, now),
                Some(Pick::Skip) => {
                    request.stage = Stage::Dropped;
                    self.slack.reply(to, &request.ts, "Left it; no session gets this.")?;
                    let _ = self.slack.unreact(to, &request.ts, SEEN);
                    self.log(&format!("requests in {}: the owner left the request at {}", route.name, request.ts));
                    return Ok(());
                }
                None => {
                    self.slack.reply(to, &request.ts, &format!("I can't tell which that is: reply with a number from 1 to {}, `new`, `skip`, or a session's name.", request.offered.len() + 1))?;
                }
            }
        }
        Ok(())
    }

    fn read_later(&self, route: &SlackRoute, to: &Target, request: &mut Request, now: chrono::DateTime<chrono::Utc>) -> Result<(), CallError> {
        for reply in self.owner_replies(route, to, request, now)? {
            self.log(&format!("requests in {}: a later reply at {} in the thread of {}", route.name, reply.ts, request.ts));
            let text = later_message(request, &reply.text);
            request.owed.push(Owed { ts: reply.ts, text });
        }
        Ok(())
    }

    /// The owner's replies in the thread since the last read, oldest first.
    fn owner_replies(&self, route: &SlackRoute, to: &Target, request: &mut Request, now: chrono::DateTime<chrono::Utc>) -> Result<Vec<Reply>, CallError> {
        let since = request.read_until.clone().unwrap_or_else(|| request.ts.clone());
        let mut replies = self.slack.thread(to, &request.ts, Some(&since))?;
        replies.sort_by_key(|r| super::ts_key(&r.ts));
        request.read_at = Some(now.to_rfc3339());
        let mut mine = Vec::new();
        for reply in replies.into_iter().filter(|r| r.ts != request.ts && newer(&r.ts, &since)) {
            request.read_until = Some(reply.ts.clone());
            let text = from_table(&reply.text);
            if reply.user == route.owner && !text.is_empty() {
                mine.push(Reply { text, ..reply });
            }
        }
        Ok(mine)
    }

    /// Send what the session is owed once it can take it, waking it first
    /// when its agent does not run.
    fn deliver(&self, route: &SlackRoute, to: &Target, request: &mut Request, desk: &dyn Desk) -> Result<(), CallError> {
        let Some(key) = request.session.clone() else {
            return Ok(());
        };
        if request.owed.is_empty() {
            return Ok(());
        }
        if !desk.runs(&key) {
            if !request.woke {
                request.woke = true;
                match desk.wake(&key) {
                    Ok(()) => self.log(&format!("requests in {}: woke {} for the request at {}", route.name, key, request.ts)),
                    Err(e) => {
                        self.log(&format!("requests in {}: waking {} failed: {}", route.name, key, e));
                        let name = request.session_name.clone().unwrap_or_else(|| key.clone());
                        self.slack.reply(to, &request.ts, &format!("{} could not be started, so it does not have this yet: {}. Open it in the window, and twapp sends it then.", bold(&name), escape(&e)))?;
                    }
                }
            }
            return Ok(());
        }
        if !desk.ready(&key) {
            return Ok(());
        }
        let owed = std::mem::take(&mut request.owed);
        desk.send(&key, &owed.iter().map(|o| o.text.as_str()).collect::<Vec<_>>().join("\n\n---\n\n"));
        self.log(&format!("requests in {}: sent {} message(s) of the request at {} to {}", route.name, owed.len(), request.ts, key));
        for o in &owed {
            self.mark_sent(to, &o.ts)?;
        }
        Ok(())
    }
}

/// A reaction already there is as good as one added.
fn already(e: CallError) -> Result<(), CallError> {
    if e.message().contains("already_reacted") {
        Ok(())
    } else {
        Err(e)
    }
}

fn due(request: &Request, every: chrono::Duration, now: chrono::DateTime<chrono::Utc>) -> bool {
    at(request.read_at.as_deref()).is_none_or(|t| now - t >= every)
}

// --- twapp slack requests ----------------------------------------------------------

/// `twapp slack requests`: each route's requests channel, its last error,
/// and its requests of the last `KEEP`, newest first.
pub fn show(routes: &[SlackRoute], state: &State, json: bool, now: chrono::DateTime<chrono::Utc>) -> i32 {
    if json {
        let value: Vec<serde_json::Value> = routes
            .iter()
            .filter_map(|r| {
                let requests = r.requests.as_ref()?;
                Some(serde_json::json!({ "route": r.name, "requests": requests, "state": state.channels.get(&r.name) }))
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&value).unwrap_or_default());
        return 0;
    }
    print!("{}", describe(routes, state, now));
    0
}

fn describe(routes: &[SlackRoute], state: &State, now: chrono::DateTime<chrono::Utc>) -> String {
    let mut out = String::new();
    let with: Vec<&SlackRoute> = routes.iter().filter(|r| r.requests.is_some()).collect();
    if with.is_empty() {
        return "No route has a requests channel. Add requests: <channel id> to a route under slack_asks in config.yaml.\n".to_string();
    }
    for route in with {
        let requests = route.requests.as_ref().unwrap_or_else(|| unreachable!());
        out.push_str(&format!("{}: {}, requests from {} only\n", route.name, place_of(route, requests, None), route.owner));
        let Some(channel) = state.channels.get(&route.name) else {
            out.push_str("  not read yet: the window reads it within 20 seconds of starting\n");
            continue;
        };
        if let Some(error) = &channel.error {
            out.push_str(&format!("  failing: {}\n", error));
        }
        if channel.requests.is_empty() {
            out.push_str("  no requests yet\n");
        }
        for request in channel.requests.iter().rev() {
            let text = crate::summary::truncate_chars(&request.text.replace('\n', " "), 60);
            let name = request.session_name.as_deref().unwrap_or("");
            let status = match request.stage {
                Stage::New if request.tries > 0 => format!("being routed ({} tries failed)", request.tries),
                Stage::New => "being routed".to_string(),
                Stage::Asking if request.followed(now) => "asking in its thread where it goes".to_string(),
                Stage::Asking => "asked, never answered".to_string(),
                Stage::Placed if !request.owed.is_empty() => format!("going to {} when its turn ends", name),
                Stage::Placed => format!("sent to {}", name),
                Stage::Dropped => "left, as the owner said".to_string(),
            };
            let when = at(Some(&request.at)).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
            out.push_str(&format!("  {}  {}: {}\n", when, text, status));
        }
    }
    out
}

// --- slck ----------------------------------------------------------------------

impl Channel for Slck {
    fn history(&self, to: &Target, oldest: &str) -> Result<Vec<Reply>, CallError> {
        let out = self.run(to, &["messages", "history", &to.channel, "--oldest", oldest, "--limit", HISTORY_LIMIT, "-o", "table"], None)?;
        if out.trim_start().starts_with("No messages") || out.trim_start().starts_with('[') {
            // slck before 4.0.109 has no table for history.
            return if out.trim_start().starts_with('[') {
                Err(CallError::Failed("slck messages history printed no table: slck 4.0.109 or later is needed for a requests channel".to_string()))
            } else {
                Ok(Vec::new())
            };
        }
        parse_thread(&out).map_err(CallError::Failed)
    }

    fn thread(&self, to: &Target, ts: &str, since: Option<&str>) -> Result<Vec<Reply>, CallError> {
        super::Slack::replies(self, to, ts, since)
    }

    fn reply(&self, to: &Target, ts: &str, text: &str) -> Result<(), CallError> {
        super::Slack::reply(self, to, ts, text)
    }

    fn react(&self, to: &Target, ts: &str, name: &str) -> Result<(), CallError> {
        self.run(to, &["messages", "react", &to.channel, ts, name], None).map(|_| ())
    }

    fn unreact(&self, to: &Target, ts: &str, name: &str) -> Result<(), CallError> {
        self.run(to, &["messages", "unreact", &to.channel, ts, name], None).map(|_| ())
    }

    fn permalink(&self, to: &Target, ts: &str) -> Result<String, CallError> {
        super::Slack::permalink(self, to, ts)
    }
}

#[cfg(test)]
mod tests;
