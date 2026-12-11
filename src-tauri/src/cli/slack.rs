//! Decisions and actions in Slack. `slack_asks.routes` in `config.yaml`
//! route sessions to Slack: each route names a workspace (through a `slck`
//! profile), a channel and its owner's user id, and matches sessions by
//! effort, repository, directory or name; a `default: true` route catches
//! the rest, and without one an unmatched session has no Slack.
//!
//! The window posts each decision and action a session raises, once the
//! session's route exists, to that route's channel only. It takes the
//! owner's first reply in the message's thread as a decision's answer (a
//! check mark or "done" for an action), records it as an answer given in the
//! window is, sends it to the session, and keeps the message current when
//! the item is answered, done or dropped anywhere else.
//!
//! An answer counts only on the route the item was posted on: a reply by
//! that route's owner, in the thread of the message twapp posted, read with
//! that route's profile in its channel. A reply from anyone else is logged
//! and left. A post whose route was removed or changed is no longer read.
//!
//! Every call goes through `slck --profile <profile>`, whose keychain entry
//! holds the bot token. A call that does not return within `CALL_TIMEOUT`
//! may be waiting on a keychain prompt nobody is there to answer, so the
//! route's calls stop at once rather than raise prompt after prompt; three
//! failures in a row stop them too. `twapp slack resume`, or a change to the
//! route, starts them again. Other routes carry on.
//!
//! State: `~/.local/state/twapp/slack-asks.json` (each route's start and
//! last error, and what was posted where) and `slack-asks.log` beside it
//! (every post, answer and ignored reply).

use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::asks::{self, Ask, AskKind, AskStatus};
use super::config::SlackRoute;

/// How long one `slck` call may take before it counts as hung.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// How often a posted item's thread is read: each minute for a day, then
/// every five minutes.
const POLL_RECENT: Duration = Duration::from_secs(60);
const POLL_LATER: Duration = Duration::from_secs(5 * 60);
const RECENT: chrono::Duration = chrono::Duration::days(1);
/// After a failed call, the wait before the route's next one.
const BACKOFF: Duration = Duration::from_secs(5 * 60);
/// Failed calls in a row that stop a route's calls.
const STOP_AFTER: u32 = 3;
/// How long a closed post is kept.
const KEEP: chrono::Duration = chrono::Duration::days(30);
/// How long a session's repositories are kept before they are read again.
const REPOS_FOR: Duration = Duration::from_secs(10 * 60);
const CONTEXT_CHARS: usize = 2000;
/// Reactions that mark an action done.
const CHECK_MARKS: &[&str] = &["white_check_mark", "heavy_check_mark", "ballot_box_with_check"];

// --- State ---------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub routes: BTreeMap<String, RouteState>,
    #[serde(default)]
    pub posts: Vec<Post>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RouteState {
    /// `SlackRoute::settings` posting runs under; new ones start calls again
    /// after a stop.
    pub settings: String,
    /// When the route first appeared: only items raised since are posted.
    pub since: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<CallFailure>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallFailure {
    pub at: String,
    pub message: String,
    /// Failed calls in a row.
    pub count: u32,
    /// Calls stopped on it until `twapp slack resume` or new settings.
    pub stopped: bool,
}

/// One decision or action posted to Slack, with the route it went by.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Post {
    pub session: String,
    pub ask: String,
    pub kind: AskKind,
    pub route: String,
    pub profile: String,
    pub channel: String,
    pub owner: String,
    pub ts: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permalink: Option<String>,
    pub posted_at: String,
    /// SHA-256 of the text the message shows.
    pub shown: String,
    /// The newest reply in its thread already read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<String>,
    /// The item is closed and the message says so.
    #[serde(default)]
    pub closed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<String>,
    /// An answer was taken from the thread and the thread is not yet told.
    #[serde(default)]
    pub acknowledge: bool,
    /// The message telling the session the answer, until it is sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deliver: Option<String>,
}

impl Post {
    fn finished(&self) -> bool {
        self.closed && !self.acknowledge && self.deliver.is_none()
    }

    fn target(&self) -> Target {
        Target { profile: self.profile.clone(), channel: self.channel.clone() }
    }

    /// The configured route it was posted on, while that route still has the
    /// same profile, channel and owner.
    fn route_in<'a>(&self, routes: &'a [SlackRoute]) -> Option<&'a SlackRoute> {
        routes.iter().find(|r| r.name == self.route && r.profile == self.profile && r.channel == self.channel && r.owner == self.owner)
    }
}

pub fn state_path() -> PathBuf {
    dirs::home_dir().unwrap_or_default().join(".local/state/twapp/slack-asks.json")
}

fn log_path_for(state: &Path) -> PathBuf {
    state.with_file_name("slack-asks.log")
}

pub fn load_state(path: &Path) -> State {
    std::fs::read_to_string(path).ok().and_then(|c| serde_json::from_str(&c).ok()).unwrap_or_default()
}

fn save_state(path: &Path, state: &State) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let json = serde_json::to_string_pretty(state).unwrap_or_default();
    if let Err(e) = super::fsutil::write_atomic(path, json) {
        log::warn!("saving {}: {}", path.display(), e);
    }
}

fn log_line(path: &Path, line: &str) {
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(log_path_for(path)) {
        let _ = writeln!(file, "{} {}", chrono::Utc::now().to_rfc3339(), line);
    }
}

/// The Slack message of each posted item in a session, by ask id.
pub fn permalinks(session: &str) -> HashMap<String, String> {
    load_state(&state_path())
        .posts
        .into_iter()
        .filter(|p| p.session == session)
        .filter_map(|p| Some((p.ask, p.permalink?)))
        .collect()
}

fn digest(text: &str) -> String {
    sha2::Sha256::digest(text.as_bytes()).iter().map(|b| format!("{:02x}", b)).collect()
}

// --- Routes --------------------------------------------------------------------

/// What a route matches a session on.
pub struct SessionFacts<'a> {
    pub dir: &'a str,
    pub name: &'a str,
    pub effort: Option<&'a str>,
    /// `owner/repo` of the repositories in the session's directory.
    pub repos: &'a [String],
}

/// The route a session's decisions and actions go to: the first route with
/// a pattern that matches it, or else the default route; none without one.
pub fn route_for<'a>(routes: &'a [SlackRoute], facts: &SessionFacts) -> Option<&'a SlackRoute> {
    routes.iter().find(|r| matches_route(r, facts)).or_else(|| routes.iter().find(|r| r.default))
}

fn matches_route(route: &SlackRoute, facts: &SessionFacts) -> bool {
    route.efforts.iter().any(|p| facts.effort.is_some_and(|e| wildcard(p, e)))
        || route.names.iter().any(|p| wildcard(p, facts.name))
        || route.directories.iter().any(|p| wildcard(p, facts.dir))
        || route.repos.iter().any(|p| {
            facts.repos.iter().any(|repo| {
                let target = if p.contains('/') { repo.as_str() } else { repo.rsplit('/').next().unwrap_or(repo) };
                wildcard(p, target)
            })
        })
}

/// A case-insensitive match where `*` stands for any run of characters.
pub fn wildcard(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.to_lowercase().chars().collect();
    let text: Vec<char> = text.to_lowercase().chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if let Some((sp, st)) = star {
            p = sp + 1;
            t = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// `owner/repo` of each remote of the git repository in `dir` and in each
/// directory directly inside it, read from their git config files.
pub fn repos_of(dir: &Path) -> Vec<String> {
    let mut repos: Vec<String> = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    if let Ok(entries) = std::fs::read_dir(dir) {
        dirs.extend(entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).take(50));
    }
    for d in dirs {
        let Some(config) = git_config(&d) else { continue };
        for url in remote_urls(&config) {
            if let Some(repo) = repo_from_url(&url) {
                if !repos.contains(&repo) {
                    repos.push(repo);
                }
            }
        }
    }
    repos
}

/// The config file of the repository at `dir`: `.git/config`, or for a
/// worktree, the config of the repository its `.git` file points into.
fn git_config(dir: &Path) -> Option<String> {
    let git = dir.join(".git");
    if git.is_dir() {
        return std::fs::read_to_string(git.join("config")).ok();
    }
    let pointer = std::fs::read_to_string(&git).ok()?;
    let gitdir = dir.join(pointer.trim().strip_prefix("gitdir:")?.trim());
    let common = std::fs::read_to_string(gitdir.join("commondir")).map(|c| gitdir.join(c.trim())).unwrap_or(gitdir);
    std::fs::read_to_string(common.join("config")).ok()
}

fn remote_urls(config: &str) -> Vec<String> {
    let mut in_remote = false;
    let mut urls = Vec::new();
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            in_remote = line.starts_with("[remote ");
        } else if in_remote {
            if let Some((key, value)) = line.split_once('=') {
                if key.trim() == "url" {
                    urls.push(value.trim().to_string());
                }
            }
        }
    }
    urls
}

/// `owner/repo` from `git@host:owner/repo.git`, `https://host/owner/repo` and
/// the like.
fn repo_from_url(url: &str) -> Option<String> {
    let path = url.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = path.rsplit(['/', ':']).filter(|p| !p.is_empty());
    let repo = parts.next()?;
    let owner = parts.next()?;
    (!owner.contains('@') && !owner.contains('.')).then(|| format!("{}/{}", owner, repo))
}

// --- Messages ------------------------------------------------------------------

/// Text for Slack's mrkdwn: `&`, `<` and `>` escaped, so an agent's text
/// cannot mention a channel or a person, or form a link.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

fn heading(ask: &Ask, session: &str, mark: &str) -> String {
    let noun = match ask.kind {
        AskKind::Decision => "Decision",
        AskKind::Action => "Action",
        AskKind::Followup => "Follow-up",
    };
    format!("{} *{}* · {}\n*{}*", mark, noun, escape(session), escape(&ask.title))
}

/// The message for an open item: what it is, from which session, and how to
/// answer.
pub fn open_text(ask: &Ask, session: &str, owner: &str) -> String {
    let mark = if ask.kind == AskKind::Decision { ":question:" } else { ":point_right:" };
    let mut text = heading(ask, session, mark);
    if let Some(context) = &ask.context {
        text.push_str(&format!("\n{}", escape(&crate::summary::truncate_chars(context, CONTEXT_CHARS))));
    }
    if !ask.options.is_empty() {
        text.push('\n');
        for (i, option) in ask.options.iter().enumerate() {
            text.push_str(&format!("\n*{}.* {}", i + 1, escape(option)));
        }
    }
    if let Some(command) = &ask.command {
        text.push_str(&format!("\n```{}```", escape(&command.replace("```", "'''"))));
    }
    if let Some(after) = &ask.after {
        text.push_str(&format!("\nAfter: {}", escape(after)));
    }
    if let Some(reference) = &ask.reference {
        text.push_str(&format!("\nRef: {}", escape(reference)));
    }
    let how = match ask.kind {
        AskKind::Decision if ask.options.is_empty() => "reply in this thread to answer; your first reply is the answer.",
        AskKind::Decision => "reply in this thread to answer, with a number to pick that option; your first reply is the answer.",
        _ => "react with :white_check_mark: or reply \"done\" once it is done.",
    };
    text.push_str(&format!("\n\n<@{}> {}", owner, how));
    text
}

fn place(closed_by: Option<&str>) -> &'static str {
    match closed_by {
        Some("slack") => "in Slack",
        Some("user") => "in twapp",
        _ => "in the session",
    }
}

/// The message once the item is closed, or gone (`None`).
pub fn closed_text(ask: Option<&Ask>, kind: AskKind, session: &str) -> String {
    let Some(ask) = ask else {
        let noun = if kind == AskKind::Decision { "decision" } else { "action" };
        return format!(":heavy_minus_sign: The session {} removed this {}.", escape(session), noun);
    };
    let place = place(ask.closed_by.as_deref());
    let answer = ask.answer.as_deref().map(escape);
    match (ask.kind, ask.status) {
        (_, AskStatus::Dropped) => {
            let mut text = format!("{}\nDropped {}.", heading(ask, session, ":heavy_minus_sign:"), place);
            if let Some(note) = answer {
                text.push_str(&format!(" {}", note));
            }
            text
        }
        (AskKind::Decision, _) => format!(
            "{}\nAnswered {}: {}",
            heading(ask, session, ":white_check_mark:"),
            place,
            answer.unwrap_or_default()
        ),
        _ => {
            let mut text = format!("{}\nDone {}.", heading(ask, session, ":white_check_mark:"), place);
            if let Some(note) = answer {
                text.push_str(&format!(" {}", note));
            }
            text
        }
    }
}

/// A decision's answer from a reply: a number or an option's own words pick
/// that option; anything else is the answer as written.
pub fn pick(ask: &Ask, reply: &str) -> String {
    let reply = unescape(reply).trim().to_string();
    let bare = reply.trim_end_matches(['.', ')']);
    if let Ok(n) = bare.parse::<usize>() {
        if (1..=ask.options.len()).contains(&n) {
            return ask.options[n - 1].clone();
        }
    }
    ask.options.iter().find(|o| o.trim().eq_ignore_ascii_case(&reply)).cloned().unwrap_or(reply)
}

/// Whether a reply on an action says it is done.
pub fn says_done(reply: &str) -> bool {
    let text = unescape(reply).trim().trim_end_matches(['.', '!']).to_lowercase();
    matches!(text.as_str(), "done" | "✅" | "✔️" | "☑️") || CHECK_MARKS.iter().any(|m| text == format!(":{}:", m))
}

// --- Slack and the window, as the engine sees them -----------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum CallError {
    /// No answer within `CALL_TIMEOUT`.
    Hung(String),
    Failed(String),
}

impl CallError {
    fn message(&self) -> &str {
        match self {
            Self::Hung(m) | Self::Failed(m) => m,
        }
    }
}

/// Where a call goes: the profile picks the workspace.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub profile: String,
    pub channel: String,
}

impl From<&SlackRoute> for Target {
    fn from(route: &SlackRoute) -> Self {
        Self { profile: route.profile.clone(), channel: route.channel.clone() }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Posted {
    pub ts: String,
    pub permalink: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub ts: String,
    pub user: String,
    pub text: String,
}

/// Slack's side: `Slck` runs `slck`, tests use a fake.
pub trait Slack {
    fn post(&self, to: &Target, text: &str) -> Result<Posted, CallError>;
    fn update(&self, to: &Target, ts: &str, text: &str) -> Result<(), CallError>;
    fn reply(&self, to: &Target, ts: &str, text: &str) -> Result<(), CallError>;
    /// The thread's messages after `since`, the parent included when Slack
    /// returns it.
    fn replies(&self, to: &Target, ts: &str, since: Option<&str>) -> Result<Vec<Reply>, CallError>;
    /// Each (reaction, user id) on the message.
    fn reactions(&self, to: &Target, ts: &str) -> Result<Vec<(String, String)>, CallError>;
    fn permalink(&self, to: &Target, ts: &str) -> Result<String, CallError>;
}

/// The window's side.
pub trait Host {
    /// The sessions in the window.
    fn sessions(&self) -> Vec<String>;
    fn name(&self, session: &str) -> String;
    fn effort(&self, session: &str) -> Option<String>;
    /// The session's agent waits for input and nothing is typed in it, so a
    /// message submitted now starts its next turn.
    fn waits_for_input(&self, session: &str) -> bool;
    /// Paste the message into the session and submit it.
    fn send(&self, session: &str, text: &str);
    /// Asks changed: show them again.
    fn changed(&self);
    /// Each session's route as it is shown: "Workspace #channel", or "none".
    fn show_routes(&self, routes: HashMap<String, String>);
}

// --- The engine ----------------------------------------------------------------

pub struct Engine<S: Slack> {
    pub routes: Vec<SlackRoute>,
    pub slack: S,
    pub state_path: PathBuf,
    polled: HashMap<(String, String), Instant>,
    retry_at: HashMap<String, Instant>,
    repos: HashMap<String, (Instant, Vec<String>)>,
}

/// What one pass did with each route's calls.
#[derive(Default)]
struct Calls {
    ok: BTreeSet<String>,
    failed: BTreeSet<String>,
}

impl<S: Slack> Engine<S> {
    pub fn new(routes: Vec<SlackRoute>, slack: S, state_path: PathBuf) -> Self {
        Self { routes, slack, state_path, polled: HashMap::new(), retry_at: HashMap::new(), repos: HashMap::new() }
    }

    /// One pass: post new items to their session's route, read the threads
    /// that are due, record answers, bring messages up to date and send
    /// answers to sessions that wait for input.
    pub fn tick(&mut self, host: &dyn Host, now: chrono::DateTime<chrono::Utc>) {
        let mut state = load_state(&self.state_path);
        let mut changed = false;
        for route in &self.routes {
            let settings = route.settings();
            let entry = state.routes.entry(route.name.clone()).or_insert_with(|| {
                changed = true;
                RouteState { settings: settings.clone(), since: now.to_rfc3339(), error: None }
            });
            if entry.settings != settings {
                // Changed settings make it another route: start again from
                // now, with calls allowed.
                *entry = RouteState { settings, since: now.to_rfc3339(), error: None };
                changed = true;
            }
            // `twapp slack resume` clears the error, and with it the wait.
            if entry.error.is_none() {
                self.retry_at.remove(&route.name);
            }
        }
        if changed {
            save_state(&self.state_path, &state);
        }
        let mut calls = Calls::default();
        self.pass(&mut state, host, &mut calls, now);
        for name in calls.ok.difference(&calls.failed) {
            if let Some(entry) = state.routes.get_mut(name) {
                if entry.error.take().is_some() {
                    changed = true;
                }
            }
        }
        // A closed post is kept a while, even with an answer its session
        // never took: the session may be gone.
        let before = state.posts.len();
        state.posts.retain(|p| {
            !p.closed_at.as_deref().and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok()).is_some_and(|at| now - at.with_timezone(&chrono::Utc) > KEEP)
        });
        if changed || state.posts.len() != before {
            save_state(&self.state_path, &state);
        }
    }

    /// Whether the route's calls wait: stopped, or after a failure.
    fn waits(&self, state: &State, route: &str, calls: &Calls) -> bool {
        calls.failed.contains(route)
            || state.routes.get(route).and_then(|r| r.error.as_ref()).is_some_and(|e| e.stopped)
            || self.retry_at.get(route).is_some_and(|at| Instant::now() < *at)
    }

    fn fail(&mut self, state: &mut State, route: &str, error: CallError, calls: &mut Calls, now: chrono::DateTime<chrono::Utc>) {
        calls.failed.insert(route.to_string());
        let Some(entry) = state.routes.get_mut(route) else { return };
        let count = entry.error.as_ref().map_or(0, |f| f.count) + 1;
        let stopped = matches!(error, CallError::Hung(_)) || count >= STOP_AFTER;
        log::warn!("slack asks, route {}: {}", route, error.message());
        log_line(&self.state_path, &format!("route {} call failed{}: {}", route, if stopped { ", stopped" } else { "" }, error.message()));
        entry.error = Some(CallFailure { at: now.to_rfc3339(), message: error.message().to_string(), count, stopped });
        save_state(&self.state_path, state);
        self.retry_at.insert(route.to_string(), Instant::now() + BACKOFF);
    }

    fn repos(&mut self, session: &str) -> Vec<String> {
        if let Some((at, repos)) = self.repos.get(session) {
            if at.elapsed() < REPOS_FOR {
                return repos.clone();
            }
        }
        let repos = repos_of(Path::new(session));
        self.repos.insert(session.to_string(), (Instant::now(), repos.clone()));
        repos
    }

    fn pass(&mut self, state: &mut State, host: &dyn Host, calls: &mut Calls, now: chrono::DateTime<chrono::Utc>) {
        let hosted: Vec<String> = host.sessions();
        let mut route_of: HashMap<String, Option<SlackRoute>> = HashMap::new();
        for session in &hosted {
            let name = host.name(session);
            let effort = host.effort(session);
            let repos = self.repos(session);
            let facts = SessionFacts { dir: session, name: &name, effort: effort.as_deref(), repos: &repos };
            route_of.insert(session.clone(), route_for(&self.routes, &facts).cloned());
        }
        host.show_routes(
            route_of
                .iter()
                .map(|(s, r)| (s.clone(), r.as_ref().map(SlackRoute::label).unwrap_or_else(|| "none".to_string())))
                .collect(),
        );
        let mut sessions: BTreeSet<String> = hosted.iter().cloned().collect();
        sessions.extend(state.posts.iter().filter(|p| !p.finished()).map(|p| p.session.clone()));
        for session in sessions {
            let dir = PathBuf::from(&session);
            // A file that does not parse is left alone, not read as empty.
            let Ok(asks) = asks::load_for_update(&dir) else { continue };
            let name = host.name(&session);
            if let Some(route) = route_of.get(&session).cloned().flatten() {
                self.post_new(state, &session, &name, &asks, &route, calls, now);
            }
            for index in 0..state.posts.len() {
                if state.posts[index].session != session || state.posts[index].finished() {
                    continue;
                }
                let ask = asks.iter().find(|a| a.id == state.posts[index].ask).cloned();
                let route = state.posts[index].route_in(&self.routes).cloned();
                let usable = route.as_ref().filter(|r| !self.waits(state, &r.name, calls));
                match self.follow(state, index, &dir, ask, &name, usable, host, now) {
                    Ok(true) => {
                        if let Some(route) = usable {
                            calls.ok.insert(route.name.clone());
                        }
                    }
                    Ok(false) => {}
                    Err(e) => {
                        if let Some(route) = usable {
                            self.fail(state, &route.name, e, calls, now);
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn post_new(&mut self, state: &mut State, session: &str, name: &str, asks: &[Ask], route: &SlackRoute, calls: &mut Calls, now: chrono::DateTime<chrono::Utc>) {
        let since = state
            .routes
            .get(&route.name)
            .and_then(|r| chrono::DateTime::parse_from_rfc3339(&r.since).ok())
            .map(|d| d.with_timezone(&chrono::Utc))
            .unwrap_or(now);
        for ask in asks {
            let new = ask.is_open()
                && matches!(ask.kind, AskKind::Decision | AskKind::Action)
                && chrono::DateTime::parse_from_rfc3339(&ask.created_at).is_ok_and(|at| at.with_timezone(&chrono::Utc) >= since)
                && !state.posts.iter().any(|p| p.session == session && p.ask == ask.id);
            if !new || self.waits(state, &route.name, calls) {
                continue;
            }
            let text = open_text(ask, name, &route.owner);
            match self.slack.post(&Target::from(route), &text) {
                Ok(posted) => {
                    calls.ok.insert(route.name.clone());
                    log_line(&self.state_path, &format!("posted {} {} from {} to route {} as {}", ask.kind.noun(), ask.id, session, route.name, posted.ts));
                    state.posts.push(Post {
                        session: session.to_string(),
                        ask: ask.id.clone(),
                        kind: ask.kind,
                        route: route.name.clone(),
                        profile: route.profile.clone(),
                        channel: route.channel.clone(),
                        owner: route.owner.clone(),
                        ts: posted.ts.clone(),
                        permalink: posted.permalink,
                        posted_at: now.to_rfc3339(),
                        shown: digest(&text),
                        seen: Some(posted.ts),
                        closed: false,
                        closed_at: None,
                        acknowledge: false,
                        deliver: None,
                    });
                    save_state(&self.state_path, state);
                }
                Err(e) => self.fail(state, &route.name, e, calls, now),
            }
        }
    }

    /// Bring one post up to date with its item. Without a usable route only
    /// what needs no call is done: sending a recorded answer to its session.
    /// Returns whether a call was made.
    #[allow(clippy::too_many_arguments)]
    fn follow(
        &mut self,
        state: &mut State,
        index: usize,
        dir: &Path,
        mut ask: Option<Ask>,
        name: &str,
        route: Option<&SlackRoute>,
        host: &dyn Host,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<bool, CallError> {
        let post = state.posts[index].clone();
        let mut called = false;
        if let Some(route) = route {
            let to = post.target();
            if let Some(open) = ask.as_ref().filter(|a| a.is_open() && !post.closed) {
                if self.due(&post, now) {
                    called = true;
                    let answered = self.read_thread(state, index, dir, open, &to)?;
                    save_state(&self.state_path, state);
                    if let Some(answered) = answered {
                        ask = Some(answered);
                        host.changed();
                    }
                }
            }
            let closed = ask.as_ref().is_none_or(|a| !a.is_open());
            let text = match ask.as_ref().filter(|a| a.is_open()) {
                Some(open) => open_text(open, name, &route.owner),
                None => closed_text(ask.as_ref(), post.kind, name),
            };
            if digest(&text) != state.posts[index].shown && !post.closed {
                called = true;
                self.slack.update(&to, &post.ts, &text)?;
                state.posts[index].shown = digest(&text);
                save_state(&self.state_path, state);
            }
            if closed && !state.posts[index].closed {
                state.posts[index].closed = true;
                state.posts[index].closed_at = Some(now.to_rfc3339());
                save_state(&self.state_path, state);
            }
            if state.posts[index].acknowledge {
                called = true;
                self.slack.reply(&to, &post.ts, &format!("Recorded for {}.", escape(name)))?;
                state.posts[index].acknowledge = false;
                save_state(&self.state_path, state);
            }
        }
        if let Some(message) = state.posts[index].deliver.clone() {
            if host.waits_for_input(&post.session) {
                host.send(&post.session, &message);
                log_line(&self.state_path, &format!("sent the answer to {} {} to {}", post.kind.noun(), post.ask, post.session));
                state.posts[index].deliver = None;
                save_state(&self.state_path, state);
            }
        }
        Ok(called)
    }

    fn due(&mut self, post: &Post, now: chrono::DateTime<chrono::Utc>) -> bool {
        let recent = chrono::DateTime::parse_from_rfc3339(&post.posted_at).is_ok_and(|at| now - at.with_timezone(&chrono::Utc) < RECENT);
        let every = if recent { POLL_RECENT } else { POLL_LATER };
        let key = (post.session.clone(), post.ask.clone());
        if self.polled.get(&key).is_some_and(|at| at.elapsed() < every) {
            return false;
        }
        self.polled.insert(key, Instant::now());
        true
    }

    /// Read the thread for the owner's answer and record the first one.
    /// Returns the item as recorded.
    fn read_thread(&mut self, state: &mut State, index: usize, dir: &Path, ask: &Ask, to: &Target) -> Result<Option<Ask>, CallError> {
        let post = state.posts[index].clone();
        let mut replies: Vec<Reply> = self
            .slack
            .replies(to, &post.ts, post.seen.as_deref())?
            .into_iter()
            .filter(|r| r.ts != post.ts && post.seen.as_deref().is_none_or(|seen| newer(&r.ts, seen)))
            .collect();
        replies.sort_by_key(|r| ts_key(&r.ts));
        for reply in replies {
            state.posts[index].seen = Some(reply.ts.clone());
            if reply.user != post.owner {
                log_line(&self.state_path, &format!("ignored a reply from {} on {} {} in {}", reply.user, ask.kind.noun(), ask.id, post.session));
                continue;
            }
            let answer = match ask.kind {
                AskKind::Decision => pick(ask, &reply.text),
                _ if says_done(&reply.text) => String::new(),
                _ => {
                    log_line(&self.state_path, &format!("a reply on action {} in {} does not say done", ask.id, post.session));
                    continue;
                }
            };
            let link = self.slack.permalink(to, &reply.ts)?;
            return Ok(self.record(state, index, dir, ask, &answer, &link));
        }
        if ask.kind == AskKind::Action {
            let checked = self.slack.reactions(to, &post.ts)?.into_iter().any(|(name, user)| user == post.owner && CHECK_MARKS.contains(&name.as_str()));
            if checked {
                let link = match &post.permalink {
                    Some(link) => link.clone(),
                    None => self.slack.permalink(to, &post.ts)?,
                };
                return Ok(self.record(state, index, dir, ask, "", &link));
            }
        }
        Ok(None)
    }

    fn record(&self, state: &mut State, index: usize, dir: &Path, ask: &Ask, answer: &str, link: &str) -> Option<Ask> {
        let source = format!("slack:{} {}", state.posts[index].owner, link);
        let recorded = asks::update(dir, &ask.id, |a| {
            if !a.is_open() {
                return Err("closed meanwhile".into());
            }
            a.close(AskStatus::Done, Some(answer), "slack");
            a.source = Some(source.clone());
            Ok(())
        });
        match recorded {
            Ok(recorded) => {
                log_line(&self.state_path, &format!("recorded {} {} in {} from {}", ask.kind.noun(), ask.id, state.posts[index].session, link));
                state.posts[index].acknowledge = true;
                state.posts[index].deliver = Some(recorded.message());
                Some(recorded)
            }
            // Answered or removed elsewhere since it was read: the message
            // follows that instead.
            Err(e) => {
                log_line(&self.state_path, &format!("not recording {} {}: {}", ask.kind.noun(), ask.id, e));
                None
            }
        }
    }
}

/// A Slack ts (`<seconds>.<microseconds>`) in order: compared as numbers, not
/// as floats, which would round the microseconds away.
fn ts_key(ts: &str) -> (u64, u64) {
    let (secs, micros) = ts.split_once('.').unwrap_or((ts, "0"));
    (secs.parse().unwrap_or(0), micros.parse().unwrap_or(0))
}

fn newer(ts: &str, than: &str) -> bool {
    ts_key(ts) > ts_key(than)
}

// --- slck ----------------------------------------------------------------------

/// Slack through `slck --profile <profile>`.
pub struct Slck;

impl Slck {
    fn run(&self, to: &Target, args: &[&str], stdin: Option<&str>) -> Result<String, CallError> {
        use std::io::{Read, Write};
        use std::os::unix::process::CommandExt;
        let mut child = std::process::Command::new("slck")
            .args(["--profile", &to.profile, "--no-color"])
            .args(args)
            .process_group(0)
            .stdin(if stdin.is_some() { std::process::Stdio::piped() } else { std::process::Stdio::null() })
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| CallError::Failed(format!("starting slck: {}", e)))?;
        if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
            let _ = pipe.write_all(text.as_bytes());
        }
        let drain = |pipe: Option<Box<dyn Read + Send>>| {
            std::thread::spawn(move || {
                let mut text = String::new();
                if let Some(mut pipe) = pipe {
                    let _ = pipe.read_to_string(&mut text);
                }
                text
            })
        };
        let stdout = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
        let stderr = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| CallError::Failed(e.to_string()))? {
                break status;
            }
            if started.elapsed() > CALL_TIMEOUT {
                unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
                let _ = child.kill();
                let _ = child.wait();
                return Err(CallError::Hung(format!(
                    "slck {} did not answer within {}s; it may be waiting on a keychain prompt",
                    args.iter().take(2).copied().collect::<Vec<_>>().join(" "),
                    CALL_TIMEOUT.as_secs()
                )));
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let out = stdout.join().unwrap_or_default();
        let err = stderr.join().unwrap_or_default();
        // A pause between calls, so a burst never runs into Slack's limits.
        std::thread::sleep(Duration::from_secs(1));
        if status.success() {
            Ok(out)
        } else {
            let detail = if err.trim().is_empty() { out } else { err };
            Err(CallError::Failed(format!(
                "slck {} exited with {}: {}",
                args.iter().take(2).copied().collect::<Vec<_>>().join(" "),
                status.code().unwrap_or(-1),
                crate::summary::truncate_chars(detail.trim(), 300)
            )))
        }
    }
}

impl Slack for Slck {
    fn post(&self, to: &Target, text: &str) -> Result<Posted, CallError> {
        let out = self.run(to, &["messages", "send", &to.channel, "-", "--no-unfurl", "--permalink"], Some(text))?;
        parse_sent(&out).ok_or_else(|| CallError::Failed(format!("slck messages send printed no ts: {}", out.trim())))
    }

    fn update(&self, to: &Target, ts: &str, text: &str) -> Result<(), CallError> {
        self.run(to, &["messages", "update", &to.channel, ts, text, "--no-unfurl"], None).map(|_| ())
    }

    fn reply(&self, to: &Target, ts: &str, text: &str) -> Result<(), CallError> {
        self.run(to, &["messages", "send", &to.channel, "-", "--thread", ts, "--no-unfurl"], Some(text)).map(|_| ())
    }

    fn replies(&self, to: &Target, ts: &str, since: Option<&str>) -> Result<Vec<Reply>, CallError> {
        let mut args = vec!["messages", "thread", &to.channel, ts, "-o", "table"];
        if let Some(since) = since {
            args.extend(["--since", since]);
        }
        Ok(parse_thread(&self.run(to, &args, None)?))
    }

    fn reactions(&self, to: &Target, ts: &str) -> Result<Vec<(String, String)>, CallError> {
        Ok(parse_reactions(&self.run(to, &["messages", "reactions", &to.channel, ts, "-o", "table"], None)?))
    }

    fn permalink(&self, to: &Target, ts: &str) -> Result<String, CallError> {
        let out = self.run(to, &["messages", "permalink", &to.channel, ts], None)?;
        out.lines()
            .map(str::trim)
            .find(|l| l.starts_with("http"))
            .map(str::to_string)
            .ok_or_else(|| CallError::Failed(format!("slck messages permalink printed no link: {}", out.trim())))
    }
}

/// `Message sent (ts: <ts>)`, then the permalink with `--permalink`.
pub fn parse_sent(out: &str) -> Option<Posted> {
    let ts = out.lines().find_map(|l| l.trim().strip_prefix("Message sent (ts: ")?.strip_suffix(')').map(str::to_string))?;
    let permalink = out.lines().map(str::trim).find(|l| l.starts_with("http")).map(str::to_string);
    Some(Posted { ts, permalink })
}

/// `messages thread -o table`: a `TS | USER_ID | USER | TEXT` header, then
/// one row per message. A cell holds no `|` (slck writes it as `¦`), so the
/// row splits on the separators.
pub fn parse_thread(out: &str) -> Vec<Reply> {
    out.lines()
        .filter(|l| !l.starts_with("TS | "))
        .filter_map(|line| {
            let mut cells = line.splitn(4, " | ");
            let ts = cells.next()?.trim();
            let user = cells.next()?.trim();
            let _name = cells.next()?;
            let text = cells.next().unwrap_or("").trim();
            ts.split_once('.')?.0.parse::<u64>().ok()?;
            Some(Reply { ts: ts.to_string(), user: user.to_string(), text: text.to_string() })
        })
        .collect()
}

/// `messages reactions -o table`: `REACTION | COUNT | USER_ID | USER` rows.
pub fn parse_reactions(out: &str) -> Vec<(String, String)> {
    out.lines()
        .filter(|l| !l.starts_with("REACTION | "))
        .filter_map(|line| {
            let cells: Vec<&str> = line.splitn(4, " | ").map(str::trim).collect();
            (cells.len() == 4 && cells[2] != "-").then(|| (cells[0].to_string(), cells[2].to_string()))
        })
        .collect()
}

// --- CLI -----------------------------------------------------------------------

#[derive(clap::Subcommand, Debug)]
pub enum SlackCommands {
    /// Show the session's route: the Slack workspace and channel its decisions and actions go to, or none
    Route {
        #[arg(long)]
        dir: Option<String>,
    },
    /// Show every route, what is posted and waiting, and each route's last error
    Status,
    /// Start a route's calls again after they stopped on an error (every route without --route)
    Resume {
        #[arg(long)]
        route: Option<String>,
    },
}

/// The route of the session in `dir`, as the window finds it.
pub fn route_of_dir(dir: &Path, effort: Option<&str>) -> Option<SlackRoute> {
    let routes = super::config::get_slack_routes();
    let key = crate::gui::hub::session_key(&dir.to_string_lossy());
    let name = super::session::read_session(Path::new(&key)).map(|d| d.name).unwrap_or_default();
    let repos = repos_of(Path::new(&key));
    route_for(&routes, &SessionFacts { dir: &key, name: &name, effort, repos: &repos }).cloned()
}

pub fn run_command(command: SlackCommands, effort: impl FnOnce(&Path) -> Option<String>) -> i32 {
    let path = state_path();
    match command {
        SlackCommands::Route { dir } => {
            let dir = dir.map(PathBuf::from).unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
            if super::config::get_slack_routes().is_empty() {
                println!("Slack: none (config.yaml sets no slack_asks routes)");
                return 0;
            }
            match route_of_dir(&dir, effort(&dir).as_deref()) {
                Some(route) => {
                    println!("Slack: {}", route.label());
                    println!("  route {}: slck profile {}, channel {}, answers from {} only", route.name, route.profile, route.channel, route.owner);
                }
                None => println!("Slack: none"),
            }
            0
        }
        SlackCommands::Status => {
            let routes = super::config::get_slack_routes();
            let state = load_state(&path);
            if routes.is_empty() {
                println!("Off: config.yaml sets no slack_asks routes.");
            }
            for route in &routes {
                println!(
                    "{}{}: {} (slck profile {}, channel {}, answers from {})",
                    route.name,
                    if route.default { " (default)" } else { "" },
                    route.label(),
                    route.profile,
                    route.channel,
                    route.owner
                );
                let Some(entry) = state.routes.get(&route.name) else {
                    println!("  starts once the window reads it");
                    continue;
                };
                println!("  posting items raised since {}", entry.since);
                if let Some(error) = &entry.error {
                    println!("  {} {}: {}", if error.stopped { "stopped on" } else { "last error" }, error.at, error.message);
                    if error.stopped {
                        println!("  `twapp slack resume --route {}` once the cause is cleared", route.name);
                    }
                }
            }
            let open: Vec<&Post> = state.posts.iter().filter(|p| !p.closed || p.deliver.is_some()).collect();
            if !open.is_empty() {
                println!("Open in Slack or waiting to reach their session:");
            }
            for post in open {
                println!(
                    "  {} {} in {} by route {}{}: {}",
                    post.kind.noun(),
                    post.ask,
                    post.session,
                    post.route,
                    if post.deliver.is_some() { ", answer waiting for the session" } else { "" },
                    post.permalink.as_deref().unwrap_or(&post.ts)
                );
            }
            0
        }
        SlackCommands::Resume { route } => {
            let mut state = load_state(&path);
            let mut resumed = Vec::new();
            for (name, entry) in state.routes.iter_mut() {
                if route.as_deref().is_none_or(|r| r == name) && entry.error.take().is_some() {
                    resumed.push(name.clone());
                }
            }
            if resumed.is_empty() {
                println!("Nothing to resume.");
            } else {
                save_state(&path, &state);
                println!("Calls start again within a minute: {}.", resumed.join(", "));
            }
            0
        }
    }
}

#[cfg(test)]
mod tests;
