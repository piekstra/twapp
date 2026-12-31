//! Decisions and approval requests in Slack. `slack_asks.routes` in `config.yaml`
//! route sessions to Slack: each route names a workspace (through a `slck`
//! profile), a channel and its owner's user id, and matches sessions by
//! effort, repository, directory or name; a `default: true` route catches
//! the rest, and without one an unmatched session has no Slack.
//!
//! The window posts each decision and approval request a session raises, once the
//! session's route exists, to that route's channel only. It takes the
//! owner's first reply in the message's thread as a decision's answer, or the owner's first click on one of
//! the card's buttons while the route's slck listener takes clicks, records
//! it as an answer given in the window is, sends it to the session, and
//! keeps the message current when the item is answered, done or dropped
//! anywhere else. While the item is open its attached pictures are uploaded
//! for the card to show, and its other files into the card's thread, one
//! file per pass and only from the copies `add --attach` made for that item;
//! a failed upload is retried on its own and never stops the route.
//!
//! An answered item's thread is read for `LATE_FOR` more, and each later
//! reply by the owner goes to the session as a note on that item
//! (`read_late`). It never reopens, changes or approves anything.
//!
//! An approval request (`cli::approvals`) is approved only by the owner's
//! click on Approve, on a card showing its whole command; a reply denies it,
//! with what to change. Actions are for the user at their Mac, so they stay
//! in the window; one posted by a release that posted them is followed until
//! it closes.
//!
//! An answer counts only on the route the item was posted on: a reply or a
//! click by that route's owner, on the message twapp posted, read with that
//! route's profile in its channel. A reply or click from anyone else is
//! logged and left. A post whose route was removed or changed is no longer
//! read.
//!
//! A decision may ask teammates from the route's `people:` (`decision add
//! --ask`): it is posted at once even with `when: away`, its card mentions
//! them instead of the owner, and their replies and clicks count as the
//! owner's do, later replies included. The answer's source names who gave
//! it, and `Ask::message` tells the session it is that teammate's answer to
//! that question only.
//!
//! Every call goes through `slck --profile <profile>`, whose keychain entry
//! holds the bot token. A call that does not return within `CALL_TIMEOUT`
//! may be waiting on a keychain prompt nobody is there to answer, and a send
//! that hung or printed no ts may have posted anyway, so either stops the
//! route at once rather than raise prompt after prompt or post twice. A
//! credential, channel or permission error stops it after three in a row.
//! Any other failure (the network, a rate limit) is retried on a growing
//! wait, up to 30 minutes. `twapp slack resume`, or a change to the route,
//! starts a stopped route again; other routes carry on meanwhile. A route
//! stopped by a call that hung and can be made again also starts by itself
//! once another route's call on the same profile works (`restart_hung`).
//!
//! State lives in `~/.local/state/twapp/slack/` (owner-only): `state.json`
//! (each route's start and last error, the posts, and sends not yet
//! confirmed), `slack.log` (every post, answer and ignored reply), and
//! `resume.json`, where `twapp slack resume` leaves its request for the
//! window, which alone writes `state.json`, and `bump/`, one file for each
//! `twapp decision bump` until its reminder is posted.

use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::approvals;
use super::asks::{self, Ask, AskKind, AskStatus, LaterReply};
use super::config::{SlackFollowUps, SlackRoute, SlackWhen};
use super::presence::{Away, Signals};

pub mod clicks;
pub(crate) mod links;
mod loose;
pub(crate) mod markdown;
pub mod requests;

/// What an error says when `slck` itself could not be run.
const NOT_STARTED: &str = "starting slck";
/// How long one `slck` call may take before it counts as hung.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the upload of one file may take: a minute, and a second for
/// each 128 KiB (1 Mbit/s), so 20 MB gets about three and a half minutes.
fn upload_timeout(bytes: u64) -> Duration {
    Duration::from_secs(60 + bytes / (128 * 1024))
}
/// How many passes in a row Slack may refuse a card's new pictures (one
/// still being processed, say), and how many picture uploads in a row may
/// fail, before those pictures go into the thread instead.
const PICTURE_TRIES: u32 = 3;
/// How long a failed upload waits before it is tried again.
const ATTACH_RETRY: Duration = Duration::from_secs(10 * 60);
/// How often a posted item's thread is read: each minute for a day, then
/// every five minutes.
const POLL_RECENT: Duration = Duration::from_secs(60);
const POLL_LATER: Duration = Duration::from_secs(5 * 60);
const RECENT: chrono::Duration = chrono::Duration::days(1);
/// How many threads one pass reads, the longest unread first, and how many
/// cards it posts or edits for open decisions: the rest wait for the next
/// pass, so a new approval request never waits behind all of them.
const READS_PER_PASS: usize = 5;
const CARDS_PER_PASS: u32 = 5;
/// How long an answered item's thread is still read for later replies, and
/// how often: sooner in the first hour, when the reason for an answer tends
/// to follow it.
const LATE_FOR: chrono::Duration = chrono::Duration::hours(48);
const LATE_FIRST: chrono::Duration = chrono::Duration::hours(1);
const POLL_LATE_FIRST: Duration = Duration::from_secs(2 * 60);
const POLL_LATE: Duration = Duration::from_secs(10 * 60);
/// How many of a pass's reads go to answered items at most, after the open
/// ones; they never bring the next pass forward.
const LATE_READS_PER_PASS: usize = READS_PER_PASS;
/// How long a decision's answer waits after the owner's newest reply in its
/// thread, so a thought written in two or three replies goes as one answer.
const GATHER_FOR: chrono::Duration = chrono::Duration::seconds(90);
/// How often a thread whose answer is being gathered is read.
const GATHER_POLL: Duration = Duration::from_secs(15);
/// How long a route's clicks may be unreadable before its cards lose their
/// buttons: a listener that reconnects, or a window that started before
/// `slck` could be found, does not edit every open card twice.
const LISTENER_GRACE: chrono::Duration = chrono::Duration::seconds(60);
/// After a failed call, the first wait before the route's next one; it
/// doubles with each failure in a row, up to `BACKOFF_MOST`.
const BACKOFF: Duration = Duration::from_secs(60);
/// Calls in a row that may hang before a route stays stopped although its
/// profile works elsewhere: about half an hour of waits.
const HUNG_TRIES: u32 = 6;
const BACKOFF_MOST: Duration = Duration::from_secs(30 * 60);
/// Credential, channel or permission errors in a row that stop a route.
const STOP_AFTER: u32 = 3;
/// How long a closed post is kept.
const KEEP: chrono::Duration = chrono::Duration::days(30);
/// How long a post that cannot be followed (its session's asks do not
/// parse, or its route is gone) is kept.
const KEEP_STUCK: chrono::Duration = chrono::Duration::days(7);
/// How long a session's repositories are kept before they are read again.
const REPOS_FOR: Duration = Duration::from_secs(10 * 60);
const CONTEXT_CHARS: usize = 2000;
/// A context longer than this shows its first paragraph on the card and the
/// whole of it in the card's thread.
const FOLD_CHARS: usize = 400;
/// Reactions that mark an action done.
const CHECK_MARKS: &[&str] = &["white_check_mark", "heavy_check_mark", "ballot_box_with_check"];
/// How long a choice that asks for words (`wants_words`) waits for them
/// before it goes on alone.
const HOLD_FOR: chrono::Duration = chrono::Duration::minutes(10);
/// How often a route's channel is read for the owner's own posts.
const CHANNEL_EVERY: Duration = Duration::from_secs(60);
/// How long a post in the channel that twapp asked about waits for the
/// owner to say which card it is for.
const LOOSE_FOR: chrono::Duration = chrono::Duration::hours(48);
/// How many cards such a question offers, newest first.
const LOOSE_OFFERS: usize = 5;

// --- State ---------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub routes: BTreeMap<String, RouteState>,
    #[serde(default)]
    pub posts: Vec<Post>,
    /// Sends begun and not confirmed. One left from an earlier pass may have
    /// posted, so its item is not posted again until the route is resumed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sending: Vec<Sending>,
    /// The owner's own posts in a route's channel, outside any card's
    /// thread, that twapp asked about: which card each is for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loose: Vec<Loose>,
}

/// A post by the owner in a route's channel, not in a card's thread, whose
/// card twapp asked about in its thread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Loose {
    pub route: String,
    pub ts: String,
    pub text: String,
    pub link: String,
    pub at: String,
    /// The cards offered, by their ts, in the order numbered.
    pub offered: Vec<String>,
    /// The newest reply in its thread read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<String>,
}

/// A choice that asks for words (`wants_words`), taken from a click and
/// held until the owner's words come or `HOLD_FOR` ends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Held {
    pub answer: String,
    pub user: String,
    pub link: String,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sending {
    pub session: String,
    pub ask: String,
    pub route: String,
    pub at: String,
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
    /// When the route's listener last took no clicks. Slack does not send
    /// those again, so cards open then say so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<Gap>,
    /// The newest top-level post read in its channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_until: Option<String>,
}

/// A time without a listener, as far as twapp saw it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gap {
    pub from: String,
    /// None while it lasts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Only `slck` could not be run, as right after a login, so the listener
    /// may have kept every click.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsure: bool,
}

impl RouteState {
    /// `ok`, `failing` (calls fail and are retried) or `stopped` (until
    /// `twapp slack resume`).
    pub fn condition(&self) -> &'static str {
        match &self.error {
            None => "ok",
            Some(e) if e.stopped => "stopped",
            Some(_) => "failing",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallFailure {
    pub at: String,
    pub message: String,
    /// Failed calls in a row.
    pub count: u32,
    /// Calls stopped on it until `twapp slack resume` or new settings.
    pub stopped: bool,
    /// It stopped because a call that may be made again did not answer: a
    /// later call that works on its profile shows no keychain prompt holds
    /// it, and starts it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hung: bool,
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
    /// When the item was first seen answered: an approved command that still
    /// runs keeps its card open (`closed`) to show its result, but waits for
    /// no answer, so a follow-up can go in its thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<String>,
    /// An answer was taken from the thread and the thread is not yet told.
    #[serde(default)]
    pub acknowledge: bool,
    /// The message telling the session the answer, until it is sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deliver: Option<String>,
    /// The newest button click handled (its action_ts).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clicks_seen: Option<String>,
    /// Why its answer could not be recorded, until it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The item's title, for its card once the item is removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The session's name and effort when it was posted, which its card
    /// keeps: the window's view of a session changes (it closes, its effort
    /// moves) without the item changing. None for a post from before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<PostedFrom>,
    /// Since when it cannot be followed: its session's asks do not parse,
    /// or its route was removed or changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stuck_since: Option<String>,
    /// The item's files uploaded into the thread, each as
    /// `<path>|<size>|<modified>`, so a file changed since is uploaded again;
    /// `<path>|missing` for one gone before its upload.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attached: Vec<String>,
    /// Files whose upload started and did not confirm, keyed as in
    /// `attached`: recorded before the call, so a window that quits during
    /// it, or a call that hangs, leaves them here instead of uploading them
    /// again. The card says they may be in the thread.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attaching: Vec<String>,
    /// Why the item's files could not be uploaded; tried again after
    /// `ATTACH_RETRY`, without holding up the route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attach_error: Option<String>,
    /// Pictures shown on the card itself: each file's key (as in
    /// `attached`) and the id of its upload, shared nowhere (`slck files
    /// upload`), that the card's image block shows.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub pictures: std::collections::BTreeMap<String, String>,
    /// Pictures that go into the thread instead: Slack would not show them
    /// on the card, their upload kept failing, or slck cannot upload
    /// without posting.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_on_card: Vec<String>,
    /// The file ids the card showed the last time Slack took it, so a
    /// refusal sends only the pictures it never showed into the thread.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shown_pictures: Vec<String>,
    /// How many passes in a row Slack took the card only without its new
    /// pictures.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub picture_refusals: u32,
    /// How many picture uploads in a row failed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub picture_failures: u32,
    /// Whether an answer given in Slack was taken up from the session's
    /// asks, to be sent to the session: once.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub taken: bool,
    /// Where the whole of a long command stands; its card shows the start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole: Option<Whole>,
    /// Where the whole of a long context stands; its card shows the first
    /// paragraph.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole_context: Option<Whole>,
    /// The ts of the card whose thread it was posted in, as a follow-up of an
    /// item from the same session answered shortly before (`follows`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// The owner's replies after the answer, until each is kept on the item,
    /// acknowledged and sent to the session.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub late: Vec<Late>,
    /// Its message is gone from Slack, so its thread is not read again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
    /// The Slack user ids of the teammates the decision asks, whose replies
    /// and clicks answer it as the owner's do; kept as the item last said.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asked: Vec<String>,
    /// A choice that asks for words, waiting for them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<Held>,
    /// How many reminders the route's `remind:` posted in its thread.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub reminders: u32,
    /// When the last reminder, the route's or `decision bump`'s, was posted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reminded_at: Option<String>,
    /// The text of each reminder posted in its thread, so twapp knows them
    /// there as its own and not as an answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reminded: Vec<String>,
}

impl Post {
    /// Whether its card still waits for an answer: open, and not answered
    /// (an approved command still running keeps it open but answered).
    fn waits_for_answer(&self) -> bool {
        !self.closed && self.answered_at.is_none()
    }

    /// When it was answered, or closed for a post from before `answered_at`.
    fn answered(&self) -> Option<chrono::DateTime<chrono::FixedOffset>> {
        self.answered_at.as_deref().or(self.closed_at.as_deref()).and_then(|c| chrono::DateTime::parse_from_rfc3339(c).ok())
    }

    /// The ts of the thread its replies are in: its own, or the card's it was
    /// posted under.
    fn root(&self) -> &str {
        self.thread.as_deref().unwrap_or(&self.ts)
    }
}

/// How long after a session's card closed (answered anywhere, or its approved
/// command ended) a new item from it goes into that card's thread instead of
/// the channel.
const FOLLOW_UP_MINUTES: i64 = 60;

/// How long before a card closed a new item may have been made and still
/// follow it: the item's time and the close come from different clocks.
const FOLLOW_UP_SKEW_MINUTES: i64 = 1;

/// How `twapp slack status` shows a route's `follow_ups:`: the value as
/// `config.yaml` writes it, what it does, and a value it ignored.
fn follow_ups_label(route: &SlackRoute) -> String {
    let what = match route.follow_ups {
        SlackFollowUps::Separate => "every item its own post",
        SlackFollowUps::Approvals => "an approval asked again follows the earlier approval's thread",
        SlackFollowUps::All => "any item follows the earlier card's thread",
    };
    let shown = format!("follow_ups: {} ({})", route.follow_ups.as_str(), what);
    match &route.invalid_follow_ups {
        Some(bad) => format!("{}; ignored '{}' (use separate, approvals or all)", shown, bad),
        None => shown,
    }
}

/// The thread a new item from `session` on `route` goes in, as the route's
/// `follow_ups:` allows: that of the session's latest card there that closed
/// at most `FOLLOW_UP_MINUTES` before the item was made, so a command asked
/// again after a denial stays with what it follows. With `separate`, the
/// default, none: every item is a post of its own. With `approvals`, only an
/// approval request, under an approval card.
fn follows(state: &State, session: &str, route: &SlackRoute, kind: AskKind, created: &str) -> Option<String> {
    let only_approvals = match route.follow_ups {
        SlackFollowUps::Separate => return None,
        SlackFollowUps::Approvals if kind != AskKind::Approval => return None,
        SlackFollowUps::Approvals => true,
        SlackFollowUps::All => false,
    };
    let created = chrono::DateTime::parse_from_rfc3339(created).ok()?;
    state
        .posts
        .iter()
        .filter(|p| p.session == session && p.route == route.name && p.channel == route.channel && !p.gone && (!only_approvals || p.kind == AskKind::Approval))
        .filter(|p| {
            p.answered().is_some_and(|c| {
                let gap = created - c;
                gap >= -chrono::Duration::minutes(FOLLOW_UP_SKEW_MINUTES) && gap <= chrono::Duration::minutes(FOLLOW_UP_MINUTES)
            })
        })
        .max_by_key(|p| ts_key(&p.ts))
        // Replies are split by position, so a thread takes a new card only
        // while none in it waits for an answer.
        .filter(|last| !state.posts.iter().any(|p| same_thread(p, last) && !p.gone && p.waits_for_answer()))
        .map(|p| p.root().to_string())
}

/// Whether Slack says the message a call names was deleted.
/// Slack refused a reaction the message already has from this bot: as good
/// as added. Matched here, where slck's errors are read.
fn already_reacted(e: &CallError) -> bool {
    matches!(e, CallError::Failed(m) if m.contains("already_reacted"))
}

fn is_gone(e: &CallError) -> bool {
    matches!(e, CallError::Failed(m) if m.contains("thread_not_found") || m.contains("message_not_found"))
}

/// Whether a reply opens with a mention, which slck shows as `@Name` (or
/// `<@U...>` when it cannot name the user): the
/// owner asking someone in the thread, such as a teammate who knows the
/// answer, rather than answering.
fn addresses_someone(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with('@') || text.starts_with("<@")
}

/// Whether two cards are in one Slack thread.
fn same_thread(a: &Post, b: &Post) -> bool {
    a.channel == b.channel && a.root() == b.root()
}

/// Whether a reply at `ts` in `post`'s thread is `post`'s: newer than it and
/// than what was read of it, and older than the next card in the thread
/// (`until`).
fn owns_reply(post: &Post, until: Option<&str>, ts: &str) -> bool {
    newer(ts, &post.ts) && until.is_none_or(|u| newer(u, ts)) && post.seen.as_deref().is_none_or(|seen| newer(ts, seen))
}

/// The ts of the next card posted in the same thread as `post`: replies from
/// then on are that card's.
fn next_in_thread(state: &State, post: &Post) -> Option<String> {
    state
        .posts
        .iter()
        .filter(|p| same_thread(p, post) && newer(&p.ts, &post.ts))
        .min_by_key(|p| ts_key(&p.ts))
        .map(|p| p.ts.clone())
}

/// A later reply on its way to the session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Late {
    #[serde(flatten)]
    pub reply: LaterReply,
    /// It is on the session's item, or there is no item to keep it on.
    #[serde(default)]
    pub kept: bool,
    /// The thread was told it was picked up.
    #[serde(default)]
    pub told: bool,
    /// The thread was told that the session does not run.
    #[serde(default)]
    pub told_kept: bool,
    #[serde(default)]
    pub sent: bool,
}

/// The whole of a command, or a context, too long for its card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Whole {
    /// In the card's thread, with a link to it when slck printed one.
    InThread(Option<String>),
    /// Sent and not confirmed: recorded before the call, so a window that
    /// quits during it, or a call that hangs, does not post it twice;
    /// `twapp slack resume` sends it again. For a command, the card gets no
    /// buttons.
    Unsure,
    /// Slack would not take it: it is read in the window, and for a command
    /// the request is answered there.
    Refused,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// The session a post came from, as its card names it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PostedFrom {
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

impl Post {
    /// The session its card names: as posted, or the window's view for a
    /// post from before twapp kept it.
    fn origin<'a>(&'a self, now: Origin<'a>) -> Origin<'a> {
        match &self.from {
            Some(from) => Origin { session: &from.session, effort: from.effort.as_deref() },
            None => now,
        }
    }

    fn finished(&self) -> bool {
        self.closed && !self.acknowledge && self.deliver.is_none()
    }

    fn key(&self) -> (String, String) {
        (self.session.clone(), self.ask.clone())
    }

    /// How long ago it was closed; none while it is open.
    fn closed_for(&self, now: chrono::DateTime<chrono::Utc>) -> Option<chrono::Duration> {
        let at = chrono::DateTime::parse_from_rfc3339(self.closed_at.as_deref()?).ok()?;
        self.closed.then(|| now - at.with_timezone(&chrono::Utc))
    }

    /// Whether it is closed and its thread is still read for later replies.
    fn watched(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        self.kind != AskKind::Action && !self.gone && self.closed_for(now).is_some_and(|age| age < LATE_FOR)
    }

    /// Whether a later reply still has to reach the session.
    fn late_waits(&self) -> bool {
        self.late.iter().any(|l| !l.sent)
    }

    fn target(&self) -> Target {
        Target { profile: self.profile.clone(), channel: self.channel.clone() }
    }

    /// Whether a reply or click by `user` answers it: the owner's, or a
    /// teammate's the decision asks.
    fn may_answer(&self, user: &str) -> bool {
        user == self.owner || (self.kind == AskKind::Decision && self.asked.iter().any(|a| a == user))
    }
}

/// The item as the route may show it: only a decision asks anyone, and
/// only people the route's `people:` lists, never its owner. The asks file
/// is the session's to write, so whom it names is checked against the
/// user's config every time.
fn as_route_allows(ask: &Ask, route: &SlackRoute) -> Ask {
    let mut ask = ask.clone();
    if ask.kind != AskKind::Decision {
        ask.asked.clear();
    }
    ask.asked.retain(|a| a.id != route.owner && route.people.iter().any(|p| p.id == a.id));
    ask
}

/// Who answered, when not the owner: a teammate the post asks.
fn teammate(ask: &Ask, owner: &str, user: &str) -> Option<asks::Asked> {
    (user != owner).then(|| asks::Asked {
        id: user.to_string(),
        name: ask.asked.iter().find(|a| a.id == user).map_or_else(|| user.to_string(), |a| a.name.clone()),
    })
}

impl Post {
    /// Whom it asks, as `as_route_allows` lets the item say.
    fn asked_ids(ask: &Ask) -> Vec<String> {
        ask.asked.iter().map(|a| a.id.clone()).collect()
    }

    /// The configured route it was posted on, while that route still has the
    /// same profile, channel and owner.
    fn route_in<'a>(&self, routes: &'a [SlackRoute]) -> Option<&'a SlackRoute> {
        routes.iter().find(|r| r.name == self.route && r.profile == self.profile && r.channel == self.channel && r.owner == self.owner)
    }
}

pub fn state_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_default().join(".local/state/twapp/slack")
}

pub fn state_path() -> PathBuf {
    state_dir().join("state.json")
}

fn log_path_for(state: &Path) -> PathBuf {
    state.with_file_name("slack.log")
}

fn bumps_dir_for(state: &Path) -> PathBuf {
    state.with_file_name("bump")
}

/// One `twapp decision bump`: the item to remind the user of now.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Bump {
    pub session: String,
    pub ask: String,
}

/// Ask the window to post a reminder in the thread of a session's item now.
/// Refused unless the item is in Slack and still open there; returns its
/// link.
pub fn request_bump(session: &str, ask: &str) -> Result<Option<String>, String> {
    request_bump_at(&state_path(), session, ask)
}

/// Each request is a file of its own, so two never overwrite each other,
/// and it stays until the window has posted its reminder (or the item
/// closed), so a window that quits first posts it once it is back.
fn request_bump_at(state: &Path, session: &str, ask: &str) -> Result<Option<String>, String> {
    let posts = read_state(state)?.posts;
    let Some(post) = posts.iter().find(|p| p.session == session && p.ask == ask) else {
        return Err(format!("{} is not in Slack: the window posts it to the session's route first (`twapp slack route` shows the route)", ask));
    };
    if post.closed {
        return Err(format!("{} is closed in Slack already", ask));
    }
    let dir = bumps_dir_for(state);
    if let Some(parent) = dir.parent() {
        private_dir(parent).map_err(|e| format!("making {}: {}", parent.display(), e))?;
    }
    private_dir(&dir).map_err(|e| format!("making {}: {}", dir.display(), e))?;
    let path = dir.join(format!("{}.json", uuid::Uuid::new_v4()));
    let bump = Bump { session: session.to_string(), ask: ask.to_string() };
    super::fsutil::write_atomic_private(&path, serde_json::to_string(&bump).unwrap_or_default()).map_err(|e| format!("saving {}: {}", path.display(), e))?;
    Ok(post.permalink.clone())
}

/// The bump requests waiting, each item with its request files. A file that
/// does not parse is logged and removed.
fn pending_bumps(state: &Path) -> HashMap<(String, String), Vec<PathBuf>> {
    let mut pending: HashMap<(String, String), Vec<PathBuf>> = HashMap::new();
    let Ok(entries) = std::fs::read_dir(bumps_dir_for(state)) else { return pending };
    for path in entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")) {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        match serde_json::from_str::<Bump>(&text) {
            Ok(bump) => pending.entry((bump.session, bump.ask)).or_default().push(path),
            Err(e) => {
                log_line(state, &format!("ignored a bump request that does not parse ({}): {}", e, crate::summary::truncate_chars(text.trim(), 200)));
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    pending
}

/// How old a post may be for the route to remind of it: one older is left to
/// the window's older group (the card's "Check these"), so a route turned on
/// over old items does not mention the user about each at once.
pub const REMIND_WITHIN: chrono::Duration = chrono::Duration::days(7);

/// How many reminder texts a post keeps to know them in its thread: more
/// than a route posts (`times` is at most 20) and bumps besides.
const REMINDERS_KEPT: usize = 30;

/// Whether the route's own reminder of this open post is due: past `after`
/// since the post and `every` since the last reminder, fewer than `times`
/// so far, the post under `REMIND_WITHIN` old, and `local` outside the quiet
/// hours.
pub fn remind_due(post: &Post, remind: &crate::cli::config::SlackRemind, now: chrono::DateTime<chrono::Utc>, local: chrono::NaiveTime) -> bool {
    let at = |t: &str| chrono::DateTime::parse_from_rfc3339(t).ok().map(|d| d.with_timezone(&chrono::Utc));
    let Some(posted) = at(&post.posted_at) else { return false };
    let first = posted + chrono::Duration::minutes(remind.after_minutes as i64);
    let next = match post.reminded_at.as_deref().and_then(at) {
        Some(last) => first.max(last + chrono::Duration::minutes(remind.every_minutes as i64)),
        None => first,
    };
    post.reminders < remind.times && now >= next && now - posted < REMIND_WITHIN && !remind.quiet_at(local)
}

/// The reminder posted in an item's thread: it mentions the owner, and the
/// teammates a decision asks, so Slack notifies them.
fn reminder(ask: &Ask, post: &Post) -> String {
    let mut people = vec![post.owner.clone()];
    people.extend(post.asked.iter().filter(|a| **a != post.owner).cloned());
    let mentions: Vec<String> = people.iter().map(|p| format!("<@{}>", p)).collect();
    let what = if ask.kind == AskKind::Approval { "Still waiting on your approval" } else { "Still waiting on this one" };
    format!("{} {}: {}", mentions.join(" "), what, escape(&crate::summary::truncate_chars(ask.title.trim(), 300)))
}

fn resume_path_for(state: &Path) -> PathBuf {
    state.with_file_name("resume.json")
}

/// The state as the CLI reads it: an error for a file that does not parse.
pub fn read_state(path: &Path) -> Result<State, String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(format!("reading {}: {}", path.display(), e)),
        Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{} does not parse: {}", path.display(), e)),
    }
}

/// The state as the window reads it. A file that does not parse is moved
/// aside (`state.json.bad-<seconds>`) and logged, and posting starts afresh:
/// each route from now, so nothing raised before is posted again.
fn load_state(path: &Path) -> State {
    match read_state(path) {
        Ok(state) => state,
        Err(e) => {
            let aside = path.with_file_name(format!("state.json.bad-{}", chrono::Utc::now().timestamp()));
            let moved = std::fs::rename(path, &aside).map(|_| format!("moved to {}", aside.display())).unwrap_or_else(|m| format!("not moved: {}", m));
            log::warn!("slack asks: {} ({})", e, moved);
            log_line(path, &format!("{}; {}", e, moved));
            State::default()
        }
    }
}

/// Make the private state directory: owner-only, as the watch state is.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

fn save_state(path: &Path, state: &State) -> Result<(), String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    private_dir(dir).map_err(|e| format!("making {}: {}", dir.display(), e))?;
    let json = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
    super::fsutil::write_atomic_private(path, json).map_err(|e| format!("saving {}: {}", path.display(), e))
}

fn log_line(path: &Path, line: &str) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let log = log_path_for(path);
    if let Some(dir) = log.parent() {
        let _ = private_dir(dir);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(log) {
        let _ = writeln!(file, "{} {}", chrono::Utc::now().to_rfc3339(), line);
    }
}

/// Ask the window to start these routes' calls again.
pub fn request_resume(routes: &[String]) -> Result<(), String> {
    request_resume_at(&state_path(), routes)
}

fn request_resume_at(state: &Path, routes: &[String]) -> Result<(), String> {
    let path = resume_path_for(state);
    let mut wanted: Vec<String> = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    for route in routes {
        if !wanted.contains(route) {
            wanted.push(route.clone());
        }
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    private_dir(dir).map_err(|e| format!("making {}: {}", dir.display(), e))?;
    super::fsutil::write_atomic_private(&path, serde_json::to_string(&wanted).unwrap_or_default()).map_err(|e| format!("saving {}: {}", path.display(), e))
}

/// The routes `twapp slack resume` asked for, taken once.
fn take_resume(state: &Path) -> Vec<String> {
    let path = resume_path_for(state);
    let Ok(text) = std::fs::read_to_string(&path) else { return Vec::new() };
    let _ = std::fs::remove_file(&path);
    serde_json::from_str(&text).unwrap_or_else(|e| {
        log_line(state, &format!("ignored a resume request that does not parse ({}): {}", e, crate::summary::truncate_chars(text.trim(), 200)));
        Vec::new()
    })
}

/// The Slack message of each posted item in a session, by ask id.
pub fn permalinks(session: &str) -> HashMap<String, String> {
    read_state(&state_path())
        .unwrap_or_default()
        .posts
        .into_iter()
        .filter(|p| p.session == session)
        .filter_map(|p| Some((p.ask, p.permalink?)))
        .collect()
}

/// A file as uploaded: its path, size and modification time, or None when
/// it cannot be read.
fn attachment_key(path: &str) -> Option<String> {
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(format!("{}|{}|{}", path, meta.len(), modified))
}

/// Where one of an item's files stands.
#[derive(Debug, Clone, PartialEq)]
enum Upload {
    /// Shown on the card, by the id of its upload.
    OnCard(String),
    /// In the thread.
    Done,
    /// Its upload into the thread started and did not confirm; not made
    /// again.
    Unsure,
    /// To upload, on the card or into the thread, and recorded under this
    /// key once it is.
    Due { key: String, card: bool },
    Gone,
    /// Not a file twapp uploads, and why.
    Refused(String),
}

/// Whether Slack shows the file in a card's image block: a PNG, JPEG or
/// GIF (animated in place). A WebP or a video goes into the thread.
fn card_picture(path: &str) -> bool {
    asks::media_kind(Path::new(path)).is_ok_and(|kind| matches!(kind, "PNG" | "JPEG" | "GIF"))
}

/// Where the file stands; before the item is posted, every file there is
/// due. A picture goes on the card, even one already in the thread, unless
/// it was sent to the thread instead (`not_on_card`).
fn upload_of(path: &str, post: Option<&Post>) -> Upload {
    let key = attachment_key(path);
    let Some(post) = post else {
        return match key {
            Some(key) => Upload::Due { card: card_picture(path), key },
            None => Upload::Gone,
        };
    };
    let prefix = format!("{}|", path);
    // A picture on the card stays there once its copy is gone, and until a
    // changed copy is shown in its place.
    let shown = match &key {
        Some(key) => post.pictures.get(key),
        None => post.pictures.iter().find(|(k, _)| k.starts_with(&prefix)).map(|(_, id)| id),
    };
    if let Some(id) = shown {
        return Upload::OnCard(id.clone());
    }
    match key {
        Some(key) => {
            let card = !post.not_on_card.contains(&key) && card_picture(path);
            if !card && post.attached.contains(&key) {
                Upload::Done
            } else if !card && post.attaching.contains(&key) {
                Upload::Unsure
            } else {
                match uploadable(path, &post.session, &post.ask) {
                    Ok(()) => Upload::Due { key, card },
                    Err(why) => Upload::Refused(why),
                }
            }
        }
        None => {
            let had = |keys: &[String]| keys.iter().any(|k| k.starts_with(&prefix) && !k.ends_with("|missing"));
            if had(&post.attached) {
                Upload::Done
            } else if had(&post.attaching) {
                Upload::Unsure
            } else {
                Upload::Gone
            }
        }
    }
}

/// The image blocks of the pictures shown on the card, each titled with
/// its file's name.
fn pictures(ask: &Ask, post: Option<&Post>) -> Vec<serde_json::Value> {
    ask.attachments
        .iter()
        .filter_map(|path| match upload_of(path, post) {
            Upload::OnCard(id) => {
                let name = crate::summary::truncate_chars(&file_name(path), 200);
                Some(serde_json::json!({"type": "image", "slack_file": {"id": id}, "alt_text": name, "title": {"type": "plain_text", "text": name}}))
            }
            _ => None,
        })
        .collect()
}

/// Whether the engine may upload this file into the item's thread: one of
/// the copies `twapp ... add --attach` made for this item of this session
/// (`asks::staging_dir`), still a picture or video within the size limit.
/// Checked at upload time, since the asks file can be written by anything
/// in the session directory, not only `add`.
fn uploadable(path: &str, session: &str, ask: &str) -> Result<(), String> {
    let root = asks::staging_dir(Path::new(session), ask)?;
    let root = root.canonicalize().unwrap_or(root);
    let real = Path::new(path).canonicalize().map_err(|e| e.to_string())?;
    if !real.starts_with(&root) {
        return Err(format!("not a copy twapp made when this item was added (those are in {})", root.display()));
    }
    let meta = std::fs::metadata(&real).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > asks::ATTACH_BYTES {
        return Err(format!("not a file of at most {} MB", asks::ATTACH_BYTES / (1024 * 1024)));
    }
    asks::media_kind(&real).map(|_| ())
}

/// The card's line on the item's files other than the pictures it shows:
/// which are in the thread, which are on their way, which may be there and
/// which are not, so the card never says files are in Slack before they are.
fn files_line(ask: &Ask, post: Option<&Post>) -> Option<serde_json::Value> {
    if ask.attachments.is_empty() {
        return None;
    }
    let (mut done, mut due, mut unsure, mut not) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for path in &ask.attachments {
        let name = file_name(path);
        match upload_of(path, post) {
            Upload::OnCard(_) => {}
            Upload::Done => done.push(name),
            Upload::Due { .. } => due.push(name),
            Upload::Unsure => unsure.push(name),
            Upload::Gone | Upload::Refused(_) => not.push(name),
        }
    }
    if done.is_empty() && due.is_empty() && unsure.is_empty() && not.is_empty() {
        return None;
    }
    let failed = !ask.is_open() || post.is_some_and(|p| p.attach_error.is_some());
    if failed {
        not.append(&mut due);
    }
    let names = |names: &[String]| mrkdwn(&names.join(", "), SECTION_CHARS - 80);
    let mut parts = Vec::new();
    if !done.is_empty() {
        parts.push(format!(":paperclip: In the thread: {}", names(&done)));
    }
    if !due.is_empty() {
        parts.push(format!(":hourglass_flowing_sand: Being uploaded: {}", names(&due)));
    }
    if !unsure.is_empty() {
        parts.push(format!(":grey_question: May be in the thread (the upload did not confirm; `twapp slack resume` sends it again): {}", names(&unsure)));
    }
    if !not.is_empty() {
        parts.push(format!(":warning: Not uploaded, see them in the twapp window: {}", names(&not)));
    }
    Some(context(&parts))
}

/// The file id `slck files upload` prints on its first line ("ID: F…").
/// Output without one is an slck that does not say, which retrying will
/// not change: an error that names it (`NO_UPLOAD_ID`).
fn parse_upload_id(out: &str) -> Result<String, CallError> {
    out.lines()
        .find_map(|l| l.trim().strip_prefix("ID:").map(|id| id.trim().to_string()))
        .filter(|id| !id.is_empty() && !id.contains(char::is_whitespace))
        .ok_or_else(|| CallError::Failed(format!("slck files upload {} (slck 3.2.95 prints \"ID: <file id>\"): {}", NO_UPLOAD_ID, crate::summary::truncate_chars(out.trim(), 200))))
}

/// What an upload error says when slck printed no file id.
const NO_UPLOAD_ID: &str = "printed no file ID";

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string())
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
    /// The route the session is pinned to (`SessionData::slack_route`).
    pub pinned: Option<&'a str>,
}

/// The route a session's decisions and actions go to: the first route with
/// a pattern that matches it, or else the default route; none without one.
pub fn route_for<'a>(routes: &'a [SlackRoute], facts: &SessionFacts) -> Option<&'a SlackRoute> {
    facts
        .pinned
        .and_then(|name| routes.iter().find(|r| r.name == name))
        .or_else(|| routes.iter().find(|r| matches_route(r, facts)))
        .or_else(|| routes.iter().find(|r| r.default))
}

/// The other routes whose patterns match the session as well: the first
/// match wins, and these are shown so a session that spans two is seen.
pub fn also_matching(routes: &[SlackRoute], facts: &SessionFacts, chosen: &SlackRoute) -> Vec<String> {
    if facts.pinned == Some(chosen.name.as_str()) {
        return Vec::new();
    }
    routes.iter().filter(|r| r.name != chosen.name && matches_route(r, facts)).map(|r| r.name.clone()).collect()
}

/// The route named `name` in config.yaml, for `--route` and `--pin`; the
/// error lists the routes there are.
pub fn named_route(routes: &[SlackRoute], name: &str) -> Result<SlackRoute, String> {
    let name = name.trim();
    routes.iter().find(|r| r.name == name).cloned().ok_or_else(|| {
        let names: Vec<&str> = routes.iter().map(|r| r.name.as_str()).collect();
        if names.is_empty() {
            "config.yaml sets no slack_asks routes".to_string()
        } else {
            format!("no Slack route is named \"{}\"; config.yaml has {}", name, names.join(", "))
        }
    })
}

/// The route an item goes to: the one it names (`Ask::route`), else its
/// session's. A route it names that config.yaml no longer has is the error,
/// with its name: the item goes nowhere rather than to another brand's
/// workspace.
pub fn item_route<'a, 'b>(routes: &'a [SlackRoute], ask: &'b Ask, session_route: Option<&'a SlackRoute>) -> Result<Option<&'a SlackRoute>, &'b str> {
    match ask.route.as_deref() {
        Some(name) => routes.iter().find(|r| r.name == name).map(Some).ok_or(name),
        None => Ok(session_route),
    }
}

/// The route the session in `dir` is pinned to, if any.
pub fn pinned_route(dir: &Path) -> Option<String> {
    super::session::read_session(dir).ok().and_then(|d| d.slack_route)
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

/// `text` escaped and cut to fit `limit` characters once escaped, without
/// cutting an escape in half.
fn mrkdwn(text: &str, limit: usize) -> String {
    fit(text, limit, escape)
}

/// `text` cut so that `write` makes it at most `limit` characters, cutting
/// the text rather than what `write` made of it (an escape, a link).
fn fit(text: &str, limit: usize, write: impl Fn(&str) -> String) -> String {
    let mut keep = text.chars().count().min(limit);
    loop {
        let written = write(&crate::summary::truncate_chars(text, keep));
        let length = written.chars().count();
        if length <= limit || keep <= 4 {
            return written;
        }
        // Shrink in proportion to how far writing grew it.
        keep = (keep * limit / length).min(keep - 1);
    }
}

/// A message as Slack shows it: Block Kit blocks, and the plain text that
/// notifications and the channel list show instead.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Card {
    pub text: String,
    pub blocks: Vec<serde_json::Value>,
}

impl Card {
    /// What the message shows, to tell whether it must be edited.
    fn digest(&self) -> String {
        digest(&serde_json::to_string(self).unwrap_or_default())
    }

    /// The card as one section of its text, for when Slack refuses its
    /// blocks. An edit sends it as a block too: one sent without blocks
    /// would keep the old card's.
    pub fn plain(&self) -> Card {
        Card { text: self.text.clone(), blocks: vec![section(crate::summary::truncate_chars(&self.text, SECTION_CHARS - 3))] }
    }

    /// Whether it shows pictures.
    fn has_pictures(&self) -> bool {
        self.blocks.iter().any(|b| b["type"] == "image")
    }

    /// The file ids of the pictures it shows.
    fn picture_ids(&self) -> Vec<String> {
        self.blocks.iter().filter_map(|b| b["slack_file"]["id"].as_str().map(str::to_string)).collect()
    }

    /// The card with only those of its pictures in `ids`.
    fn keeping_pictures(&self, ids: &[String]) -> Card {
        let keep = |b: &serde_json::Value| b["type"] != "image" || b["slack_file"]["id"].as_str().is_some_and(|id| ids.iter().any(|k| k == id));
        Card { text: self.text.clone(), blocks: self.blocks.iter().filter(|b| keep(b)).cloned().collect() }
    }

    /// The card without its pictures, for when Slack will not show them.
    fn without_pictures(&self) -> Card {
        Card { text: self.text.clone(), blocks: self.blocks.iter().filter(|b| b["type"] != "image").cloned().collect() }
    }

    /// The first of Block Kit's limits the card breaks, if any.
    pub fn over_limits(&self) -> Option<String> {
        let chars = |v: &serde_json::Value| v.as_str().map_or(0, |t| t.chars().count());
        if self.blocks.len() > BLOCKS {
            return Some(format!("{} blocks", self.blocks.len()));
        }
        for block in &self.blocks {
            let kind = block["type"].as_str().unwrap_or_default();
            let text = chars(&block["text"]["text"]);
            let limit = if kind == "header" { HEADER_CHARS } else { SECTION_CHARS };
            if text > limit {
                return Some(format!("a {} of {} characters", kind, text));
            }
            if let Some(fields) = block["fields"].as_array() {
                if fields.len() > FIELDS_PER_SECTION {
                    return Some(format!("a section of {} fields", fields.len()));
                }
                if let Some(n) = fields.iter().map(|f| chars(&f["text"])).find(|n| *n > FIELD_CHARS) {
                    return Some(format!("a field of {} characters", n));
                }
            }
            if kind == "actions" {
                let buttons = block["elements"].as_array().map_or(0, |e| e.len());
                if buttons > BUTTONS_PER_BLOCK {
                    return Some(format!("an actions block of {} buttons", buttons));
                }
                if let Some(n) = block["elements"].as_array().into_iter().flatten().map(|e| chars(&e["text"]["text"])).find(|n| *n > BUTTON_CHARS) {
                    return Some(format!("a button of {} characters", n));
                }
            } else if let Some(n) = block["elements"].as_array().into_iter().flatten().map(|e| chars(&e["text"])).find(|n| *n > SECTION_CHARS) {
                return Some(format!("a context of {} characters", n));
            }
        }
        None
    }
}

/// Whether Slack refused a message for its blocks or its length: a fault in
/// that one card, which posting it as text gets past.
fn refuses_card(error: &CallError) -> bool {
    let lower = error.message().to_lowercase();
    matches!(error, CallError::Failed(_)) && ["invalid_blocks", "invalid_arguments", "msg_too_long", "too_many_blocks"].iter().any(|w| lower.contains(w))
}

/// The session an item comes from, as its card names it.
#[derive(Debug, Clone, Copy)]
pub struct Origin<'a> {
    pub session: &'a str,
    pub effort: Option<&'a str>,
}

// Block Kit's limits, in characters.
const HEADER_CHARS: usize = 150;
const SECTION_CHARS: usize = 3000;
const FIELD_CHARS: usize = 2000;
const FIELDS_PER_SECTION: usize = 10;
const BLOCKS: usize = 50;
/// Sections of options at most, so a card stays far below 50 blocks.
const OPTION_SECTIONS: usize = 3;

fn header(text: &str) -> serde_json::Value {
    serde_json::json!({"type": "header", "text": {"type": "plain_text", "text": crate::summary::truncate_chars(text, HEADER_CHARS), "emoji": true}})
}

fn context(parts: &[String]) -> serde_json::Value {
    serde_json::json!({"type": "context", "elements": [{"type": "mrkdwn", "text": parts.join("  ·  ")}]})
}

fn section(text: String) -> serde_json::Value {
    serde_json::json!({"type": "section", "text": {"type": "mrkdwn", "text": text}})
}

fn fields(items: &[String]) -> Vec<serde_json::Value> {
    items
        .chunks(FIELDS_PER_SECTION)
        .map(|chunk| serde_json::json!({"type": "section", "fields": chunk.iter().map(|t| serde_json::json!({"type": "mrkdwn", "text": t})).collect::<Vec<_>>()}))
        .collect()
}

fn noun(kind: AskKind) -> &'static str {
    match kind {
        AskKind::Decision => "Decision",
        AskKind::Action => "Action",
        AskKind::Followup => "Follow-up",
        AskKind::Approval => "Approval",
    }
}

/// A time as Slack shows it, in the reader's own time zone.
fn when(at: &str) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(at).ok()?;
    Some(format!("<!date^{}^{{date_short_pretty}} at {{time}}|{}>", at.timestamp(), at.with_timezone(&chrono::Utc).format("%Y-%m-%d %H:%M UTC")))
}

/// The line under the title: the kind, the session, its effort, when raised.
fn byline(kind: AskKind, created_at: Option<&str>, from: Origin) -> serde_json::Value {
    let mut parts = vec![format!("*{}*", noun(kind)), mrkdwn(from.session, 200)];
    if let Some(effort) = from.effort.filter(|e| !e.trim().is_empty()) {
        parts.push(format!("_{}_", mrkdwn(effort, 200)));
    }
    if let Some(raised) = created_at.and_then(when) {
        parts.push(format!("raised {}", raised));
    }
    context(&parts)
}

fn preformatted(text: &str) -> serde_json::Value {
    serde_json::json!({"type": "rich_text", "elements": [{"type": "rich_text_preformatted", "elements": [{"type": "text", "text": text}]}]})
}

/// Exactly the command, outside Slack's markup. Whole: `for_slack` leaves
/// out one that does not fit.
fn command_blocks(command: &str) -> Vec<serde_json::Value> {
    approvals::pieces(command).unwrap_or_default().iter().map(|p| preformatted(p)).collect()
}

/// A long context's first paragraph, which its card shows; `None` when the
/// card shows it whole.
fn folded(context: &str) -> Option<&str> {
    let context = context.trim();
    let first = context.split("\n\n").next().unwrap_or(context).trim_end();
    (context.chars().count() > FOLD_CHARS && first.len() < context.len()).then_some(first)
}

/// The whole of a long context as a reply in its card's thread, in sections
/// (`sections`); `None` when the card shows it whole. Give it the item as
/// Slack may show it (`for_slack`), which has no context when Slack must not
/// show its words.
fn context_reply(ask: &Ask) -> Option<Card> {
    // Folded as the card folds it: on the text Slack shows.
    let context = markdown::to_mrkdwn(ask.context.as_deref()?.trim());
    folded(&context)?;
    let blocks = sections(&context, SECTION_CHARS / 2).iter().map(|c| section(links::linked(c, SECTION_CHARS))).collect();
    Some(Card { text: "The whole of it".into(), blocks })
}

/// `text` in pieces of at most `room` characters: whole paragraphs together
/// while they fit, a paragraph too long split at line breaks, and a line too
/// long at its last space that fits (anywhere only in a word longer than
/// `room`). Empty paragraphs are dropped.
fn sections(text: &str, room: usize) -> Vec<String> {
    let mut pieces: Vec<String> = Vec::new();
    for paragraph in text.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
        let mut piece = String::new();
        for line in paragraph.lines() {
            let mut line = line;
            while !line.is_empty() {
                let sep = usize::from(!piece.is_empty());
                let fits = room.saturating_sub(piece.chars().count() + sep);
                if line.chars().count() <= fits {
                    if sep == 1 {
                        piece.push('\n');
                    }
                    piece.push_str(line);
                    break;
                }
                if !piece.is_empty() {
                    pieces.push(std::mem::take(&mut piece));
                    continue;
                }
                let limit = line.char_indices().nth(room).map_or(line.len(), |(i, _)| i);
                let cut = line[..limit].rfind(' ').filter(|&i| i > 0).unwrap_or(limit);
                pieces.push(line[..cut].trim_end().to_string());
                line = line[cut..].trim_start();
            }
        }
        pieces.push(piece);
    }
    let mut chunks: Vec<String> = Vec::new();
    for piece in pieces.into_iter().filter(|p| !p.is_empty()) {
        match chunks.last_mut() {
            Some(last) if last.chars().count() + piece.chars().count() + 2 <= room => {
                last.push_str("\n\n");
                last.push_str(&piece);
            }
            _ => chunks.push(piece),
        }
    }
    chunks
}

/// The whole of an approval's command as a reply in its card's thread, when
/// the card shows only its start.
fn whole_command(ask: &Ask) -> Option<Card> {
    let command = ask.command.as_deref().filter(|_| ask.kind == AskKind::Approval && approvals::kept_back(ask).is_none())?;
    approvals::start(command)?;
    Some(Card { text: "The whole command".into(), blocks: command_blocks(command) })
}

/// The item's own content: context, options (the chosen one marked),
/// command, and when and where it applies.
fn body(ask: &Ask, chosen: Option<&str>, post: Option<&Post>) -> Vec<serde_json::Value> {
    let mut blocks = Vec::new();
    // The context and notes as written, to tell which addresses they link.
    let mut written: Vec<String> = Vec::new();
    // The facts first, as a table of label and value.
    let facts: Vec<String> = ask.facts.iter().map(|f| format!("*{}*\n{}", mrkdwn(&f.label, 100), links::linked(&f.value, FIELD_CHARS - 110))).collect();
    blocks.extend(fields(&facts));
    written.extend(facts);
    let written_context = ask.context.as_deref().filter(|c| !c.trim().is_empty()).map(markdown::to_mrkdwn);
    if let Some(text) = written_context.as_deref() {
        match folded(text) {
            Some(first) => {
                let shown = links::linked(first, SECTION_CHARS - 80);
                let more = match post.and_then(|p| p.whole_context.as_ref()) {
                    Some(Whole::InThread(Some(link))) if is_link(link) => format!("<{}|More in this thread>", link),
                    Some(Whole::InThread(_)) => "More in this thread".to_string(),
                    Some(Whole::Unsure) => "More may be in this thread (its send did not confirm), and is in the twapp window".to_string(),
                    None if ask.is_open() => "More on its way to this thread".to_string(),
                    _ => "More in the twapp window".to_string(),
                };
                blocks.push(section(format!("{}\n_{}_", shown, more)));
                written.push(shown);
            }
            None => {
                let shown = links::linked(&crate::summary::truncate_chars(text, CONTEXT_CHARS), SECTION_CHARS);
                blocks.push(section(shown.clone()));
                written.push(shown);
            }
        }
    }
    if let Some(r) = ask.recommendation.as_ref().filter(|_| ask.kind == AskKind::Decision) {
        let choice = match r.option_number(&ask.options) {
            Some(n) => format!("{}. {}", n, r.choice),
            None => r.choice.clone(),
        };
        let mut text = format!(":star: *Recommended: {}*", mrkdwn(&choice, 300));
        if let Some(why) = &r.why {
            text.push_str(&format!("\n{}", links::linked(why, SECTION_CHARS - 400)));
            written.push(links::linked(why, SECTION_CHARS - 400));
        }
        blocks.push(section(text));
    }
    let recommended = ask.recommendation.as_ref().map(|r| r.choice.as_str());
    let shown = FIELDS_PER_SECTION * OPTION_SECTIONS;
    let count = ask.options.len().min(shown);
    let options: Vec<String> = ask
        .options
        .iter()
        .take(shown)
        .enumerate()
        .map(|(i, option)| {
            let mark = match (chosen == Some(option.as_str()), recommended == Some(option.as_str())) {
                (true, _) => ":white_check_mark: ",
                (false, true) => ":star: ",
                _ => "",
            };
            let prefix = format!("{}*{}.* ", mark, i + 1);
            let suffix = if i + 1 == count && ask.options.len() > shown { format!("\n_and {} more_", ask.options.len() - shown) } else { String::new() };
            // Each field within Block Kit's limit, whatever surrounds the option.
            let room = FIELD_CHARS - prefix.chars().count() - suffix.chars().count();
            format!("{}{}{}", prefix, mrkdwn(option, room), suffix)
        })
        .collect();
    blocks.extend(fields(&options));
    if ask.kind == AskKind::Approval {
        // A long command would bury the question: the card shows its start,
        // and its thread the whole.
        let command = ask.command.as_deref().unwrap_or_default();
        match approvals::start(command) {
            None => blocks.extend(command_blocks(command)),
            Some((start, part)) => {
                blocks.push(preformatted(&start));
                let rest = match post.and_then(|p| p.whole.as_ref()) {
                    Some(Whole::InThread(Some(link))) if is_link(link) => format!("<{}|Read the whole command> in this thread.", link),
                    Some(Whole::InThread(_)) => "The whole command is in this thread.".to_string(),
                    Some(Whole::Unsure) => "The whole command may be in this thread (its send did not confirm), and is in the twapp window.".to_string(),
                    None if ask.is_open() => "The whole command is on its way to this thread.".to_string(),
                    _ => "The whole command is in the twapp window.".to_string(),
                };
                blocks.push(context(&[format!(":scroll: This is {}. {}", part, rest)]));
            }
        }
        if let Some(cwd) = &ask.cwd {
            blocks.push(context(&[format!("In {}", mrkdwn(cwd, 1000))]));
        }
    } else if let Some(command) = &ask.command {
        blocks.push(section(format!("```{}```", mrkdwn(&command.replace("```", "'''"), SECTION_CHARS - 6))));
    }
    let mut notes = Vec::new();
    if let Some(after) = &ask.after {
        notes.push(format!("*After*\n{}", links::linked(after, FIELD_CHARS - 10)));
    }
    if let Some(reference) = &ask.reference {
        notes.push(format!("*Ref*\n{}", links::linked(reference, FIELD_CHARS - 10)));
    }
    blocks.extend(fields(&notes));
    written.extend(notes);
    blocks.extend(links_line(ask, &written.iter().map(String::as_str).collect::<Vec<_>>()));
    blocks.extend(pictures(ask, post));
    blocks.extend(files_line(ask, post));
    blocks
}

/// The addresses in the title and the command, which Slack shows as plain
/// text (a header, a preformatted block), as links under the item. Those
/// the card already links (in `shown`, its written context and notes) are
/// left out; one the context mentions only past its cut is listed.
fn links_line(ask: &Ask, shown: &[&str]) -> Option<serde_json::Value> {
    let listed: Vec<String> = links::listed([ask.title.as_str(), ask.command.as_deref().unwrap_or_default()], |u| !shown.iter().any(|t| links::links_to(t, u)))
        .into_iter()
        .map(links::link)
        .collect();
    (!listed.is_empty()).then(|| context(&[format!(":link: {}", listed.join("  ·  "))]))
}

/// The plain text: who asks what, cut short.
fn summary_line(kind: AskKind, title: &str, from: Origin) -> String {
    format!("{} from {}: {}", noun(kind), escape(&crate::summary::truncate_chars(from.session, 80)), escape(&crate::summary::truncate_chars(title, 200)))
}

/// The action_id of the button that picks option `n` (from 1), and of an
/// action's Done button.
const PICK: &str = "twapp_pick_";
const DONE: &str = "twapp_done";
/// The buttons of an approval request.
const APPROVE: &str = "twapp_approve";
const DENY: &str = "twapp_deny";
/// Buttons in one actions block, and a button's label, at most.
const BUTTONS_PER_BLOCK: usize = 25;
const BUTTON_CHARS: usize = 75;

/// The buttons that answer the item: one per option of a decision, or Approve
/// and Deny. None for a decision without options, or an action.
fn buttons(ask: &Ask) -> Vec<serde_json::Value> {
    let button = |label: &str, id: String, value: String| serde_json::json!({"type": "button", "text": {"type": "plain_text", "text": crate::summary::truncate_chars(label, BUTTON_CHARS), "emoji": true}, "action_id": id, "value": value});
    let all: Vec<serde_json::Value> = match ask.kind {
        AskKind::Decision => {
            let recommended = ask.recommendation.as_ref().map(|r| r.choice.as_str());
            ask.options
                .iter()
                .take(FIELDS_PER_SECTION * OPTION_SECTIONS)
                .enumerate()
                .map(|(i, o)| {
                    let mut b = button(&format!("{}. {}", i + 1, o), format!("{}{}", PICK, i + 1), option_key(o));
                    if recommended == Some(o.as_str()) {
                        b["style"] = serde_json::json!("primary");
                    }
                    b
                })
                .collect()
        }
        AskKind::Approval => {
            let mut approve = button("Approve", APPROVE.to_string(), approvals::key(ask));
            approve["style"] = serde_json::json!("primary");
            let mut deny = button("Deny", DENY.to_string(), approvals::key(ask));
            deny["style"] = serde_json::json!("danger");
            vec![approve, deny]
        }
        AskKind::Action | AskKind::Followup => Vec::new(),
    };
    all.chunks(BUTTONS_PER_BLOCK)
        .enumerate()
        .map(|(i, chunk)| serde_json::json!({"type": "actions", "block_id": format!("twapp_{}_{}", crate::summary::truncate_chars(&ask.id, 40), i), "elements": chunk}))
        .collect()
}

/// The item as Slack may show it: an approval request that must not be shown
/// there (it may hold a secret, or its command does not fit whole) without
/// its words, and why.
fn for_slack(ask: &Ask) -> (std::borrow::Cow<'_, Ask>, Option<&'static str>) {
    match Some(ask).filter(|a| a.kind == AskKind::Approval).and_then(approvals::kept_back) {
        None => (std::borrow::Cow::Borrowed(ask), None),
        Some(why) => (std::borrow::Cow::Owned(Ask { title: "A request waits in twapp".into(), context: None, command: None, cwd: None, ..ask.clone() }), Some(why)),
    }
}

/// The card for an open item: what it is, from which session, and how to
/// answer, mentioning the owner. With `pressable`, the route's listener
/// takes button clicks, and the card carries buttons that answer it.
/// `post`, once there is one, says which of its files are in the thread.
pub fn open_card(ask: &Ask, from: Origin, owner: &str, pressable: bool, post: Option<&Post>) -> Card {
    let (ask, kept_back) = for_slack(ask);
    let ask = &*ask;
    if let Some(why) = kept_back {
        let what = format!("Answer it in the twapp window: {}, so it is not shown here.", why);
        return Card {
            text: format!("{}. {}", summary_line(ask.kind, &ask.title, from), what),
            blocks: vec![header(&ask.title), byline(ask.kind, Some(&ask.created_at), from), section(what)],
        };
    }
    if ask.kind == AskKind::Action {
        let mut blocks = vec![header(&ask.title), byline(ask.kind, Some(&ask.created_at), from)];
        blocks.extend(body(ask, None, post));
        blocks.push(context(&["For you at your Mac; nothing to answer here.".to_string()]));
        return Card { text: summary_line(ask.kind, &ask.title, from), blocks };
    }
    // Nothing is approved before the whole command is there to read.
    let whole = post.and_then(|p| p.whole.as_ref());
    let unread = whole_command(ask).is_some() && !matches!(whole, Some(Whole::InThread(_)));
    let buttons = if pressable && !unread { buttons(ask) } else { Vec::new() };
    if ask.kind == AskKind::Decision && !ask.asked.is_empty() {
        let how = match (ask.options.is_empty(), buttons.is_empty()) {
            (true, _) => "you are asked this. Reply in this thread to answer; your reply answers it, for this question only.",
            (false, true) => "you are asked this. Reply in this thread to answer, with a number to pick that option; your reply answers it, for this question only.",
            (false, false) => "you are asked this. Pick an option, or reply in this thread (a number picks that option); your click or reply answers it, for this question only.",
        };
        let mentions: Vec<String> = ask.asked.iter().map(|a| format!("<@{}>", a.id)).collect();
        let mentions = mentions.join(" ");
        let mut blocks = vec![header(&ask.title), byline(ask.kind, Some(&ask.created_at), from)];
        blocks.extend(body(ask, None, post));
        blocks.extend(buttons);
        blocks.push(serde_json::json!({"type": "divider"}));
        blocks.push(context(&[format!("{} {}", mentions, how)]));
        return Card { text: format!("{}. {} {}", summary_line(ask.kind, &ask.title, from), mentions, how), blocks };
    }
    let how = match (ask.kind, buttons.is_empty()) {
        (AskKind::Decision, _) if ask.options.is_empty() => "reply in this thread to answer. Your first reply is the answer.",
        (AskKind::Decision, true) => "reply in this thread to answer, with a number to pick that option. Your first reply is the answer.",
        (AskKind::Decision, false) => "pick an option, or reply in this thread (a number picks that option). The first answer counts.",
        (_, true) if unread && whole.is_none() => "the buttons come once the whole command is in this thread. You can also answer in the twapp window.",
        (_, true) if unread => "approve it in the twapp window (Slack did not confirm the whole command), or reply in this thread to deny it and say what to change.",
        (_, true) => "approve it in the twapp window (Slack's buttons are off), or reply in this thread to deny it and say what to change.",
        (_, false) if ask.dialog => "approve or deny; a reply in this thread denies it and tells the session what to change. The session shows the same question, and the first answer counts.",
        (_, false) => "approve, and the session runs exactly this command, once. Deny it, or reply in this thread to deny it and say what to change.",
    };
    let mut blocks = vec![header(&ask.title), byline(ask.kind, Some(&ask.created_at), from)];
    blocks.extend(body(ask, None, post));
    blocks.extend(buttons);
    blocks.push(serde_json::json!({"type": "divider"}));
    blocks.push(context(&[format!("<@{}> {}", owner, how)]));
    Card { text: format!("{}. <@{}> {}", summary_line(ask.kind, &ask.title, from), owner, how), blocks }
}

/// The card, saying that clicks between these times were not heard: Slack
/// does not send them again, and nothing tells which card they were on.
fn with_gap(mut card: Card, gap: Option<&Gap>) -> Card {
    let Some((from, to)) = gap.and_then(|g| Some((when(&g.from)?, when(g.to.as_deref()?)?))) else { return card };
    if card.blocks.iter().any(|b| b["type"] == "actions") {
        let note = format!(":warning: twapp could not hear buttons from {} to {}. If you pressed one then, press it again.", from, to);
        card.blocks.insert(card.blocks.len() - 1, context(&[note]));
    }
    card
}

/// A button's value for an option: a digest of its text, so a click on a
/// card showing older options cannot pick whatever option now sits there.
pub fn option_key(option: &str) -> String {
    digest(option)[..16].to_string()
}

/// What an owner's click answers: the option a decision's button picks,
/// while that position still holds the option the button showed, or "" for
/// an action's Done or an approval's two buttons (`denies` tells them
/// apart), while the request is the one the button showed and can still be
/// answered. None for a click that answers nothing.
pub fn clicked(ask: &Ask, action: &str, value: &str) -> Option<String> {
    match ask.kind {
        AskKind::Decision => {
            let n: usize = action.strip_prefix(PICK)?.parse().ok()?;
            let option = ask.options.get(n.checked_sub(1)?)?;
            (option_key(option) == value).then(|| option.clone())
        }
        AskKind::Approval => {
            let this = matches!(action, APPROVE | DENY) && value == approvals::key(ask);
            (this && approvals::kept_back(ask).is_none() && ask.live(chrono::Utc::now())).then(String::new)
        }
        _ => (action == DONE).then(String::new),
    }
}

fn denies(action: &str) -> bool {
    action == DENY
}

/// Whether the user denied an approval request, rather than it ending
/// unanswered.
fn denied(ask: &Ask) -> bool {
    ask.status == AskStatus::Dropped && matches!(ask.closed_by.as_deref(), Some("user" | "slack"))
}

/// Who closed the item and where: the owner's reply in Slack (linked), the
/// window, or the session.
fn closed_by(ask: &Ask, owner: &str) -> String {
    let verb = match (ask.kind, ask.status) {
        (AskKind::Approval, AskStatus::Dropped) if denied(ask) => "Denied",
        (AskKind::Approval, AskStatus::Dropped) => "Closed",
        (AskKind::Approval, _) => "Approved",
        (_, AskStatus::Dropped) => "Dropped",
        (AskKind::Decision, _) => "Answered",
        _ => "Done",
    };
    let at = ask.closed_at.as_deref().and_then(when).map(|w| format!(" {}", w)).unwrap_or_default();
    match ask.closed_by.as_deref() {
        Some("slack") => {
            let source = ask.source.as_deref().and_then(|s| s.strip_prefix("slack:")).and_then(|s| s.split_once(' '));
            match source.filter(|(user, link)| is_user(user) && is_link(link)) {
                Some((user, link)) => format!("{} by <@{}> in Slack{}  ·  <{}|reply>", verb, user, at, link),
                None => format!("{} in Slack{}", verb, at),
            }
        }
        Some("user") => format!("{} by <@{}> in twapp{}", verb, owner, at),
        Some("github") => {
            let link = ask.source.as_deref().and_then(|s| s.split_once(' ')).map(|(_, l)| l).filter(|l| is_link(l));
            let who = ask.answered_by.as_ref().filter(|a| is_user(&a.id)).map(|a| format!(" by <@{}>", a.id)).unwrap_or_default();
            match link {
                Some(link) => format!("{}{} on GitHub{}  ·  <{}|on GitHub>", verb, who, at, link),
                None => format!("{}{} on GitHub{}", verb, who, at),
            }
        }
        _ => format!("{} in the session{}", verb, at),
    }
}

/// A link Slack can show as is: https, with none of the characters that end
/// or split a `<url|label>`.
fn is_link(link: &str) -> bool {
    link.starts_with("https://") && !link.chars().any(|c| c.is_whitespace() || matches!(c, '<' | '>' | '|'))
}

/// The card once the item is closed, or gone (`None`): how it ended, who
/// ended it and where, and what it was.
pub fn closed_card(ask: Option<&Ask>, kind: AskKind, title: Option<&str>, from: Origin, owner: &str, post: Option<&Post>) -> Card {
    let Some(ask) = ask else {
        let title = title.unwrap_or(noun(kind));
        let what = format!("The session removed this {}.", noun(kind).to_lowercase());
        return Card {
            text: format!("{}. {}", summary_line(kind, title, from), what),
            blocks: vec![header(&format!(":heavy_minus_sign: {}", title)), byline(kind, None, from), section(what)],
        };
    };
    let (ask, _) = for_slack(ask);
    let ask = &*ask;
    let dropped = ask.status == AskStatus::Dropped;
    let answer = ask.answer.as_deref().filter(|a| !a.trim().is_empty());
    let outcome = match (ask.kind, dropped) {
        (AskKind::Approval, true) => {
            let how = if denied(ask) { "Denied" } else { "Not approved" };
            answer.map_or(format!("*{}*", how), |note| format!("*{}:* {}", how, mrkdwn(note, SECTION_CHARS - 20)))
        }
        (AskKind::Approval, false) => match &ask.result {
            Some(result) => format!("*Approved.* {}.", mrkdwn(result, 200)),
            None if ask.running() => "*Approved.* It is running.".to_string(),
            None => "*Approved*".to_string(),
        },
        (_, true) => answer.map_or("*Dropped*".to_string(), |note| format!("*Dropped:* {}", mrkdwn(note, SECTION_CHARS - 20))),
        (AskKind::Decision, false) => format!("*Answer:* {}", mrkdwn(answer.unwrap_or("(none given)"), SECTION_CHARS - 20)),
        _ => answer.map_or("*Done*".to_string(), |note| format!("*Done:* {}", mrkdwn(note, SECTION_CHARS - 20))),
    };
    let mark = if dropped { ":heavy_minus_sign:" } else { ":white_check_mark:" };
    let chosen = if ask.kind == AskKind::Decision && !dropped { answer } else { None };
    let mut blocks = vec![header(&format!("{} {}", mark, ask.title)), byline(ask.kind, Some(&ask.created_at), from)];
    blocks.extend(body(ask, chosen, post));
    blocks.push(serde_json::json!({"type": "divider"}));
    blocks.push(section(outcome.clone()));
    if let Some(stages) = stages(&ask.stages) {
        blocks.push(section(stages));
    }
    blocks.push(context(&[closed_by(ask, owner)]));
    let plain = unescape(&outcome).replace('*', "");
    Card { text: format!("{}. {}", summary_line(ask.kind, &ask.title, from), escape(&crate::summary::truncate_chars(&plain, 300))), blocks }
}

/// An approved command's stages, a line each with a mark for its state and
/// a link where its program gave one; a stage that may not show in Slack is
/// left out. When they do not fit, the finished ones are counted on one line
/// first, then what is left is cut with a count of the rest.
fn stages(stages: &[asks::Stage]) -> Option<String> {
    let shown: Vec<&asks::Stage> = stages.iter().filter(|s| approvals::stage_shows(s)).collect();
    let line = |stage: &asks::Stage| {
        let mark = match stage.state.as_str() {
            "done" => ":white_check_mark:",
            "working" => ":large_blue_circle:",
            "blocked" => ":double_vertical_bar:",
            "error" => ":x:",
            _ => ":white_circle:",
        };
        let text = escape(&crate::summary::truncate_chars(&stage.text, 120));
        match stage.url.as_deref().filter(|u| is_link(u)) {
            Some(url) => format!("{} <{}|{}>", mark, url, text),
            None => format!("{} {}", mark, text),
        }
    };
    let mut lines: Vec<String> = shown.iter().map(|s| line(s)).collect();
    let length = |lines: &[String]| lines.iter().map(|l| l.chars().count() + 1).sum::<usize>();
    if length(&lines) > SECTION_CHARS {
        let done = shown.iter().filter(|s| s.state == "done").count();
        lines = shown.iter().filter(|s| s.state != "done").map(|s| line(s)).collect();
        if done > 0 {
            lines.insert(0, format!(":white_check_mark: {} done", done));
        }
    }
    let mut kept: Vec<String> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let more = format!("and {} more", lines.len() - i);
        if length(&kept) + l.chars().count() + 1 + more.chars().count() > SECTION_CHARS {
            kept.push(more);
            break;
        }
        kept.push(l.clone());
    }
    (!kept.is_empty()).then(|| kept.join("\n"))
}

/// Whether a decision's option asks the owner to say more: one ending in a
/// parenthesis that asks for words ("Adjust (say what)", "Redo (explain)",
/// "Change it (describe how)"), or "Other" and "Something else". A click on
/// it waits for their words. A parenthesis that only qualifies the option
/// ("Approve (details in context)", "Ship it (tell the team)") does not.
pub fn wants_words(option: &str) -> bool {
    let o = option.trim().to_lowercase();
    const ASKING: &[&str] = &["say what", "say how", "say which", "say why", "say more", "explain", "describe", "tell me", "specify"];
    let asks = o.rfind('(').is_some_and(|open| o.ends_with(')') && ASKING.iter().any(|k| o[open + 1..].starts_with(k)));
    asks || o == "other" || o.starts_with("other (") || o.starts_with("other:") || o == "something else" || o.starts_with("something else (")
}

/// A held choice with the owner's words.
fn with_words(answer: &str, words: &str) -> String {
    format!("{}: {}", answer, unescape(words).trim())
}

/// What the card's thread is told when a choice waits for words.
fn hold_text(answer: &str) -> String {
    format!(
        "You chose \u{201c}{}\u{201d}: say what in this thread, or in the channel, within {} minutes, and twapp sends your words with it. Without words it goes on its own then.",
        escape(answer),
        HOLD_FOR.num_minutes()
    )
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

fn bare(reply: &str) -> String {
    unescape(reply).trim().trim_end_matches(['.', '!']).to_lowercase()
}

/// Whether a reply on an approval request is a bare yes.
fn says_yes(reply: &str) -> bool {
    matches!(bare(reply).as_str(), "yes" | "y" | "yep" | "yeah" | "sure" | "ok" | "okay" | "approve" | "approved" | "go" | "go ahead" | "do it" | "lgtm" | "👍" | ":+1:" | ":thumbsup:" | ":white_check_mark:" | "✅")
}

/// Whether a reply on an approval request is a bare no, with nothing to
/// pass on.
fn says_no(reply: &str) -> bool {
    matches!(bare(reply).as_str(), "no" | "n" | "nope" | "deny" | "denied" | "stop" | "👎" | ":-1:" | ":thumbsdown:")
}

/// Whether a reply on an action says it is done.
pub fn says_done(reply: &str) -> bool {
    let text = unescape(reply).trim().trim_end_matches(['.', '!']).to_lowercase();
    matches!(text.as_str(), "done" | "✅" | "✔️" | "☑️") || CHECK_MARKS.iter().any(|m| text == format!(":{}:", m))
}

// --- Slack and the window, as the engine sees them -----------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum CallError {
    /// No answer within `CALL_TIMEOUT`: perhaps a keychain prompt.
    Hung(String),
    /// It may have done its work, as a send that printed no ts.
    Unsure(String),
    Failed(String),
    /// twapp could not keep its own state.
    Local(String),
    /// One session's asks could not take an answer: that post waits and
    /// tries again, and its route carries on.
    Session(String),
}

impl CallError {
    fn message(&self) -> &str {
        match self {
            Self::Hung(m) | Self::Unsure(m) | Self::Failed(m) | Self::Local(m) | Self::Session(m) => m,
        }
    }
}

/// How a failure is handled.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Trouble {
    /// Stop the route now: a keychain prompt, a send that may have posted,
    /// or state twapp cannot keep.
    Stop,
    /// It will not pass by itself (credentials, the channel, permissions):
    /// stop after `STOP_AFTER` in a row.
    Lasting,
    /// Retry on a growing wait.
    Passing,
}

fn trouble(error: &CallError) -> Trouble {
    let lower = error.message().to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    match error {
        CallError::Hung(_) | CallError::Unsure(_) | CallError::Local(_) => Trouble::Stop,
        _ if has(&["keychain", "keyring", "user interaction is not allowed", "no bot or user token"]) => Trouble::Stop,
        _ if has(&[
            "invalid_auth",
            "not_authed",
            "account_inactive",
            "token_revoked",
            "token_expired",
            "channel_not_found",
            "not_in_channel",
            "missing_scope",
            "is_archived",
            "restricted_action",
            "unknown flag",
            "unknown command",
        ]) =>
        {
            Trouble::Lasting
        }
        _ => Trouble::Passing,
    }
}

/// The wait after `count` failures in a row: one minute, doubling, at most
/// 30 minutes.
fn backoff(count: u32) -> Duration {
    BACKOFF.saturating_mul(1u32 << count.saturating_sub(1).min(10)).min(BACKOFF_MOST)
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

/// A button pressed in a posted card, as `slck watch clicks` lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Click {
    /// Its action_ts.
    pub at: String,
    pub channel: String,
    /// The ts of the message the button is in.
    pub message: String,
    pub user: String,
    pub action: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub ts: String,
    pub user: String,
    pub text: String,
}

/// Slack's side: `Slck` runs `slck`, tests use a fake.
pub trait Slack {
    fn post(&self, to: &Target, card: &Card) -> Result<Posted, CallError>;
    fn update(&self, to: &Target, ts: &str, card: &Card) -> Result<(), CallError>;
    /// Post a card as a reply in a message's thread.
    fn post_reply(&self, to: &Target, ts: &str, card: &Card) -> Result<Posted, CallError>;
    fn reply(&self, to: &Target, ts: &str, text: &str) -> Result<(), CallError>;
    /// The thread's messages after `since`, the parent included when Slack
    /// returns it.
    fn replies(&self, to: &Target, ts: &str, since: Option<&str>) -> Result<Vec<Reply>, CallError>;
    /// The channel's top-level posts after `oldest`, in any order.
    fn history(&self, to: &Target, oldest: &str) -> Result<Vec<Reply>, CallError>;
    /// Each (reaction, user id) on the message.
    fn reactions(&self, to: &Target, ts: &str) -> Result<Vec<(String, String)>, CallError>;
    fn permalink(&self, to: &Target, ts: &str) -> Result<String, CallError>;
    /// The button clicks in the channel after `since`, as the profile's
    /// listener received them: read from a local file, no call to Slack. An
    /// error when no listener keeps them (none runs for the profile, or slck
    /// predates clicks).
    fn clicks(&self, to: &Target, since: &str) -> Result<Vec<Click>, CallError>;
    /// Upload the files into the thread of the message at `ts`, as one
    /// reply with `comment`.
    fn attach(&self, to: &Target, ts: &str, files: &[String], comment: &str) -> Result<(), CallError>;
    /// Upload the file without posting it anywhere, for a card's image
    /// block to show. Returns its file id.
    fn upload(&self, to: &Target, file: &str) -> Result<String, CallError>;
}

/// A session's route as the window shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteShown {
    /// The route's name; none when no route matches the session.
    pub route: Option<String>,
    /// "Workspace #channel".
    pub label: Option<String>,
    /// `ok`, `failing` (its calls fail and are retried), `stopped` (until
    /// `twapp slack resume`), or `none`.
    pub state: String,
    /// The route's last error, while failing or stopped.
    pub error: Option<String>,
    /// Other routes the session matches too; the first in config.yaml wins.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
    /// The session's open items posted there, by id, with their cards' links.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub posted: BTreeMap<String, Option<String>>,
    /// Its open items not posted while the user is at the Mac.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<String>,
    /// Where its open items that name another route than the session's
    /// (`--route`) go, by id: "Workspace #channel".
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    /// Its open items that name a route config.yaml does not have, by id,
    /// with that name: they are not posted anywhere.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub missing: BTreeMap<String, String>,
}

impl RouteShown {
    pub fn of(route: Option<&SlackRoute>, state: Option<&RouteState>, also: Vec<String>) -> Self {
        match route {
            None => Self { route: None, label: None, state: "none".into(), error: None, also: Vec::new(), posted: BTreeMap::new(), held: Vec::new(), labels: BTreeMap::new(), missing: BTreeMap::new() },
            Some(route) => Self {
                route: Some(route.name.clone()),
                label: Some(route.label()),
                state: state.map_or("ok", RouteState::condition).to_string(),
                error: state.and_then(|s| s.error.as_ref()).map(|e| e.message.clone()),
                also,
                posted: BTreeMap::new(),
                held: Vec::new(),
                labels: BTreeMap::new(),
                missing: BTreeMap::new(),
            },
        }
    }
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
    /// The session is in the window and its agent runs.
    fn runs(&self, session: &str) -> bool;
    /// The session runs Codex, so what it is told goes through `cli::owed`.
    fn owes(&self, session: &str) -> bool;
    /// Paste the message into the session and submit it.
    fn send(&self, session: &str, text: &str);
    /// Where the user is, as far as the window can tell.
    fn signals(&self) -> Signals;
    /// Asks changed: show them again.
    fn changed(&self);
    /// Each session's route, as the panel and `twapp status` show it.
    fn show_routes(&self, routes: HashMap<String, RouteShown>);
}

// --- The engine ----------------------------------------------------------------

pub struct Engine<S: Slack> {
    pub routes: Vec<SlackRoute>,
    pub slack: S,
    pub state_path: PathBuf,
    polled: HashMap<(String, String), Instant>,
    retry_at: HashMap<String, Instant>,
    repos: HashMap<String, (Instant, Vec<String>)>,
    /// Sessions logged as matching more than one route, with those routes.
    spanning: HashMap<String, Vec<String>>,
    /// Each route's button clicks this pass, or why its listener takes none.
    clicks: HashMap<String, Result<Vec<Click>, String>>,
    /// Whether an approval request in Slack waits, or its command runs, so
    /// the next pass should come soon.
    pub urgent: bool,
    /// Decisions whose answer waits for the owner's next reply
    /// (`GATHER_FOR`): their threads are read every `GATHER_POLL`.
    /// The newest reply each waits on, and when this window first saw it:
    /// the pause is timed on the Mac's clock, not against Slack's.
    gathering: HashMap<(String, String), (String, Instant)>,
    /// When each post's upload last failed.
    attach_failed: HashMap<(String, String), Instant>,
    /// Whether this pass made its upload: one file per pass, so a slow
    /// upload holds up the reading of replies and clicks for one file only.
    uploaded: bool,
    /// Threads due this pass that wait for a later one.
    unread: BTreeSet<(String, String)>,
    /// Answered items whose threads this pass reads for later replies.
    late_due: BTreeSet<(String, String)>,
    /// Cards this pass may still post or edit for open decisions.
    cards_left: u32,
    /// Why the user is away, for each route that posts only then; none while
    /// they are at the Mac. As of the last pass.
    away: HashMap<String, Option<Away>>,
    /// Each session's open items this pass did not post for that.
    held: HashMap<String, Vec<String>>,
    /// Per session, where its items that name another route go, for the
    /// window (`RouteShown::labels`).
    labels: HashMap<String, BTreeMap<String, String>>,
    /// Per session, its open items that name a route config.yaml does not
    /// have, with that name (`RouteShown::missing`), and those logged.
    missing: HashMap<String, BTreeMap<String, String>>,
    missing_logged: BTreeSet<(String, String)>,
    /// Whether this pass left work for the next, which should come soon.
    pub behind: bool,
    /// What the threads taking clicks did with the cards (`clicks`).
    pub shared: std::sync::Arc<clicks::Shared>,
    /// Items `twapp decision bump` asked to remind of, with the request
    /// files, as of this pass.
    bumps: HashMap<(String, String), Vec<PathBuf>>,
    /// The local time of day at an instant, for the quiet hours.
    pub local_time: fn(chrono::DateTime<chrono::Utc>) -> chrono::NaiveTime,
    /// Reads GitHub for decisions answered by an approval there.
    pub github: Box<dyn super::on_github::Reader + Send>,
    /// When each route's channel was last read, and the last error reading
    /// it, logged once.
    pub channel_read: HashMap<String, Instant>,
    channel_error: HashMap<String, String>,
    /// Failed tries of each owner's post in a channel (`loose`).
    post_tries: HashMap<String, u32>,
    /// A notice to a channel post that hung this read (`loose`).
    notice_hung: Option<CallError>,
}

/// What one pass did with each route's calls.
#[derive(Default)]
struct Calls {
    ok: BTreeSet<String>,
    failed: BTreeSet<String>,
}

impl<S: Slack> Engine<S> {
    pub fn new(routes: Vec<SlackRoute>, slack: S, state_path: PathBuf) -> Self {
        Self { routes, slack, state_path, polled: HashMap::new(), retry_at: HashMap::new(), repos: HashMap::new(), spanning: HashMap::new(), clicks: HashMap::new(), urgent: false, attach_failed: HashMap::new(), uploaded: false, unread: BTreeSet::new(), late_due: BTreeSet::new(), gathering: HashMap::new(), away: HashMap::new(), held: HashMap::new(), labels: HashMap::new(), missing: HashMap::new(), missing_logged: BTreeSet::new(), cards_left: 0, behind: false, shared: Default::default(), bumps: HashMap::new(), local_time: |at| at.with_timezone(&chrono::Local).time(), github: Box::new(super::on_github::Gh), channel_read: HashMap::new(), channel_error: HashMap::new(), post_tries: HashMap::new(), notice_hung: None }
    }

    fn save(&mut self, state: &State) -> Result<(), CallError> {
        save_state(&self.state_path, state).map_err(CallError::Local)
    }

    /// One pass: post new items to their session's route, read the threads
    /// that are due, record answers, bring messages up to date, send answers
    /// to sessions that wait for input, and show each session its route.
    pub fn tick(&mut self, host: &dyn Host, now: chrono::DateTime<chrono::Utc>) {
        let mut state = load_state(&self.state_path);
        let mut changed = false;
        self.uploaded = false;
        self.urgent = false;
        self.cards_left = CARDS_PER_PASS;
        self.behind = false;
        self.look_for_user(host, now);
        for name in take_resume(&self.state_path) {
            if let Some(entry) = state.routes.get_mut(&name) {
                entry.error = None;
            }
            // Sends and uploads it left unconfirmed are made again.
            state.sending.retain(|s| s.route != name);
            for post in state.posts.iter_mut().filter(|p| p.route == name) {
                post.attaching.clear();
                post.whole = post.whole.take().filter(|w| *w != Whole::Unsure);
                post.whole_context = post.whole_context.take().filter(|w| *w != Whole::Unsure);
            }
            self.retry_at.remove(&name);
            log_line(&self.state_path, &format!("route {} resumed", name));
            changed = true;
        }
        self.bumps = pending_bumps(&self.state_path);
        for route in &self.routes {
            let settings = route.settings();
            let entry = state.routes.entry(route.name.clone()).or_insert_with(|| {
                changed = true;
                RouteState { settings: settings.clone(), since: now.to_rfc3339(), ..Default::default() }
            });
            if entry.settings != settings {
                // Changed settings make it another route: start again from
                // now, with calls allowed.
                *entry = RouteState { settings, since: now.to_rfc3339(), ..Default::default() };
                state.sending.retain(|s| s.route != route.name);
                self.retry_at.remove(&route.name);
                changed = true;
            }
        }
        // A send left unconfirmed by an earlier pass (the window quit while
        // making it) may have posted: stop its route rather than post again.
        for sending in state.sending.clone() {
            if let Some(entry) = state.routes.get_mut(&sending.route).filter(|e| !e.error.as_ref().is_some_and(|f| f.stopped)) {
                entry.error = Some(CallFailure {
                    at: now.to_rfc3339(),
                    message: format!(
                        "twapp stopped while posting item {} from {}, so it may be in the channel already; check, then run `twapp slack resume --route {}` to post it",
                        sending.ask, sending.session, sending.route
                    ),
                    count: 1,
                    stopped: true,
                    hung: false,
                });
                changed = true;
            }
        }
        if changed {
            if let Err(e) = save_state(&self.state_path, &state) {
                log::warn!("slack asks: {}", e);
            }
        }
        let mut calls = Calls::default();
        for route in self.routes.iter().map(|r| r.name.clone()).collect::<Vec<_>>() {
            if let Some(hung) = self.shared.take_hung(&route) {
                self.fail(&mut state, &route, hung, &mut calls, now);
            }
        }
        let (route_of, also) = self.pass(&mut state, host, &mut calls, now);
        let mut changed = false;
        for name in calls.ok.difference(&calls.failed) {
            if let Some(entry) = state.routes.get_mut(name).filter(|e| e.error.as_ref().is_some_and(|f| !f.stopped)) {
                entry.error = None;
                changed = true;
            }
        }
        changed |= self.restart_hung(&mut state, &calls, now);
        // A closed post is kept a while, even with an answer its session
        // never took: the session may be gone. One that cannot be followed
        // is dropped sooner.
        let before = state.posts.len();
        let older = |at: Option<&str>, age: chrono::Duration| {
            at.and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok()).is_some_and(|at| now - at.with_timezone(&chrono::Utc) > age)
        };
        let path = self.state_path.clone();
        state.posts.retain(|p| {
            let stuck = !p.closed && older(p.stuck_since.as_deref(), KEEP_STUCK);
            if stuck {
                log_line(&path, &format!("dropped post {} {} from {}: it could not be followed for {} days", p.kind.noun(), p.ask, p.session, KEEP_STUCK.num_days()));
            }
            !stuck && !older(p.closed_at.as_deref(), KEEP)
        });
        if changed || state.posts.len() != before {
            if let Err(e) = save_state(&self.state_path, &state) {
                log::warn!("slack asks: {}", e);
            }
        }
        self.gathering.retain(|key, _| state.posts.iter().any(|p| p.key() == *key && !p.closed));
        // Set during the pass by a picture Slack did not take yet.
        self.urgent |= state.posts.iter().any(|p| p.kind == AskKind::Approval && !p.closed) || !self.gathering.is_empty();
        host.show_routes(
            route_of
                .into_iter()
                .map(|(session, route)| {
                    let also = also.get(&session).cloned().unwrap_or_default();
                    let mut shown = RouteShown::of(route.as_ref(), route.as_ref().and_then(|r| state.routes.get(&r.name)), also);
                    shown.posted = state.posts.iter().filter(|p| p.session == session && !p.closed).map(|p| (p.ask.clone(), p.permalink.clone())).collect();
                    shown.held = self.held.remove(&session).unwrap_or_default();
                    shown.labels = self.labels.remove(&session).unwrap_or_default();
                    shown.missing = self.missing.remove(&session).unwrap_or_default();
                    (session, shown)
                })
                .collect(),
        );
    }

    /// Find out, for each route that posts only while the user is away,
    /// whether they are.
    fn look_for_user(&mut self, host: &dyn Host, now: chrono::DateTime<chrono::Utc>) {
        self.held.clear();
        let waiting: Vec<(String, Duration)> =
            self.routes.iter().filter(|r| r.when == SlackWhen::Away).map(|r| (r.name.clone(), Duration::from_secs(r.away_after * 60))).collect();
        if waiting.is_empty() {
            return;
        }
        let signals = host.signals();
        for (route, after) in waiting {
            let away = signals.away(now, after);
            let before = self.away.insert(route.clone(), away);
            if before != Some(away) {
                let what = match away {
                    Some(away) => format!("you are away ({}), so asks are posted", away.why()),
                    None => "you are at the Mac, so asks stay in the window".to_string(),
                };
                log_line(&self.state_path, &format!("route {}: {}", route, what));
            }
        }
    }

    /// Whether the route keeps its asks in the window: the user is there.
    fn holds(&self, route: &SlackRoute) -> bool {
        route.when == SlackWhen::Away && self.away.get(&route.name) == Some(&None)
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
        let stopped = match trouble(&error) {
            Trouble::Stop => true,
            Trouble::Lasting => count >= STOP_AFTER,
            Trouble::Passing => false,
        };
        log::warn!("slack asks, route {}: {}", route, error.message());
        log_line(&self.state_path, &format!("route {} call failed{}: {}", route, if stopped { ", stopped" } else { "" }, error.message()));
        entry.error = Some(CallFailure { at: now.to_rfc3339(), message: error.message().to_string(), count, stopped, hung: matches!(error, CallError::Hung(_)) });
        self.retry_at.insert(route.to_string(), Instant::now() + backoff(count));
        if let Err(e) = save_state(&self.state_path, state) {
            // The failure stays in memory: the wait above still holds.
            log::warn!("slack asks: {}", e);
        }
    }

    /// Start again the routes a call that did not answer stopped, once
    /// another route's call on the same profile has worked since: both read
    /// the same keychain entry. They wait as after any failure, longer each
    /// time one hangs again, and stay stopped after `HUNG_TRIES` in a row.
    /// Returns whether any route changed.
    fn restart_hung(&mut self, state: &mut State, calls: &Calls, now: chrono::DateTime<chrono::Utc>) -> bool {
        let worked: BTreeSet<String> = self.routes.iter().filter(|r| calls.ok.contains(&r.name) && !calls.failed.contains(&r.name)).map(|r| r.profile.clone()).collect();
        let mut any = false;
        for route in self.routes.iter().filter(|r| worked.contains(&r.profile)) {
            // One stopped in this very pass may have hung after that call.
            let unsent = state.sending.iter().any(|s| s.route == route.name);
            let Some(error) = state.routes.get_mut(&route.name).and_then(|e| e.error.as_mut()).filter(|f| f.stopped && f.hung && f.at != now.to_rfc3339() && !unsent) else { continue };
            if error.count >= HUNG_TRIES {
                // Only this route hangs: the user sees that it stopped.
                error.hung = false;
                log_line(&self.state_path, &format!("route {} stays stopped: {} calls in a row did not answer", route.name, error.count));
                any = true;
                continue;
            }
            error.stopped = false;
            self.retry_at.insert(route.name.clone(), Instant::now() + backoff(error.count));
            log_line(&self.state_path, &format!("route {} starts again in {} minutes: calls on its profile {} work, so no keychain prompt holds it", route.name, backoff(error.count).as_secs() / 60, route.profile));
            any = true;
        }
        any
    }

    /// Whether the route's clicks became unreadable moments ago, so its open
    /// cards stay as they are for now.
    fn settling(&self, state: &State, route: &str, now: chrono::DateTime<chrono::Utc>) -> bool {
        !self.pressable(route)
            && state.routes.get(route).and_then(|r| r.gap.as_ref()).filter(|g| g.to.is_none()).and_then(|g| chrono::DateTime::parse_from_rfc3339(&g.from).ok()).is_some_and(|from| now - from.with_timezone(&chrono::Utc) < LISTENER_GRACE)
    }

    /// Whether the route's cards carry buttons: its listener takes clicks.
    fn pressable(&self, route: &str) -> bool {
        matches!(self.clicks.get(route), Some(Ok(_)))
    }

    /// Read each route's clicks from its listener, for the routes in use:
    /// since its oldest open post, or from now when it has none.
    fn read_clicks(&mut self, state: &mut State, used: &BTreeSet<String>, now: chrono::DateTime<chrono::Utc>) {
        let mut clicks = HashMap::new();
        let mut changed = false;
        for route in self.routes.iter().filter(|r| used.contains(&r.name)) {
            let since = state
                .posts
                .iter()
                .filter(|p| p.route == route.name && !p.finished())
                .map(|p| p.ts.clone())
                .min_by_key(|ts| ts_key(ts))
                .unwrap_or_else(|| format!("{}.000000", now.timestamp()));
            let read = self.slack.clicks(&Target::from(route), &since).map_err(|e| e.message().to_string());
            let was = self.clicks.get(&route.name).map(|r| r.is_ok());
            if was != Some(read.is_ok()) {
                let line = match &read {
                    Ok(_) => format!("route {}: buttons on, the listener takes clicks", route.name),
                    Err(e) => format!("route {}: buttons off: {}", route.name, e),
                };
                log_line(&self.state_path, &line);
            }
            if let Some(entry) = state.routes.get_mut(&route.name) {
                let lasting = entry.gap.as_ref().is_some_and(|g| g.to.is_none());
                if read.is_ok() && lasting {
                    entry.gap = entry.gap.take().map(|g| Gap { to: Some(now.to_rfc3339()), ..g });
                    changed = true;
                } else if let Err(e) = &read {
                    let unsure = e.starts_with(NOT_STARTED);
                    if !lasting {
                        entry.gap = Some(Gap { from: now.to_rfc3339(), to: None, unsure });
                        changed = true;
                    } else if let Some(gap) = entry.gap.as_mut().filter(|g| g.unsure && !unsure) {
                        gap.unsure = false;
                        changed = true;
                    }
                }
            }
            clicks.insert(route.name.clone(), read);
        }
        self.clicks = clicks;
        if changed {
            let _ = save_state(&self.state_path, state);
        }
    }

    /// Pick the threads this pass reads: of those due, the longest unread,
    /// open items before answered ones.
    fn plan_reads(&mut self, state: &State, calls: &Calls, now: chrono::DateTime<chrono::Utc>) {
        // Open or answered, answered over an hour ago, last read, which.
        type Due = (bool, bool, Option<Instant>, (String, String));
        let mut due: Vec<Due> = state
            .posts
            .iter()
            .filter(|p| (!p.closed || p.watched(now)) && p.route_in(&self.routes).is_some() && !self.waits(state, &p.route, calls) && self.is_due(p, now))
            // Answered items: those answered in the last hour first, when
            // more of the owner's thoughts tend to follow.
            .map(|p| (p.closed, p.closed_for(now).is_some_and(|age| age >= LATE_FIRST), self.polled.get(&p.key()).copied(), p.key()))
            .collect();
        due.sort();
        let late = due.split_off(due.partition_point(|(closed, ..)| !closed));
        let room = READS_PER_PASS.saturating_sub(due.len()).min(LATE_READS_PER_PASS);
        self.late_due = late.into_iter().take(room).map(|(.., key)| key).collect();
        self.unread = due.into_iter().skip(READS_PER_PASS).map(|(.., key)| key).collect();
        self.behind |= !self.unread.is_empty();
    }

    /// Whether this pass has anything to do for the post.
    fn needs(&self, post: &Post) -> bool {
        !post.finished() || !post.late.is_empty() || self.late_due.contains(&post.key())
    }

    /// Take one of the pass's cards for an item; an approval's always goes.
    fn may_send(&mut self, kind: AskKind) -> bool {
        if kind == AskKind::Approval {
            return true;
        }
        if self.cards_left == 0 {
            self.behind = true;
            return false;
        }
        self.cards_left -= 1;
        true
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

    /// Returns each session's route, and the other routes it matches too.
    #[allow(clippy::type_complexity)]
    fn pass(
        &mut self,
        state: &mut State,
        host: &dyn Host,
        calls: &mut Calls,
        now: chrono::DateTime<chrono::Utc>,
    ) -> (HashMap<String, Option<SlackRoute>>, HashMap<String, Vec<String>>) {
        let hosted: Vec<String> = host.sessions();
        self.labels.clear();
        self.missing.clear();
        let mut names: HashMap<String, String> = HashMap::new();
        let mut efforts: HashMap<String, Option<String>> = HashMap::new();
        let mut route_of: HashMap<String, Option<SlackRoute>> = HashMap::new();
        let mut also_of: HashMap<String, Vec<String>> = HashMap::new();
        for session in &hosted {
            let name = host.name(session);
            let effort = host.effort(session);
            let repos = self.repos(session);
            let pinned = pinned_route(Path::new(session));
            let facts = SessionFacts { dir: session, name: &name, effort: effort.as_deref(), repos: &repos, pinned: pinned.as_deref() };
            let route = route_for(&self.routes, &facts).cloned();
            let also = route.as_ref().map(|r| also_matching(&self.routes, &facts, r)).unwrap_or_default();
            if self.spanning.get(session) != Some(&also) {
                if let (Some(route), false) = (&route, also.is_empty()) {
                    log_line(&self.state_path, &format!("{} matches routes {} and {}; posting to {}, the first in config.yaml", session, route.name, also.join(", "), route.name));
                }
                self.spanning.insert(session.clone(), also.clone());
            }
            route_of.insert(session.clone(), route);
            also_of.insert(session.clone(), also);
            names.insert(session.clone(), name);
            efforts.insert(session.clone(), effort);
        }
        let used: BTreeSet<String> = route_of
            .values()
            .flatten()
            .map(|r| r.name.clone())
            .chain(state.posts.iter().filter(|p| !p.finished()).map(|p| p.route.clone()))
            .collect();
        self.read_clicks(state, &used, now);
        self.plan_reads(state, calls, now);
        self.read_channels(state, calls, now);
        let mut sessions: BTreeSet<String> = hosted.iter().cloned().collect();
        sessions.extend(state.posts.iter().filter(|p| self.needs(p)).map(|p| p.session.clone()));
        // Approval requests first: a session waits on each.
        for (session, first) in sessions.iter().map(|s| (s.clone(), true)).chain(sessions.iter().map(|s| (s.clone(), false))) {
            let dir = PathBuf::from(&session);
            let name = names.get(&session).cloned().unwrap_or_else(|| host.name(&session));
            let effort = efforts.get(&session).cloned().unwrap_or_else(|| host.effort(&session));
            let from = Origin { session: &name, effort: effort.as_deref() };
            match if first { asks::end_stale_approvals(&dir) } else { Ok(false) } {
                Ok(true) => host.changed(),
                Ok(false) => {}
                Err(e) => log::warn!("approval requests of {}: {}", session, e),
            }
            // A file that does not parse is left alone, not read as empty.
            let asks = match asks::load_for_update(&dir) {
                Ok(asks) => asks,
                Err(e) => {
                    self.mark_stuck(state, &session, None, now, &e);
                    // Not read, and not holding up the others' turns.
                    for key in self.late_due.iter().filter(|(s, _)| *s == session) {
                        self.polled.insert(key.clone(), Instant::now());
                    }
                    continue;
                }
            };
            let turn = |kind: AskKind| (kind == AskKind::Approval) == first;
            let asks: Vec<Ask> = asks.into_iter().filter(|a| turn(a.kind)).collect();
            // Each item on its route: the session's, or the one it names.
            let own = route_of.get(&session).cloned().flatten();
            let mut by_route: Vec<(SlackRoute, Vec<Ask>)> = Vec::new();
            for ask in &asks {
                let route = match item_route(&self.routes, ask, own.as_ref()) {
                    Ok(Some(route)) => route,
                    Ok(None) => continue,
                    Err(name) => {
                        if ask.is_open() {
                            self.missing.entry(session.clone()).or_default().insert(ask.id.clone(), name.to_string());
                            if self.missing_logged.insert((session.clone(), ask.id.clone())) {
                                log_line(&self.state_path, &format!("{} {} from {} names route {}, which config.yaml does not have; not posted", ask.kind.noun(), ask.id, session, name));
                            }
                        }
                        continue;
                    }
                };
                if own.as_ref().is_none_or(|o| o.name != route.name) && ask.is_open() {
                    self.labels.entry(session.clone()).or_default().insert(ask.id.clone(), route.label());
                }
                match by_route.iter_mut().find(|(r, _)| r.name == route.name) {
                    Some((_, group)) => group.push(ask.clone()),
                    None => by_route.push((route.clone(), vec![ask.clone()])),
                }
            }
            for (route, group) in &by_route {
                self.post_new(state, &session, from, group, route, calls, now);
            }
            for index in 0..state.posts.len() {
                if state.posts[index].session != session || !self.needs(&state.posts[index]) || !turn(state.posts[index].kind) {
                    continue;
                }
                // Read again: a click may have answered it since the calls
                // before this one.
                let Ok(current) = asks::load_for_update(&dir) else { continue };
                let ask = current.into_iter().find(|a| a.id == state.posts[index].ask);
                let route = state.posts[index].route_in(&self.routes).cloned();
                if route.is_none() {
                    let ask_id = state.posts[index].ask.clone();
                    self.mark_stuck(state, &session, Some(&ask_id), now, "its route was removed or changed");
                } else if state.posts[index].stuck_since.take().is_some() {
                    let _ = save_state(&self.state_path, state);
                }
                let usable = route.as_ref().filter(|r| !self.waits(state, &r.name, calls));
                match self.follow(state, index, &dir, ask, from, usable, host, now) {
                    Ok(true) => {
                        if let Some(route) = usable {
                            calls.ok.insert(route.name.clone());
                        }
                    }
                    Ok(false) => {}
                    // The thread was read, and this session alone could not
                    // take the answer: the post keeps the error and reads the
                    // reply again, and the route carries on.
                    Err(CallError::Session(message)) => {
                        if let Some(route) = usable {
                            calls.ok.insert(route.name.clone());
                        }
                        if state.posts[index].error.as_ref() != Some(&message) {
                            log::warn!("slack asks: {}", message);
                            log_line(&self.state_path, &message);
                            state.posts[index].error = Some(message);
                            let _ = save_state(&self.state_path, state);
                        }
                    }
                    Err(e) => {
                        if let Some(route) = usable {
                            self.fail(state, &route.name, e, calls, now);
                        }
                    }
                }
            }
        }
        (route_of, also_of)
    }

    /// Note when the session's unfinished posts (or one of them) stopped
    /// being followable, once.
    fn mark_stuck(&mut self, state: &mut State, session: &str, ask: Option<&str>, now: chrono::DateTime<chrono::Utc>, why: &str) {
        let mut marked = false;
        for post in state.posts.iter_mut().filter(|p| p.session == session && !p.finished() && ask.is_none_or(|a| a == p.ask)) {
            if post.stuck_since.is_none() {
                post.stuck_since = Some(now.to_rfc3339());
                log_line(&self.state_path, &format!("cannot follow {} {} from {}: {}", post.kind.noun(), post.ask, session, why));
                marked = true;
            }
        }
        if marked {
            let _ = save_state(&self.state_path, state);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn post_new(&mut self, state: &mut State, session: &str, from: Origin, asks: &[Ask], route: &SlackRoute, calls: &mut Calls, now: chrono::DateTime<chrono::Utc>) {
        let since = state
            .routes
            .get(&route.name)
            .and_then(|r| chrono::DateTime::parse_from_rfc3339(&r.since).ok())
            .map(|d| d.with_timezone(&chrono::Utc))
            .unwrap_or(now);
        for ask in asks {
            let allowed = as_route_allows(ask, route);
            if allowed.asked.len() != ask.asked.len() {
                let refused: Vec<&str> = ask.asked.iter().filter(|a| !allowed.asked.iter().any(|b| b.id == a.id)).map(|a| a.id.as_str()).collect();
                if !state.posts.iter().any(|p| p.session == session && p.ask == ask.id) {
                    let why = if ask.kind == AskKind::Decision { format!("not among route {}'s people", route.name) } else { "but only a decision asks anyone".to_string() };
                    log_line(&self.state_path, &format!("{} {} from {} names {}, {}; not asked", ask.kind.noun(), ask.id, session, refused.join(", "), why));
                }
            }
            let ask = &allowed;
            let new = ask.is_open()
                && matches!(ask.kind, AskKind::Decision | AskKind::Approval)
                && chrono::DateTime::parse_from_rfc3339(&ask.created_at).is_ok_and(|at| at.with_timezone(&chrono::Utc) >= since)
                && !state.posts.iter().any(|p| p.session == session && p.ask == ask.id)
                && !state.sending.iter().any(|s| s.session == session && s.ask == ask.id);
            // A decision asked of a teammate is for someone else than the
            // user at the Mac, so it goes at once.
            if new && self.holds(route) && ask.asked.is_empty() {
                self.held.entry(session.to_string()).or_default().push(ask.id.clone());
                continue;
            }
            if !new || self.waits(state, &route.name, calls) || !self.may_send(ask.kind) {
                continue;
            }
            // Recorded before the send, so a window that quits during it
            // leaves a trace instead of posting the item again.
            state.sending.push(Sending { session: session.to_string(), ask: ask.id.clone(), route: route.name.clone(), at: now.to_rfc3339() });
            if let Err(e) = self.save(state) {
                state.sending.pop();
                self.fail(state, &route.name, e, calls, now);
                continue;
            }
            let pressable = self.pressable(&route.name) || self.settling(state, &route.name, now);
            let card = open_card(ask, from, &route.owner, pressable, None);
            let what = format!("{} {} from {}", ask.kind.noun(), ask.id, session);
            let sent = self.sendable(&card, &what);
            let root = follows(state, session, route, ask.kind, &ask.created_at);
            let send = |root: Option<&str>| {
                let send = |card: &Card| match root {
                    Some(root) => self.slack.post_reply(&Target::from(route), root, card),
                    None => self.slack.post(&Target::from(route), card),
                };
                match send(&sent) {
                    Err(e) if refuses_card(&e) => {
                        log_line(&self.state_path, &format!("Slack refused the card for {}: {}; posting it as text", what, e.message()));
                        send(&sent.plain())
                    }
                    other => other,
                }
            };
            let mut result = send(root.as_deref());
            // The card it follows was deleted: its thread ends, and the item
            // goes to the channel.
            let mut root = root;
            if let (Some(gone), Err(e)) = (root.clone(), &result) {
                if is_gone(e) {
                    log_line(&self.state_path, &format!("the card whose thread {} would follow is gone from Slack; posting it in the channel", what));
                    for p in state.posts.iter_mut().filter(|p| p.channel == route.channel && p.root() == gone) {
                        p.gone = true;
                    }
                    root = None;
                    result = send(None);
                }
            }
            let unsure = matches!(result, Err(CallError::Hung(_) | CallError::Unsure(_)));
            if !unsure {
                state.sending.retain(|s| !(s.session == session && s.ask == ask.id));
            }
            match result {
                Ok(posted) => {
                    calls.ok.insert(route.name.clone());
                    let under = root.as_deref().map(|r| format!(" in the thread of {}", r)).unwrap_or_default();
                    log_line(&self.state_path, &format!("posted {} {} from {} to route {} as {}{}", ask.kind.noun(), ask.id, session, route.name, posted.ts, under));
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
                        shown: card.digest(),
                        seen: Some(posted.ts),
                        closed: false,
                        closed_at: None,
                        answered_at: None,
                        acknowledge: false,
                        deliver: None,
                        clicks_seen: None,
                        error: None,
                        title: Some(for_slack(ask).0.title.clone()),
                        from: Some(PostedFrom { session: from.session.to_string(), effort: from.effort.map(str::to_string) }),
                        stuck_since: None,
                        attached: Vec::new(),
                        attaching: Vec::new(),
                        attach_error: None,
                        pictures: Default::default(),
                        not_on_card: Vec::new(),
                        shown_pictures: Vec::new(),
                        picture_refusals: 0,
                        picture_failures: 0,
                        taken: false,
                        whole: None,
                        whole_context: None,
                        thread: root.clone(),
                        late: Vec::new(),
                        gone: false,
                        asked: Post::asked_ids(ask),
                        reminders: 0,
                        reminded_at: None,
                        reminded: Vec::new(),
                        held: None,
                    });
                    // Its thread is empty: the first read can wait its turn.
                    self.polled.insert((session.to_string(), ask.id.clone()), Instant::now());
                    if let Err(e) = self.save(state) {
                        self.fail(state, &route.name, e, calls, now);
                    }
                }
                Err(e) => {
                    let e = if unsure {
                        CallError::Unsure(format!(
                            "{}; item {} from {} may be in the channel already: check, then run `twapp slack resume --route {}` to post it",
                            e.message(),
                            ask.id,
                            session,
                            route.name
                        ))
                    } else {
                        e
                    };
                    self.fail(state, &route.name, e, calls, now);
                }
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
        from: Origin,
        route: Option<&SlackRoute>,
        host: &dyn Host,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<bool, CallError> {
        let post = state.posts[index].clone();
        let from = post.origin(from);
        let mut called = false;
        // Recorded from a click by `clicks`, which leaves the rest to here.
        if let Some(answered) = ask.as_ref().filter(|a| !a.is_open() && !post.closed && !post.taken && a.closed_by.as_deref() == Some("slack")) {
            let entry = &mut state.posts[index];
            entry.taken = true;
            entry.error = None;
            if answered.kind != AskKind::Approval && entry.deliver.is_none() {
                entry.deliver = Some(answered.message());
            }
            self.save(state)?;
        }
        // Whom the decision asks, as the item says now (re-adding it with
        // --ask changes them) and the route allows.
        if let (Some(route), Some(item)) = (route, ask.as_mut()) {
            *item = as_route_allows(item, route);
        }
        if let Some(open) = ask.as_ref().filter(|a| a.is_open() && !post.closed && route.is_some()) {
            let asked = Post::asked_ids(open);
            if state.posts[index].asked != asked {
                state.posts[index].asked = asked;
                self.save(state)?;
            }
        }
        if route.is_some() {
            let to = post.target();
            if let Some(open) = ask.clone().filter(|a| a.is_open() && !post.closed) {
                if let Some(answered) = self.read_clicks_of(state, index, dir, &open, &to, &mut called, now)? {
                    ask = Some(answered);
                    host.changed();
                }
            }
            // A held choice ends when the item closes elsewhere, and goes on
            // alone once its time is up.
            if let Some(held) = state.posts[index].held.clone() {
                match ask.clone().filter(|a| a.is_open() && !post.closed) {
                    None => {
                        state.posts[index].held = None;
                        self.save(state)?;
                    }
                    Some(open) if chrono::DateTime::parse_from_rfc3339(&held.at).is_ok_and(|at| now - at.with_timezone(&chrono::Utc) >= HOLD_FOR) => {
                        called = true;
                        log_line(&self.state_path, &format!("no words came for \"{}\" on {} {} in {}; recording it alone", held.answer, open.kind.noun(), open.id, post.session));
                        let recorded = self.record(state, index, dir, &open, AskStatus::Done, &held.answer, &held.user, &held.link, true)?;
                        state.posts[index].held = None;
                        self.save(state)?;
                        if let Some(answered) = recorded {
                            ask = Some(answered);
                            host.changed();
                        }
                    }
                    Some(_) => {}
                }
            }
            if let Some(open) = ask.as_ref().filter(|a| a.is_open() && !post.closed) {
                if self.due(&post, now) {
                    called = true;
                    let mut answered = self.read_thread(state, index, dir, open, &to, now)?;
                    if answered.is_none() {
                        if let Some(route) = route {
                            answered = self.read_github(state, index, dir, open, route)?;
                        }
                    }
                    self.save(state)?;
                    if let Some(answered) = answered {
                        ask = Some(answered);
                        host.changed();
                    }
                }
            }
            // The whole of a long command first, so the same pass puts the
            // buttons on its card; then the whole of a long context.
            if let Some(whole) = ask.as_ref().filter(|a| a.is_open() && !post.closed && post.whole.is_none()).and_then(whole_command) {
                called = true;
                self.send_whole(state, index, &to, &whole, "command", |p| &mut p.whole)?;
            }
            if let Some(whole) = ask.as_ref().filter(|a| a.is_open() && !post.closed && post.whole_context.is_none()).and_then(|a| context_reply(&for_slack(a).0)) {
                called = true;
                self.send_whole(state, index, &to, &whole, "context", |p| &mut p.whole_context)?;
            }
            // Files first, so the card the same pass shows says where they are.
            if let Some(open) = ask.as_ref().filter(|a| a.is_open() && !post.closed) {
                called |= self.attach(state, index, open, &to)?;
            }
            // An approved command still running has its result to show.
            let closed = ask.as_ref().is_none_or(|a| !a.is_open() && !a.running());
            // A card closed before this was recorded keeps its `closed_at`.
            if state.posts[index].answered_at.is_none() && !state.posts[index].closed && ask.as_ref().is_none_or(|a| !a.is_open()) {
                state.posts[index].answered_at = Some(now.to_rfc3339());
                self.save(state)?;
            }
            if let Some(shown) = self.shared.shown(&post.ts) {
                state.posts[index].shown = shown;
            }
            let card = match ask.as_ref().filter(|a| a.is_open()) {
                Some(open) => {
                    // Only a listener gone for a while takes the buttons off.
                    let gap = state.routes.get(&post.route).and_then(|r| r.gap.as_ref()).filter(|g| !g.unsure && g.to.as_deref().is_some_and(|to| later(to, &post.posted_at)));
                    let card = |pressable| with_gap(open_card(open, from, &post.owner, pressable, Some(&state.posts[index])), gap);
                    let (now_card, with_buttons) = (card(self.pressable(&post.route)), card(true));
                    if self.settling(state, &post.route, now) && with_buttons.digest() == state.posts[index].shown { with_buttons } else { now_card }
                }
                None => closed_card(ask.as_ref(), post.kind, post.title.as_deref(), from, &post.owner, Some(&state.posts[index])),
            };
            let open = ask.as_ref().is_some_and(|a| a.is_open());
            let differs = card.digest() != state.posts[index].shown && !post.closed;
            if differs && (!open || self.may_send(post.kind)) {
                called = true;
                let shared = self.shared.clone();
                let _editing = shared.editing(&post.ts);
                let what = format!("{} {} from {}", post.kind.noun(), post.ask, post.session);
                let sent = self.sendable(&card, &what);
                let mut shown = card.digest();
                match self.slack.update(&to, &post.ts, &sent) {
                    Err(e) if refuses_card(&e) && sent.has_pictures() => {
                        // Slack would not take the card with its pictures:
                        // a new one still being processed, say, or one
                        // shown before whose file has gone. It goes with
                        // only the pictures it showed the last time Slack
                        // took it, and failing that with none. The pictures
                        // left out of the card Slack takes are the cause:
                        // the full card is tried again on the next pass,
                        // until `PICTURE_TRIES`; then they go into the
                        // thread, and the loop ends.
                        let kept_before = state.posts[index].shown_pictures.clone();
                        let mut fallbacks = Vec::new();
                        let partial = sent.keeping_pictures(&kept_before);
                        if partial.has_pictures() && partial.digest() != sent.digest() {
                            fallbacks.push(partial);
                        }
                        fallbacks.push(sent.without_pictures());
                        let mut taken = None;
                        for fallback in fallbacks {
                            match self.slack.update(&to, &post.ts, &fallback) {
                                Ok(()) => {
                                    taken = Some(fallback);
                                    break;
                                }
                                Err(e) if refuses_card(&e) => continue,
                                Err(e) => return Err(e),
                            }
                        }
                        match taken {
                            Some(fallback) => {
                                let kept = fallback.picture_ids();
                                let entry = &mut state.posts[index];
                                entry.picture_refusals += 1;
                                let out: Vec<String> = entry.pictures.iter().filter(|(_, id)| !kept.contains(id)).map(|(k, _)| k.clone()).collect();
                                if entry.picture_refusals >= PICTURE_TRIES {
                                    log_line(&self.state_path, &format!("Slack refused {} of the pictures on the card for {} {} times ({}); they go into its thread", out.len(), what, entry.picture_refusals, e.message()));
                                    entry.pictures.retain(|k, _| !out.contains(k));
                                    entry.not_on_card.extend(out);
                                    entry.shown_pictures = kept;
                                    entry.picture_refusals = 0;
                                } else {
                                    // Most often a picture just uploaded that
                                    // Slack is still processing: the next
                                    // pass comes soon after the first refusal.
                                    if entry.picture_refusals == 1 {
                                        self.urgent = true;
                                    }
                                    log_line(&self.state_path, &format!("Slack did not take {} of the pictures on the card for {} yet ({}; one just uploaded may still be processing); the card shows without them until the next pass", out.len(), what, e.message()));
                                }
                                // The card shown, so the full one is sent
                                // again on the next pass.
                                shown = fallback.digest();
                            }
                            None => {
                                // Refused even without pictures: not theirs.
                                log_line(&self.state_path, &format!("Slack refused the card for {}: {}; showing it as text", what, e.message()));
                                self.slack.update(&to, &post.ts, &sent.plain())?;
                            }
                        }
                    }
                    Err(e) if refuses_card(&e) => {
                        log_line(&self.state_path, &format!("Slack refused the card for {}: {}; showing it as text", what, e.message()));
                        self.slack.update(&to, &post.ts, &sent.plain())?;
                    }
                    Ok(()) => {
                        let entry = &mut state.posts[index];
                        entry.shown_pictures = sent.picture_ids();
                        entry.picture_refusals = 0;
                    }
                    Err(e) => return Err(e),
                }
                // The card meant, so a card shown as text is not sent again
                // on every pass.
                state.posts[index].shown = shown;
                self.save(state)?;
            }
            if closed && !state.posts[index].closed {
                state.posts[index].closed = true;
                state.posts[index].closed_at = Some(now.to_rfc3339());
                self.save(state)?;
            }
            if state.posts[index].acknowledge {
                called = true;
                self.slack.reply(&to, post.root(), &recorded_for(from.session))?;
                state.posts[index].acknowledge = false;
                self.save(state)?;
            }
            // A reminder of what is still open: asked for by `decision
            // bump`, or due by the route's `remind:` while the route posts.
            let still_open = ask.as_ref().filter(|a| a.is_open() && !state.posts[index].closed);
            match (route, still_open) {
                (Some(route), Some(open)) => {
                    let bumped = self.bumps.contains_key(&post.key());
                    let due = !self.holds(route) && route.remind.as_ref().is_some_and(|r| remind_due(&state.posts[index], r, now, (self.local_time)(now)));
                    if bumped || due {
                        called = true;
                        let text = reminder(open, &state.posts[index]);
                        let before = state.posts[index].clone();
                        {
                            let entry = &mut state.posts[index];
                            if !bumped {
                                entry.reminders += 1;
                            }
                            entry.reminded_at = Some(now.to_rfc3339());
                            entry.reminded.push(text.clone());
                            let over = entry.reminded.len().saturating_sub(REMINDERS_KEPT);
                            entry.reminded.drain(..over);
                        }
                        self.save(state)?;
                        let why = if bumped { "asked with `twapp decision bump`".to_string() } else { format!("reminder {} of {}", state.posts[index].reminders, route.remind.map(|r| r.times).unwrap_or_default()) };
                        let what = format!("{} {} from {}", post.kind.noun(), post.ask, post.session);
                        match self.slack.reply(&to, post.root(), &text) {
                            Ok(()) => log_line(&self.state_path, &format!("reminded the owner of {} in its thread ({})", what, why)),
                            // It may be in the thread: a reminder is posted at
                            // most once, as the whole of a command is.
                            Err(e @ (CallError::Hung(_) | CallError::Unsure(_))) => {
                                log_line(&self.state_path, &format!("the reminder of {} may be in its thread ({}): {}; not sent again", what, why, e.message()))
                            }
                            Err(e) => {
                                // Not posted: tried again once the route's
                                // calls go again, the request kept.
                                state.posts[index].reminders = before.reminders;
                                state.posts[index].reminded_at = before.reminded_at;
                                state.posts[index].reminded = before.reminded;
                                if let Err(local) = self.save(state) {
                                    log_line(&self.state_path, &format!("the reminder of {} failed and its count could not be put back: {}", what, local.message()));
                                }
                                return Err(e);
                            }
                        }
                        for file in self.bumps.remove(&post.key()).unwrap_or_default() {
                            let _ = std::fs::remove_file(file);
                        }
                    }
                }
                (_, None) => {
                    for file in self.bumps.remove(&post.key()).unwrap_or_default() {
                        let _ = std::fs::remove_file(file);
                    }
                }
                _ => {}
            }
            // Read in the pass that finds the answer too, and while an
            // approved command runs.
            let answered = ask.as_ref().is_none_or(|a| !a.is_open()) && post.kind != AskKind::Action;
            if answered && (self.late_due.remove(&post.key()) || (!post.closed && self.due(&post, now))) {
                called = true;
                self.polled.insert(post.key(), Instant::now());
                self.read_late(state, index, ask.as_ref(), &to)?;
            }
        }
        self.keep_late(state, index, dir, ask.as_ref(), host)?;
        if route.is_some() {
            called |= self.tell_late(state, index, dir, from, host)?;
        }
        if state.posts[index].deliver.is_some() || state.posts[index].late_waits() {
            let current = asks::load(dir).into_iter().find(|a| a.id == post.ask);
            let answer = state.posts[index].deliver.is_some();
            if answer && current.as_ref().is_some_and(|a| a.delivered_at.is_some()) {
                state.posts[index].deliver = None;
                self.save(state)?;
                log_line(&self.state_path, &format!("{} {} in {}: the session's wait took the answer", post.kind.noun(), post.ask, post.session));
            } else if let Some(closed) = current.as_ref().filter(|_| answer && host.owes(&post.session)) {
                // Kept for the session until its conversation shows it.
                let text = state.posts[index].deliver.clone().unwrap_or_default();
                match super::owed::owe_answer(dir, closed, &text) {
                    Ok(_) => {
                        state.posts[index].deliver = None;
                        self.save(state)?;
                        log_line(&self.state_path, &format!("{} {} in {}: the window sends the answer to its Codex thread", post.kind.noun(), post.ask, post.session));
                    }
                    // Tried again on the next pass.
                    Err(e) => log_line(&self.state_path, &format!("{} {} in {}: {}", post.kind.noun(), post.ask, post.session, e)),
                }
            } else if answer && current.as_ref().is_some_and(|a| a.left_to_wait(now)) {
                // A running wait reads the file every two seconds: it gets
                // the first chance, so the session is not told twice. Past
                // `asks::WAIT_FIRST`, or once the wait has ended, the window sends
                // it: told twice rather than not at all.
            } else if host.waits_for_input(&post.session) {
                // Taken off the list first: an answer is better sent once
                // than twice.
                // With every other answer the session has not been sent,
                // oldest first: a session busy for long would otherwise
                // take a turn for each.
                let before = state.posts.clone();
                let current = asks::load(dir);
                let taken = |p: &Post| current.iter().any(|a| a.id == p.ask && (a.delivered_at.is_some() || a.left_to_wait(now)));
                let mut messages = Vec::new();
                let mut replies = false;
                for p in state.posts.iter_mut().filter(|p| p.session == post.session) {
                    if p.deliver.is_some() && taken(p) {
                        // Its later replies follow the answer.
                        continue;
                    }
                    if let Some(message) = p.deliver.take() {
                        messages.push(message);
                        log_line(&self.state_path, &format!("sending the answer to {} {} to {}", p.kind.noun(), p.ask, p.session));
                    }
                    if p.late_waits() {
                        messages.push(late_message(p, current.iter().find(|a| a.id == p.ask)));
                        replies = true;
                        for late in p.late.iter_mut().filter(|l| !l.sent) {
                            late.sent = true;
                            log_line(&self.state_path, &format!("sending the later reply {} on {} {} to {}", late.reply.ts, p.kind.noun(), p.ask, p.session));
                        }
                        p.late.retain(|l| !l.done());
                    }
                }
                if let Err(e) = self.save(state) {
                    state.posts = before;
                    return Err(e);
                }
                host.send(&post.session, &together(messages, replies));
            }
        }
        Ok(called)
    }

    /// Posts the whole of something too long for a card in the card's
    /// thread, at most once: `slot` is recorded as unsure before the call, so
    /// a window that quits during it, or a call that hangs, does not post it
    /// again (`twapp slack resume` does).
    fn send_whole(&mut self, state: &mut State, index: usize, to: &Target, whole: &Card, what: &str, slot: fn(&mut Post) -> &mut Option<Whole>) -> Result<(), CallError> {
        let post = state.posts[index].clone();
        *slot(&mut state.posts[index]) = Some(Whole::Unsure);
        self.save(state)?;
        let stands = match self.slack.post_reply(to, post.root(), whole) {
            Ok(posted) => Some(Whole::InThread(posted.permalink)),
            Err(e) if refuses_card(&e) => {
                log_line(&self.state_path, &format!("Slack refused the whole {} of {} {} from {}: {}; it is in the window", what, post.kind.noun(), post.ask, post.session, e.message()));
                Some(Whole::Refused)
            }
            Err(e @ (CallError::Hung(_) | CallError::Unsure(_))) => {
                log_line(&self.state_path, &format!("the whole {} of {} {} from {} may be in its thread: {}; not sent again", what, post.kind.noun(), post.ask, post.session, e.message()));
                Some(Whole::Unsure)
            }
            Err(e) => {
                *slot(&mut state.posts[index]) = None;
                self.save(state)?;
                return Err(e);
            }
        };
        *slot(&mut state.posts[index]) = stands;
        self.save(state)
    }

    /// Read an answered item's thread and take each of the owner's replies
    /// not read yet, oldest first. A reply taken and the newest one seen are
    /// saved together, so none is taken twice, also across a restart.
    fn read_late(&mut self, state: &mut State, index: usize, ask: Option<&Ask>, to: &Target) -> Result<(), CallError> {
        let post = state.posts[index].clone();
        let what = format!("{} {} in {}", post.kind.noun(), post.ask, post.session);
        let mut replies = match self.slack.replies(to, post.root(), post.seen.as_deref()) {
            Ok(replies) => replies,
            // The card was deleted: its own end, not the route's failure.
            Err(e) if is_gone(&e) => {
                let whose = if post.thread.is_some() { "the card whose thread it is in" } else { "its message" };
                log_line(&self.state_path, &format!("{} of {} is gone from Slack; its thread is not read again", whose, what));
                state.posts[index].gone = true;
                return self.save(state);
            }
            Err(e) => return Err(e),
        };
        let until = next_in_thread(state, &post);
        replies.retain(|r| owns_reply(&post, until.as_deref(), &r.ts));
        if replies.is_empty() {
            return Ok(());
        }
        replies.sort_by_key(|r| ts_key(&r.ts));
        for reply in replies {
            if !twapps_own(&post, &reply.text) {
                if !post.may_answer(&reply.user) {
                    log_line(&self.state_path, &format!("ignored a reply from {} on {}", reply.user, what));
                } else {
                    let link = match reply_link(&post, &reply.ts) {
                        Some(link) => link,
                        None => self.slack.permalink(to, &reply.ts)?,
                    };
                    // The answer itself, when the window quit between
                    // recording it and noting the reply as seen.
                    let answer = ask.and_then(|a| a.source.as_deref()).is_some_and(|s| s == source(&reply.user, &link));
                    if !answer {
                        log_line(&self.state_path, &format!("a later reply on {}: {}", what, link));
                        let user = (reply.user != post.owner).then(|| reply.user.clone());
                        let reply = LaterReply { ts: reply.ts.clone(), text: unescape(&reply.text).trim().to_string(), link, user };
                        state.posts[index].late.push(Late { reply, kept: false, told: false, told_kept: false, sent: false });
                    }
                }
            }
            state.posts[index].seen = Some(reply.ts);
        }
        self.save(state)
    }

    /// Keep later replies on the session's item. One that cannot be written
    /// is tried again on the next pass and goes to the session all the same.
    fn keep_late(&mut self, state: &mut State, index: usize, dir: &Path, ask: Option<&Ask>, host: &dyn Host) -> Result<(), CallError> {
        let post = &state.posts[index];
        let new: Vec<LaterReply> = post.late.iter().filter(|l| !l.kept).map(|l| l.reply.clone()).collect();
        if new.is_empty() {
            return Ok(());
        }
        let result = match ask {
            None => Ok(()),
            Some(ask) => asks::update(dir, &ask.id, |a| {
                for reply in new {
                    if !a.later_replies.iter().any(|r| r.ts == reply.ts) {
                        a.later_replies.push(reply);
                    }
                }
                Ok(())
            })
            .map(|_| host.changed()),
        };
        let entry = &mut state.posts[index];
        match result {
            Ok(()) => {
                entry.late.iter_mut().for_each(|l| l.kept = true);
                entry.late.retain(|l| !l.done());
                entry.error = None;
            }
            Err(e) => {
                let message = format!("{} on {} {} in {}: {}", KEEPING, entry.kind.noun(), entry.ask, entry.session, e);
                if entry.error.as_ref() == Some(&message) {
                    return Ok(());
                }
                log_line(&self.state_path, &message);
                entry.error = Some(message);
            }
        }
        self.save(state)
    }

    /// Tell the thread that later replies were picked up, or that the
    /// session they are for does not run. Returns whether a call was made.
    fn tell_late(&mut self, state: &mut State, index: usize, dir: &Path, from: Origin, host: &dyn Host) -> Result<bool, CallError> {
        let post = &state.posts[index];
        let runs = host.runs(&post.session);
        let due = |l: &Late| if runs || l.sent { !l.told } else { !l.told_kept };
        let new: Vec<&Late> = post.late.iter().filter(|l| due(l)).collect();
        if new.is_empty() {
            return Ok(false);
        }
        let kept = !runs && new.iter().any(|l| !l.sent);
        let text = late_told(&new, from.session, post.kind, kept, dir.is_dir());
        let to = post.target();
        self.slack.reply(&to, post.root(), &text)?;
        let entry = &mut state.posts[index];
        for late in entry.late.iter_mut().filter(|l| due(l)) {
            late.told = true;
            late.told_kept = kept;
        }
        entry.late.retain(|l| !l.done());
        self.save(state)?;
        Ok(true)
    }

    /// The card to send: the card, or its text when it breaks one of Block
    /// Kit's limits, which Slack would refuse.
    fn sendable(&self, card: &Card, what: &str) -> Card {
        match card.over_limits() {
            Some(why) => {
                log_line(&self.state_path, &format!("the card for {} has {}, past Block Kit's limits; sending it as text", what, why));
                card.plain()
            }
            None => card.clone(),
        }
    }

    /// Take the owner's first click that answers the item. Clicks by anyone
    /// else, and clicks that answer nothing, are logged and passed over. The
    /// newest click handled moves past a click only once it is handled, as
    /// for replies. Returns the item as recorded.
    #[allow(clippy::too_many_arguments)]
    fn read_clicks_of(&mut self, state: &mut State, index: usize, dir: &Path, ask: &Ask, to: &Target, called: &mut bool, now: chrono::DateTime<chrono::Utc>) -> Result<Option<Ask>, CallError> {
        let post = state.posts[index].clone();
        let Some(Ok(all)) = self.clicks.get(&post.route) else { return Ok(None) };
        let mut clicks: Vec<Click> = all
            .iter()
            .filter(|c| c.channel == post.channel && c.message == post.ts && post.clicks_seen.as_deref().is_none_or(|seen| newer(&c.at, seen)))
            .cloned()
            .collect();
        clicks.sort_by_key(|c| ts_key(&c.at));
        let mut passed = false;
        let mut outcome = Ok(None);
        for click in clicks {
            let answer = if post.may_answer(&click.user) { clicked(ask, &click.action, &click.value) } else { None };
            let Some(answer) = answer else {
                log_line(&self.state_path, &format!("ignored a click on {} by {} on {} {} in {}", click.action, click.user, ask.kind.noun(), ask.id, post.session));
                state.posts[index].clicks_seen = Some(click.at.clone());
                passed = true;
                continue;
            };
            let link = match &post.permalink {
                Some(link) => Ok(link.clone()),
                None => {
                    *called = true;
                    self.slack.permalink(to, &post.ts)
                }
            };
            if ask.kind == AskKind::Decision && !denies(&click.action) && wants_words(&answer) {
                // Held for the owner's words: in the thread, or in the channel.
                let link = link?;
                *called = true;
                self.slack.reply(to, post.root(), &hold_text(&answer))?;
                log_line(&self.state_path, &format!("holding the choice \"{}\" on {} {} in {} for the owner's words", answer, ask.kind.noun(), ask.id, post.session));
                state.posts[index].held = Some(Held { answer, user: click.user.clone(), link, at: now.to_rfc3339() });
                state.posts[index].clicks_seen = Some(click.at.clone());
                passed = true;
                break;
            }
            outcome = link.and_then(|link| self.record(state, index, dir, ask, if denies(&click.action) { AskStatus::Dropped } else { AskStatus::Done }, &answer, &click.user, &link, false));
            if outcome.as_ref().is_ok_and(|r| r.is_some()) {
                state.posts[index].held = None;
            }
            if outcome.is_ok() {
                state.posts[index].clicks_seen = Some(click.at.clone());
                passed = true;
            }
            break;
        }
        // Saved even when the answering click failed, so the clicks passed
        // over before it are not passed over again.
        if passed {
            self.save(state)?;
        }
        outcome
    }

    /// Upload one of the item's files: one per pass across every post, so
    /// the others follow on later passes. A picture goes up first, shared
    /// nowhere, for the card to show (`upload`); any other file goes into
    /// the thread as its own reply. A file gone, or one twapp does not
    /// upload (`uploadable`), is noted once. A thread upload is recorded in
    /// `attaching` before the call, so one that may have gone up is not
    /// sent again until `twapp slack resume`; a picture's upload shows
    /// nowhere until the card does, so one that may have gone up is simply
    /// made again. A failed upload is kept on the post and tried again
    /// after `ATTACH_RETRY`; it never fails the route, so a profile that
    /// cannot upload still posts and reads. Returns whether a call was made.
    fn attach(&mut self, state: &mut State, index: usize, ask: &Ask, to: &Target) -> Result<bool, CallError> {
        let post = state.posts[index].clone();
        let what = format!("{} {} from {}", post.kind.noun(), post.ask, post.session);
        let mut card_due: Vec<(String, String)> = Vec::new();
        let mut thread_due: Vec<(String, String)> = Vec::new();
        let mut noted = Vec::new();
        for path in &ask.attachments {
            let (key, why) = match upload_of(path, Some(&post)) {
                Upload::Due { key, card: true } => {
                    card_due.push((key, path.clone()));
                    continue;
                }
                Upload::Due { key, card: false } => {
                    thread_due.push((key, path.clone()));
                    continue;
                }
                Upload::OnCard(_) | Upload::Done | Upload::Unsure => continue,
                Upload::Gone => (format!("{}|missing", path), "the file is gone".to_string()),
                Upload::Refused(why) => (format!("{}|refused", path), why),
            };
            if !post.attached.contains(&key) {
                log_line(&self.state_path, &format!("cannot attach {} to {}: {}", path, what, why));
                noted.push(key);
            }
        }
        let failed = (post.session.clone(), post.ask.clone());
        let nothing_due = card_due.is_empty() && thread_due.is_empty();
        let stale = nothing_due && post.attach_error.is_some();
        if !noted.is_empty() || stale {
            state.posts[index].attached.extend(noted);
            if stale {
                // Nothing left to upload: the error no longer applies.
                state.posts[index].attach_error = None;
                self.attach_failed.remove(&failed);
            }
            self.save(state)?;
        }
        if nothing_due || self.uploaded || self.attach_failed.get(&failed).is_some_and(|at| at.elapsed() < ATTACH_RETRY) {
            return Ok(false);
        }
        // One file per call and per pass: a slow one holds up neither the
        // others nor the reading of the route for longer than its own upload.
        self.uploaded = true;
        if let Some((key, path)) = card_due.first() {
            let name = file_name(path);
            let result = self.slack.upload(to, path);
            let entry = &mut state.posts[index];
            match result {
                Ok(id) => {
                    log_line(&self.state_path, &format!("uploaded {} for the card of {}", name, what));
                    self.attach_failed.remove(&failed);
                    entry.pictures.retain(|k, _| !k.starts_with(&format!("{}|", path)));
                    entry.pictures.insert(key.clone(), id);
                    entry.attach_error = None;
                    entry.picture_failures = 0;
                }
                Err(e) if e.message().contains("unknown command") || e.message().contains(NO_UPLOAD_ID) => {
                    // An slck that cannot upload without posting (before
                    // 3.2.95), or does not say what it uploaded: every
                    // picture goes into the thread, where an upload is
                    // recorded before it is made.
                    log_line(&self.state_path, &format!("slck cannot upload a picture for the card ({}); the pictures of {} go into its thread", e.message(), what));
                    entry.not_on_card.extend(card_due.iter().map(|(k, _)| k.clone()));
                }
                Err(e @ CallError::Local(_)) => return Err(e),
                Err(e) => {
                    // Each failed try may still have uploaded a copy that
                    // shows nowhere, so the tries are bounded: then the
                    // picture goes into the thread.
                    entry.picture_failures += 1;
                    let message = format!("uploading {}: {}", name, e.message());
                    if entry.picture_failures >= PICTURE_TRIES {
                        log_line(&self.state_path, &format!("{}: {}; {} failed uploads in a row, so {} goes into the thread", what, message, entry.picture_failures, name));
                        entry.not_on_card.push(key.clone());
                        entry.picture_failures = 0;
                    } else {
                        self.attach_failed.insert(failed, Instant::now());
                    }
                    if entry.attach_error.as_ref() != Some(&message) {
                        log_line(&self.state_path, &format!("{}: {}; trying again in {} minutes", what, message, ATTACH_RETRY.as_secs() / 60));
                        entry.attach_error = Some(message);
                    }
                }
            }
            self.save(state)?;
            return Ok(true);
        }
        let (key, path) = thread_due.swap_remove(0);
        let (files, keys) = (vec![path], vec![key]);
        state.posts[index].attaching.extend(keys.iter().cloned());
        self.save(state)?;
        let names: Vec<String> = files.iter().map(|f| file_name(f)).collect();
        let comment = format!("File for this {}: {}", ask.kind.noun(), names.join(", "));
        let result = self.slack.attach(to, post.root(), &files, &comment);
        let entry = &mut state.posts[index];
        match result {
            Ok(()) => {
                log_line(&self.state_path, &format!("attached {} to {}", names.join(", "), what));
                self.attach_failed.remove(&failed);
                entry.attaching.retain(|k| !keys.contains(k));
                entry.attached.extend(keys);
                entry.attach_error = None;
            }
            Err(e @ (CallError::Hung(_) | CallError::Unsure(_))) => {
                // Left in `attaching`: the card says they may be there.
                log_line(&self.state_path, &format!("the upload of {} to {} may have finished: {}; not made again", names.join(", "), what, e.message()));
                self.attach_failed.remove(&failed);
                entry.attach_error = None;
            }
            Err(e) => {
                entry.attaching.retain(|k| !keys.contains(k));
                if let CallError::Local(_) = e {
                    self.save(state)?;
                    return Err(e);
                }
                self.attach_failed.insert(failed, Instant::now());
                let message = format!("uploading {}: {}", names.join(", "), e.message());
                if entry.attach_error.as_ref() != Some(&message) {
                    log_line(&self.state_path, &format!("{}: {}; trying again in {} minutes", what, message, ATTACH_RETRY.as_secs() / 60));
                    entry.attach_error = Some(message);
                }
            }
        }
        self.save(state)?;
        Ok(true)
    }

    fn due(&mut self, post: &Post, now: chrono::DateTime<chrono::Utc>) -> bool {
        let key = (post.session.clone(), post.ask.clone());
        let due = !self.unread.contains(&key) && self.is_due(post, now);
        if due {
            self.polled.insert(key, Instant::now());
        }
        due
    }

    fn is_due(&self, post: &Post, now: chrono::DateTime<chrono::Utc>) -> bool {
        if !post.closed && self.gathering.contains_key(&post.key()) {
            return self.polled.get(&post.key()).is_none_or(|at| at.elapsed() >= GATHER_POLL);
        }
        if let Some(age) = post.closed_for(now) {
            let every = if age < LATE_FIRST { POLL_LATE_FIRST } else { POLL_LATE };
            return self.polled.get(&post.key()).is_none_or(|at| at.elapsed() >= every);
        }
        let recent = chrono::DateTime::parse_from_rfc3339(&post.posted_at).is_ok_and(|at| now - at.with_timezone(&chrono::Utc) < RECENT);
        let every = if recent { POLL_RECENT } else { POLL_LATER };
        self.polled.get(&(post.session.clone(), post.ask.clone())).is_none_or(|at| at.elapsed() >= every)
    }

    /// Read the thread for the owner's answer and record the first one.
    /// Returns the item as recorded. The newest reply seen moves past a
    /// reply only once it is handled, so a call that fails on the way leaves
    /// it to be read again.
    fn read_thread(&mut self, state: &mut State, index: usize, dir: &Path, ask: &Ask, to: &Target, now: chrono::DateTime<chrono::Utc>) -> Result<Option<Ask>, CallError> {
        let post = state.posts[index].clone();
        let until = next_in_thread(state, &post);
        let mut replies: Vec<Reply> = self
            .slack
            .replies(to, post.root(), post.seen.as_deref())?
            .into_iter()
            .filter(|r| owns_reply(&post, until.as_deref(), &r.ts) && !twapps_own(&post, &r.text))
            .collect();
        replies.sort_by_key(|r| ts_key(&r.ts));
        let later = replies.clone();
        // Kept only while this read still finds replies to wait on: one
        // deleted, or no longer an answer, ends the wait.
        let gathered = self.gathering.remove(&post.key());
        for reply in replies {
            let skip = if !post.may_answer(&reply.user) {
                Some(format!("ignored a reply from {}", reply.user))
            } else if reply.text.trim().is_empty() {
                Some("ignored a reply with no text".to_string())
            } else if reply.user == post.owner && addresses_someone(&reply.text) {
                Some("ignored a reply that opens by addressing someone (a question to them, not an answer)".to_string())
            } else if ask.kind == AskKind::Action && !says_done(&reply.text) {
                Some("a reply that does not say done".to_string())
            } else {
                None
            };
            if let Some(skip) = skip {
                log_line(&self.state_path, &format!("{} on {} {} in {}", skip, ask.kind.noun(), ask.id, post.session));
                state.posts[index].seen = Some(reply.ts.clone());
                continue;
            }
            if ask.kind == AskKind::Approval && says_yes(&reply.text) {
                // Only the button names the command it approves.
                self.slack.reply(to, post.root(), NOT_APPROVED)?;
                log_line(&self.state_path, &format!("a reply that says yes to {} {} in {}: pointed to the button", ask.kind.noun(), ask.id, post.session));
                state.posts[index].seen = Some(reply.ts.clone());
                continue;
            }
            // A decision takes every reply the owner writes until
            // `GATHER_FOR` passes without another, as one answer.
            let mut more: Vec<Reply> = Vec::new();
            if ask.kind == AskKind::Decision {
                // Each within `GATHER_FOR` of the one before; a reply
                // after a longer pause is a later note.
                let mut last = ts_key(&reply.ts).0;
                for r in later.iter().filter(|r| newer(&r.ts, &reply.ts) && post.may_answer(&r.user) && !r.text.trim().is_empty() && !(r.user == post.owner && addresses_someone(&r.text))) {
                    let at = ts_key(&r.ts).0;
                    if at.saturating_sub(last) as i64 > GATHER_FOR.num_seconds() {
                        break;
                    }
                    last = at;
                    more.push(r.clone());
                }
                let newest = more.last().map_or(reply.ts.as_str(), |r| r.ts.as_str()).to_string();
                // Quiet once this window has seen the newest reply for
                // `GATHER_FOR`, or when Slack's time says it was already
                // that old when first read (the window was not running).
                let quiet = match &gathered {
                    Some((ts, seen)) if *ts == newest => seen.elapsed().as_secs() as i64 >= GATHER_FOR.num_seconds(),
                    _ => chrono::DateTime::from_timestamp(ts_key(&newest).0 as i64, 0).is_none_or(|at| now - at >= GATHER_FOR),
                };
                if !quiet {
                    if gathered.is_none() {
                        log_line(&self.state_path, &format!("waiting for more replies on {} {} in {} before recording its answer", ask.kind.noun(), ask.id, post.session));
                    }
                    let entry = match gathered {
                        Some((ts, seen)) if ts == newest => (ts, seen),
                        _ => (newest, Instant::now()),
                    };
                    self.gathering.insert(post.key(), entry);
                    self.urgent = true;
                    return Ok(None);
                }
            }
            let words = std::iter::once(&reply).chain(more.iter()).map(|r| unescape(&r.text).trim().to_string()).collect::<Vec<_>>();
            let held = state.posts[index].held.as_ref().map(|h| h.answer.clone());
            let (status, answer) = match (ask.kind, held) {
                (AskKind::Decision, Some(held)) => (AskStatus::Done, with_words(&held, &words.join("\n\n"))),
                (AskKind::Decision, None) => (AskStatus::Done, std::iter::once(pick(ask, &reply.text)).chain(words[1..].iter().cloned()).collect::<Vec<_>>().join("\n\n")),
                (AskKind::Approval, _) => (AskStatus::Dropped, if says_no(&reply.text) { String::new() } else { unescape(&reply.text).trim().to_string() }),
                _ => (AskStatus::Done, String::new()),
            };
            let link = match reply_link(&post, &reply.ts) {
                Some(link) => link,
                None => self.slack.permalink(to, &reply.ts)?,
            };
            // Past the reply only once it is recorded.
            let recorded = self.record(state, index, dir, ask, status, &answer, &reply.user, &link, true)?;
            // One the item closed before is left for `read_late`.
            if recorded.is_some() {
                state.posts[index].seen = Some(more.last().map_or(&reply.ts, |r| &r.ts).clone());
                state.posts[index].held = None;
            }
            return Ok(recorded);
        }
        if ask.kind == AskKind::Action {
            let checked = self.slack.reactions(to, &post.ts)?.into_iter().any(|(name, user)| user == post.owner && CHECK_MARKS.contains(&name.as_str()));
            if checked {
                let link = match &post.permalink {
                    Some(link) => link.clone(),
                    None => self.slack.permalink(to, &post.ts)?,
                };
                let owner = post.owner.clone();
                return self.record(state, index, dir, ask, AskStatus::Done, "", &owner, &link, true);
            }
        }
        Ok(None)
    }

    /// Record the answer in the session's asks. `None` when the item closed
    /// or went since it was read; an error when it is still open but could
    /// not be recorded, so the reply is read again. With `acknowledge` the
    /// thread is told; a click shows on the card itself.
    #[allow(clippy::too_many_arguments)]
    fn record(&self, state: &mut State, index: usize, dir: &Path, ask: &Ask, status: AskStatus, answer: &str, user: &str, link: &str, acknowledge: bool) -> Result<Option<Ask>, CallError> {
        let recorded = close_from_slack(dir, ask, status, answer, user, &state.posts[index].owner, link);
        self.take_recorded(state, index, dir, ask, recorded, link, acknowledge)
    }

    /// What `record` does with the item once it tried to close it.
    #[allow(clippy::too_many_arguments)]
    fn take_recorded(&self, state: &mut State, index: usize, dir: &Path, ask: &Ask, recorded: Result<Ask, String>, link: &str, acknowledge: bool) -> Result<Option<Ask>, CallError> {
        match recorded {
            Ok(recorded) => {
                log_line(&self.state_path, &format!("recorded {} {} in {} from {}", ask.kind.noun(), ask.id, state.posts[index].session, link));
                // The process that asked for an approval reads the answer.
                state.posts[index].taken = true;
                if ask.kind != AskKind::Approval {
                    state.posts[index].acknowledge = acknowledge;
                    state.posts[index].deliver = Some(recorded.message());
                }
                state.posts[index].error = None;
                Ok(Some(recorded))
            }
            Err(e) => {
                let still_open = asks::load_for_update(dir).map(|asks| asks.iter().any(|a| a.id == ask.id && a.is_open()));
                if still_open == Ok(false) {
                    // Answered or removed elsewhere since it was read: the
                    // message follows that instead.
                    log_line(&self.state_path, &format!("not recording {} {}: {}", ask.kind.noun(), ask.id, e));
                    return Ok(None);
                }
                Err(CallError::Session(format!("recording the answer to {} {} in {}: {}", ask.kind.noun(), ask.id, state.posts[index].session, e)))
            }
        }
    }
}

/// Read GitHub for an open decision that asks for an approval there, and
/// record the first answer one of the people it asks gave under a GitHub
/// login the route's `people:` gives them. GitHub is read with the thread,
/// on the same schedule.
impl<S: Slack> Engine<S> {
    fn read_github(&mut self, state: &mut State, index: usize, dir: &Path, ask: &Ask, route: &SlackRoute) -> Result<Option<Ask>, CallError> {
        let Some(on) = ask.on_github.as_ref().filter(|_| ask.kind == AskKind::Decision) else { return Ok(None) };
        // Each person the post asks, with the login the user listed for them.
        let people: Vec<(&asks::Asked, String)> = ask
            .asked
            .iter()
            .filter(|a| state.posts[index].asked.contains(&a.id))
            .filter_map(|a| route.person(&a.id).and_then(|p| p.github.clone()).map(|login| (a, login)))
            .collect();
        if people.is_empty() {
            return Ok(None);
        }
        let listed = match self.github.listed(on) {
            Ok(listed) => listed,
            Err(e) => {
                // GitHub's trouble is not the route's: the thread is read on.
                log_line(&self.state_path, &format!("reading GitHub for {} {} in {}: {}", ask.kind.noun(), ask.id, state.posts[index].session, e));
                return Ok(None);
            }
        };
        let logins: Vec<String> = people.iter().map(|(_, l)| l.clone()).collect();
        let Some(verdict) = super::on_github::verdict(on, &listed, &logins) else { return Ok(None) };
        let Some((person, login)) = people.into_iter().find(|(_, l)| l.eq_ignore_ascii_case(&verdict.login)) else { return Ok(None) };
        let recorded = close_from_github(dir, ask, &verdict.answer, person, &login, &verdict.link);
        self.take_recorded(state, index, dir, ask, recorded, &verdict.link, true)
    }
}

/// Close the decision with what `person` did on GitHub as `login`, unless it
/// closed since it was read.
fn close_from_github(dir: &Path, ask: &Ask, answer: &str, person: &asks::Asked, login: &str, link: &str) -> Result<Ask, String> {
    asks::update(dir, &ask.id, |a| {
        if !a.is_open() {
            return Err("closed meanwhile".into());
        }
        a.close(AskStatus::Done, Some(answer), "github");
        a.source = Some(format!("github:{} {}", login, link));
        a.answered_by = Some(person.clone());
        Ok(())
    })
}

/// Close the item with an answer `user` gave in Slack, unless it closed or
/// changed since it was read.
fn close_from_slack(dir: &Path, ask: &Ask, status: AskStatus, answer: &str, user: &str, owner: &str, link: &str) -> Result<Ask, String> {
    asks::update(dir, &ask.id, |a| {
        if !a.is_open() {
            return Err("closed meanwhile".into());
        }
        // What is approved is what the card showed.
        if a.kind == AskKind::Approval && (!a.live(chrono::Utc::now()) || approvals::key(a) != approvals::key(ask)) {
            return Err("the request ended or changed".into());
        }
        a.close(status, Some(answer), "slack");
        a.source = Some(source(user, link));
        a.answered_by = teammate(ask, owner, user);
        Ok(())
    })
}

/// Where an answer given in Slack came from, as `Ask::source` holds it.
fn source(user: &str, link: &str) -> String {
    format!("slack:{} {}", user, link)
}

/// How the error of a later reply not kept on its item starts.
const KEEPING: &str = "keeping a later reply";

impl Late {
    fn done(&self) -> bool {
        self.kept && self.told && self.sent
    }
}

/// What a reply that says yes to an approval request is told.
const NOT_APPROVED: &str = "A reply cannot approve this. Press Approve on the card, or approve it in the twapp window.";

fn recorded_for(session: &str) -> String {
    format!("Recorded for {}. Replies after this reach it too.", escape(session))
}

// How `late_told` words its lines.
const PICKED_UP: &str = "Picked up th";
const NOT_RUNNING: &str = " is not running, so th";
const NOT_THERE: &str = " no longer exists, so th";
const STAYS: &str = " stays as answered.";

/// Whether a reply is one twapp writes in threads. A profile may post as the
/// owner, and then only the words tell them apart: taken for the owner's, an
/// acknowledgement would be acknowledged in turn, without end. Known by the
/// wording alone, so nothing has to be saved for it, and a session name that
/// Slack returns in another form does not matter.
fn twapps_own(post: &Post, text: &str) -> bool {
    let text = text.trim();
    let late = text.ends_with(STAYS) && (text.starts_with(PICKED_UP) || text.contains(NOT_RUNNING) || text.contains(NOT_THERE));
    late || text == NOT_APPROVED || post.reminded.iter().any(|r| unescape(r.trim()) == unescape(text)) || post.from.as_ref().is_some_and(|f| unescape(text) == unescape(&recorded_for(&f.session)) || unescape(text) == format!("Recorded for {}.", f.session))
}

/// What the thread is told about these later replies. `kept` when the
/// session does not run, so they wait on its item; `there` whether its
/// directory still exists.
fn late_told(late: &[&Late], session: &str, kind: AskKind, kept: bool, there: bool) -> String {
    let session = escape(session);
    let one = late.len() == 1;
    // Follows the "th" the wordings above end in.
    let these = if one { "is reply".to_string() } else { format!("ese {} replies", late.len()) };
    let what = match (kept, there) {
        (false, _) => format!("{}{} for {}.", PICKED_UP, these, session),
        (true, true) => format!("{}{}{} {} kept with the {} and sent once the session is opened again.", session, NOT_RUNNING, these, if one { "is" } else { "are" }, kind.noun()),
        (true, false) => format!("{}{}{} cannot reach it.", session, NOT_THERE, these),
    };
    let empty = late.iter().filter(|l| l.reply.text.is_empty()).count();
    let files = match empty {
        0 => String::new(),
        _ if one => " It has no text: the session is told that, not what is in it.".to_string(),
        n => format!(" {} without text: the session is told that, not what is in them.", n),
    };
    format!("{}{} The {}{}", what, files, kind.noun(), STAYS)
}

/// The recorded answer, as a note on it quotes it.
fn recorded_answer(ask: Option<&Ask>) -> String {
    let Some(ask) = ask else { return "none; the session removed the item".into() };
    let how = match (ask.kind, ask.status) {
        (AskKind::Approval, AskStatus::Done) => "Approved",
        (AskKind::Approval, _) if denied(ask) => "Denied",
        (AskKind::Approval, _) => "Not approved",
        (_, AskStatus::Dropped) => "Dropped",
        _ => return ask.answer.clone().unwrap_or_else(|| "(none given)".into()),
    };
    ask.answer.as_ref().map_or(how.to_string(), |note| format!("{}: {}", how, note))
}

/// The note telling a session the later replies it has not been sent.
fn late_message(post: &Post, ask: Option<&Ask>) -> String {
    let title = ask.map(|a| a.title.as_str()).or(post.title.as_deref()).unwrap_or("(removed)");
    let new: Vec<&LaterReply> = post.late.iter().filter(|l| !l.sent).map(|l| &l.reply).collect();
    let noun = post.kind.noun();
    let head = if new.len() == 1 { "A later reply in Slack".to_string() } else { format!("{} later replies in Slack, in order,", new.len()) };
    let asked = |user: &str| ask.and_then(|a| a.asked.iter().find(|p| p.id == user));
    let replies: Vec<String> = new
        .iter()
        .map(|r| {
            let words = if r.text.is_empty() { "(a reply without text, such as a file; open the link to see it)" } else { &r.text };
            let user = r.user.as_deref().unwrap_or(&post.owner);
            let who = match r.user.as_deref() {
                None => "Reply".to_string(),
                Some(id) => format!("Reply from {} (Slack user {}), whom you asked", asked(id).map_or("a teammate", |p| p.name.as_str()), id),
            };
            format!("{}: {}\n(From {})", who, words, source(user, &r.link))
        })
        .collect();
    let approves = if post.kind == AskKind::Approval { " It approves no command: to run one, ask again with `twapp approval run`." } else { "" };
    let note = if new.iter().any(|r| r.user.is_some()) {
        "This is a note on that item, which stays as answered: nothing is reopened, changed or approved. A reply from someone you asked is theirs, not the user's, and covers only this question."
    } else {
        "This is a note from the user on that item, which stays as answered: nothing is reopened, changed or approved."
    };
    format!("{} on the {}: {}\nRecorded answer: {}\n\n{}\n\n{}{}", head, noun, title, recorded_answer(ask), replies.join("\n\n"), note, approves)
}

fn later(at: &str, than: &str) -> bool {
    let time = |t| chrono::DateTime::parse_from_rfc3339(t).ok();
    time(at).zip(time(than)).is_some_and(|(at, than)| at > than)
}

/// Answers, and notes on later replies when `replies`, to send a session in
/// one message.
fn together(messages: Vec<String>, replies: bool) -> String {
    let what = if replies { "answers and notes" } else { "answers" };
    match messages.len() {
        1 => messages.into_iter().next().unwrap_or_default(),
        n => format!("{} {} given in Slack while you worked, oldest first. You may have acted on some already.\n\n{}", n, what, messages.join("\n\n---\n\n")),
    }
}

/// A reply's permalink, made from its thread's: Slack's form is the
/// parent's link with the reply's ts, `thread_ts` and `cid` (what
/// `chat.getPermalink` returns), so no call can fail between reading an
/// answer and recording it.
fn reply_link(post: &Post, reply_ts: &str) -> Option<String> {
    let parent = post.permalink.as_deref()?;
    let (base, last) = parent.rsplit_once('/')?;
    // A card posted in a thread has a link with its own query.
    let last = last.split('?').next().unwrap_or(last);
    last.starts_with('p').then(|| format!("{}/p{}?thread_ts={}&cid={}", base, reply_ts.replace('.', ""), post.root(), post.channel))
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
        self.run_paced(to, args, stdin, true, CALL_TIMEOUT)
    }

    /// `pace`: pause a second after the call, for calls that reach Slack.
    fn run_paced(&self, to: &Target, args: &[&str], stdin: Option<&str>, pace: bool, timeout: Duration) -> Result<String, CallError> {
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
            .map_err(|e| CallError::Failed(format!("{}: {}", NOT_STARTED, e)))?;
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
            if started.elapsed() > timeout {
                // SAFETY: kill(2) takes plain integers and touches no memory.
                // The child was spawned with `process_group(0)`, so its pid is
                // its process group id, and the negated id signals that group
                // only: slck and anything it started. A pid fits in an i32.
                unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
                let _ = child.kill();
                let _ = child.wait();
                return Err(CallError::Hung(format!(
                    "slck {} did not answer within {}s; it may be waiting on a keychain prompt",
                    args.iter().take(2).copied().collect::<Vec<_>>().join(" "),
                    timeout.as_secs()
                )));
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let out = stdout.join().unwrap_or_default();
        let err = stderr.join().unwrap_or_default();
        // A pause between calls, so a burst never runs into Slack's limits.
        if pace {
            std::thread::sleep(Duration::from_secs(1));
        }
        if status.success() {
            Ok(out)
        } else {
            let detail = if err.trim().is_empty() { out } else { err };
            Err(CallError::Failed(format!("slck {} exited with {}: {}", args.iter().take(2).copied().collect::<Vec<_>>().join(" "), status.code().unwrap_or(-1), failure(&detail))))
        }
    }

    /// Send a card to the channel, or as a reply in a thread of it.
    fn send_card(&self, to: &Target, thread: Option<&str>, card: &Card) -> Result<Posted, CallError> {
        let blocks = serde_json::to_string(&card.blocks).unwrap_or_default();
        // The blocks go on stdin, the short plain text after `--`, so no
        // text is ever read as a flag.
        let mut args = vec!["messages", "send", "--no-unfurl", "--permalink", "--blocks-stdin"];
        if let Some(ts) = thread {
            args.extend(["--thread", ts]);
        }
        args.extend(["--", &to.channel, &card.text]);
        let out = self.run(to, &args, Some(&blocks))?;
        // It exited cleanly, so the message was most likely posted: an
        // output twapp cannot read must not lead to posting it again.
        parse_sent(&out).ok_or_else(|| CallError::Unsure(format!("slck messages send exited cleanly but printed no ts: {}", out.trim())))
    }
}

impl Slack for Slck {
    fn post(&self, to: &Target, card: &Card) -> Result<Posted, CallError> {
        self.send_card(to, None, card)
    }

    fn post_reply(&self, to: &Target, ts: &str, card: &Card) -> Result<Posted, CallError> {
        self.send_card(to, Some(ts), card)
    }

    fn update(&self, to: &Target, ts: &str, card: &Card) -> Result<(), CallError> {
        // slck 3.2.93 takes an edit's blocks only as an argument.
        let blocks = serde_json::to_string(&card.blocks).unwrap_or_default();
        self.run(to, &["messages", "update", "--no-unfurl", "--blocks", &blocks, "--", &to.channel, ts, &card.text], None).map(|_| ())
    }

    fn reply(&self, to: &Target, ts: &str, text: &str) -> Result<(), CallError> {
        self.run(to, &["messages", "send", &to.channel, "-", "--thread", ts, "--no-unfurl"], Some(text)).map(|_| ())
    }

    fn attach(&self, to: &Target, ts: &str, files: &[String], comment: &str) -> Result<(), CallError> {
        // The paths are absolute, so none is read as a flag; the comment
        // goes after `--`.
        let mut args = vec!["messages", "send", "--thread", ts];
        for file in files {
            args.extend(["--file", file.as_str()]);
        }
        args.extend(["--", &to.channel, comment]);
        let bytes = files.iter().filter_map(|f| std::fs::metadata(f).ok()).map(|m| m.len()).sum();
        self.run_paced(to, &args, None, true, upload_timeout(bytes)).map(|_| ())
    }

    fn upload(&self, to: &Target, file: &str) -> Result<String, CallError> {
        // The path is absolute, so it is not read as a flag.
        let bytes = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
        let out = self.run_paced(to, &["files", "upload", file], None, true, upload_timeout(bytes))?;
        parse_upload_id(&out)
    }

    fn replies(&self, to: &Target, ts: &str, since: Option<&str>) -> Result<Vec<Reply>, CallError> {
        let mut args = vec!["messages", "thread", &to.channel, ts, "-o", "table"];
        if let Some(since) = since {
            args.extend(["--since", since]);
        }
        parse_thread(&self.run(to, &args, None)?).map_err(CallError::Failed)
    }

    fn history(&self, to: &Target, oldest: &str) -> Result<Vec<Reply>, CallError> {
        requests::Channel::history(self, to, oldest)
    }

    fn reactions(&self, to: &Target, ts: &str) -> Result<Vec<(String, String)>, CallError> {
        parse_reactions(&self.run(to, &["messages", "reactions", &to.channel, ts, "-o", "table"], None)?).map_err(CallError::Failed)
    }

    fn clicks(&self, to: &Target, since: &str) -> Result<Vec<Click>, CallError> {
        // Reads the listener's local file: no pause needed.
        let out = self.run_paced(to, &["watch", "clicks", "--channel", &to.channel, "--since", since, "-o", "table"], None, false, CALL_TIMEOUT)?;
        parse_clicks(&out).map_err(CallError::Failed)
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

/// `messages thread -o table` (slck 3.2.93 and later): a
/// `TS | USER_ID | USER | TEXT` header, then one row per message. slck
/// removes control characters from every cell and writes a newline as a
/// space and `|` as `¦` (`sanitizeSearchCell`), so a message is exactly one
/// line and its cells split on the separators: text in a reply cannot pass
/// for another row. A line of any other shape is an error, not skipped, since
/// the author's id decides whether a reply answers anything.
pub fn parse_thread(out: &str) -> Result<Vec<Reply>, String> {
    let mut lines = out.lines().filter(|l| !l.trim().is_empty());
    match lines.next() {
        None => return Ok(Vec::new()),
        Some(header) if header.trim_end() == "TS | USER_ID | USER | TEXT" => {}
        Some(other) => return Err(format!("slck messages thread printed no table header: {}", crate::summary::truncate_chars(other, 120))),
    }
    lines
        .map(|line| {
            let cells: Vec<&str> = line.splitn(4, " | ").collect();
            let row = match cells.as_slice() {
                [ts, user, _name, text] => Some((*ts, *user, *text)),
                // A message with no text ends in "| " and may lose its space.
                [ts, user, name] => name.strip_suffix(" |").map(|_| (*ts, *user, "")),
                _ => None,
            };
            match row {
                Some((ts, user, text)) if is_ts(ts) && is_user(user) => Ok(Reply { ts: ts.to_string(), user: user.to_string(), text: text.trim().to_string() }),
                _ => Err(format!("slck messages thread printed a line twapp cannot read: {}", crate::summary::truncate_chars(line, 120))),
            }
        })
        .collect()
}

/// `messages reactions -o table`: a `REACTION | COUNT | USER_ID | USER`
/// header and rows, or a line saying there are none. Rows with no user id
/// ("+N more") are left out.
pub fn parse_reactions(out: &str) -> Result<Vec<(String, String)>, String> {
    let mut lines = out.lines().filter(|l| !l.trim().is_empty());
    match lines.next() {
        None => return Ok(Vec::new()),
        Some(first) if first.starts_with("No reactions") => return Ok(Vec::new()),
        Some(header) if header.trim_end() == "REACTION | COUNT | USER_ID | USER" => {}
        Some(other) => return Err(format!("slck messages reactions printed no table header: {}", crate::summary::truncate_chars(other, 120))),
    }
    let mut reactions = Vec::new();
    for line in lines {
        let cells: Vec<&str> = line.splitn(4, " | ").map(str::trim).collect();
        match cells.as_slice() {
            [_, _, "-", _] => {}
            [name, _, user, _] if is_user(user) => reactions.push((name.to_string(), user.to_string())),
            _ => return Err(format!("slck messages reactions printed a line twapp cannot read: {}", crate::summary::truncate_chars(line, 120))),
        }
    }
    Ok(reactions)
}

/// What a failed slck call said: its `Error:` line, without the usage slck
/// prints after it, or else all of it, cut short.
pub fn failure(detail: &str) -> String {
    let said = detail.lines().find(|l| l.starts_with("Error:")).unwrap_or(detail);
    crate::summary::truncate_chars(said.trim(), 300)
}

/// `slck watch clicks -o table`: the header, then one click per line. The
/// value is the rest of the line, which slck keeps to one line with `|`
/// written as `¦`.
pub fn parse_clicks(out: &str) -> Result<Vec<Click>, String> {
    let mut lines = out.lines().filter(|l| !l.trim().is_empty());
    match lines.next() {
        None => return Ok(Vec::new()),
        Some(header) if header.trim_end() == "ACTION_TS | CHANNEL | MESSAGE_TS | USER_ID | ACTION_ID | VALUE" => {}
        Some(other) => return Err(format!("slck watch clicks printed no table header: {}", crate::summary::truncate_chars(other, 120))),
    }
    let mut clicks = Vec::new();
    for line in lines {
        let line = line.trim_end();
        let (line, empty_value) = match line.strip_suffix(" |") {
            Some(rest) => (rest, true),
            None => (line, false),
        };
        let cells: Vec<&str> = line.splitn(6, " | ").collect();
        let (at, channel, message, user, action, value) = match (cells.as_slice(), empty_value) {
            ([at, channel, message, user, action], true) => (*at, *channel, *message, *user, *action, ""),
            ([at, channel, message, user, action, value], false) => (*at, *channel, *message, *user, *action, *value),
            _ => return Err(format!("slck watch clicks printed a line twapp cannot read: {}", crate::summary::truncate_chars(line, 120))),
        };
        let channel_ok = channel.len() >= 2 && channel.starts_with(['C', 'G', 'D']) && channel.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
        if !is_ts(at) || !channel_ok || !is_ts(message) || !is_user(user) || user == "-" || action.is_empty() || action.contains(char::is_whitespace) {
            return Err(format!("slck watch clicks printed a line twapp cannot read: {}", crate::summary::truncate_chars(line, 120)));
        }
        clicks.push(Click { at: at.into(), channel: channel.into(), message: message.into(), user: user.into(), action: action.into(), value: value.trim().into() });
    }
    Ok(clicks)
}

fn is_ts(text: &str) -> bool {
    text.split_once('.').is_some_and(|(s, m)| !s.is_empty() && !m.is_empty() && s.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()))
}

/// A Slack user or bot id, or `-` for a message posted with none.
fn is_user(text: &str) -> bool {
    text == "-" || (text.len() >= 2 && text.starts_with(['U', 'W', 'B']) && text.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()))
}

// --- CLI -----------------------------------------------------------------------

#[derive(clap::Subcommand, Debug)]
pub enum SlackCommands {
    /// Show the session's route: the Slack workspace and channel its decisions and actions go to, or none
    Route {
        #[arg(long)]
        json: bool,
        /// Pin the session to this route, by its name in config.yaml, ahead
        /// of every pattern: for a session that works for one brand while
        /// patterns (or a requests channel that started it) send it to another
        #[arg(long, value_name = "ROUTE", conflicts_with = "unpin")]
        pin: Option<String>,
        /// Take the session's pin off, so config.yaml's patterns choose its route again
        #[arg(long)]
        unpin: bool,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Show every route with its state and last error, and what is posted and waiting
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Start a stopped or failing route's calls again, and send again the uploads that did not confirm (every such route without --route)
    Resume {
        #[arg(long)]
        route: Option<String>,
    },
    /// Show each route's requests channel and where its recent requests went
    Requests {
        #[arg(long)]
        json: bool,
    },
}

/// The route of the session in `dir`, as the window finds it, and the other
/// routes it matches too.
pub fn route_of_dir(routes: &[SlackRoute], dir: &Path, effort: Option<&str>) -> (Option<SlackRoute>, Vec<String>) {
    let key = crate::gui::hub::session_key(&dir.to_string_lossy());
    let data = super::session::read_session(Path::new(&key)).ok();
    let name = data.as_ref().map(|d| d.name.clone()).unwrap_or_default();
    let pinned = data.and_then(|d| d.slack_route);
    let repos = repos_of(Path::new(&key));
    let facts = SessionFacts { dir: &key, name: &name, effort, repos: &repos, pinned: pinned.as_deref() };
    let route = route_for(routes, &facts).cloned();
    let also = route.as_ref().map(|r| also_matching(routes, &facts, r)).unwrap_or_default();
    (route, also)
}

#[derive(Serialize)]
struct RouteJson<'a> {
    #[serde(flatten)]
    route: &'a SlackRoute,
    label: String,
    state: &'static str,
    since: Option<&'a str>,
    error: Option<&'a CallFailure>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    also: Vec<String>,
    /// Whether cards carry buttons, and why not.
    #[serde(skip_serializing_if = "Option::is_none")]
    buttons: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    buttons_error: Option<String>,
}

/// Whether a route's listener takes button clicks, or why not. A read of
/// slck's local file, no call to Slack.
fn buttons_of(route: &SlackRoute) -> Result<(), String> {
    let now = format!("{}.000000", chrono::Utc::now().timestamp());
    Slck.clicks(&Target::from(route), &now).map(|_| ()).map_err(|e| e.message().to_string())
}

fn route_json<'a>(route: &'a SlackRoute, state: &'a State) -> RouteJson<'a> {
    let entry = state.routes.get(&route.name);
    RouteJson {
        route,
        label: route.label(),
        state: entry.map_or("ok", RouteState::condition),
        since: entry.map(|e| e.since.as_str()),
        error: entry.and_then(|e| e.error.as_ref()),
        also: Vec::new(),
        buttons: None,
        buttons_error: None,
    }
}

/// When a route posts, unless that is at once.
fn when_words(route: &SlackRoute) -> Option<String> {
    (route.when == SlackWhen::Away).then(|| {
        format!("asks are posted only while you are away from the Mac ({} minutes idle, screen locked or asleep, or writing through Remote Control); until then the window shows them", route.away_after)
    })
}

fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

pub fn run_command(command: SlackCommands, effort: impl FnOnce(&Path) -> Option<String>) -> i32 {
    let path = state_path();
    let routes = super::config::get_slack_routes();
    if let SlackCommands::Requests { json } = command {
        let state = requests::read_state(&requests::state_path()).unwrap_or_else(|e| {
            eprintln!("Warning: {}; the window moves it aside and follows each channel from then", e);
            requests::State::default()
        });
        return requests::show(&routes, &state, json, chrono::Utc::now());
    }
    let state = match (read_state(&path), &command) {
        (Ok(state), _) => state,
        // A route comes from config.yaml and the session alone, so it is
        // shown without the state; the window moves a damaged file aside.
        (Err(e), SlackCommands::Route { .. }) => {
            eprintln!("Warning: {}; route states are not shown", e);
            State::default()
        }
        (Err(e), _) => {
            eprintln!("Error: {}", e);
            return 1;
        }
    };
    match command {
        SlackCommands::Route { json, pin, unpin, dir } => {
            let dir = super::session_dir(dir.as_deref());
            if pin.is_some() || unpin {
                let key = PathBuf::from(crate::gui::hub::session_key(&dir.to_string_lossy()));
                let to = match pin.as_deref().map(|name| named_route(&routes, name)).transpose() {
                    Ok(to) => to.map(|r| r.name),
                    Err(e) => {
                        eprintln!("Error: {}", e);
                        return 1;
                    }
                };
                match super::session::pin_slack_route(&key, to.as_deref()) {
                    Ok(before) if before == to => eprintln!("Unchanged: {}", to.as_deref().map_or("not pinned".to_string(), |r| format!("pinned to {}", r))),
                    Ok(before) => eprintln!(
                        "{}{}. Items already posted stay where they are; new ones go by the route below.",
                        to.as_deref().map_or("Unpinned".to_string(), |r| format!("Pinned to {}", r)),
                        before.map_or(String::new(), |b| format!(" (was pinned to {})", b))
                    ),
                    Err(e) => {
                        eprintln!("Error: {}", e);
                        return 1;
                    }
                }
            }
            let (route, also) = if routes.is_empty() { (None, Vec::new()) } else { route_of_dir(&routes, &dir, effort(&dir).as_deref()) };
            if json {
                let value = route.as_ref().map(|r| RouteJson { also: also.clone(), ..route_json(r, &state) });
                println!("{}", serde_json::to_string_pretty(&value).unwrap_or_default());
                return 0;
            }
            match route {
                Some(route) => {
                    let entry = state.routes.get(&route.name);
                    let condition = entry.map_or("ok", RouteState::condition);
                    println!("Slack: {}{}", route.label(), if condition == "ok" { String::new() } else { format!(" ({})", condition) });
                    println!("  route {}: slck profile {}, channel {}, answers from {} only, permission dialogs {}", route.name, route.profile, route.channel, route.owner, on_off(route.permission_dialogs));
                    if let Some(when) = when_words(&route) {
                        println!("  {}", when);
                    }
                    if let Some(error) = entry.and_then(|e| e.error.as_ref()) {
                        println!("  {}", error.message);
                    }
                    if !also.is_empty() {
                        println!("  also matches {}: the first matching route in config.yaml wins", also.join(", "));
                    }
                }
                None if routes.is_empty() => println!("Slack: none (config.yaml sets no slack_asks routes)"),
                None => println!("Slack: none"),
            }
            0
        }
        SlackCommands::Status { json } => {
            if json {
                let value = serde_json::json!({
                    "routes": routes
                        .iter()
                        .map(|r| {
                            let buttons = buttons_of(r);
                            RouteJson { buttons: Some(buttons.is_ok()), buttons_error: buttons.err(), ..route_json(r, &state) }
                        })
                        .collect::<Vec<_>>(),
                    "posts": state.posts,
                    "sending": state.sending,
                });
                println!("{}", serde_json::to_string_pretty(&value).unwrap_or_default());
                return 0;
            }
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
                    println!("  starts once the window reads it; {}", follow_ups_label(route));
                    continue;
                };
                let buttons = buttons_of(route).map_or_else(|why| format!("off: {}", why), |()| "on".to_string());
                println!("  {}, posting items raised since {}; permission dialogs {}; buttons {}; {}", entry.condition(), entry.since, on_off(route.permission_dialogs), buttons, follow_ups_label(route));
                if let Some(when) = when_words(route) {
                    println!("  {}", when);
                }
                if let Some(error) = &entry.error {
                    println!("  {} at {}: {}", if error.stopped { "stopped" } else { "failing, retried" }, error.at, error.message);
                    if error.stopped {
                        println!("  `twapp slack resume --route {}` once the cause is cleared", route.name);
                    }
                }
            }
            for sending in &state.sending {
                println!("Not confirmed: item {} from {} on route {}, since {}", sending.ask, sending.session, sending.route, sending.at);
            }
            let open: Vec<&Post> = state.posts.iter().filter(|p| !p.closed || p.deliver.is_some() || p.late_waits()).collect();
            if !open.is_empty() {
                println!("Open in Slack or waiting to reach their session:");
            }
            for post in open {
                println!(
                    "  {} {} in {} by route {}{}{}: {}",
                    post.kind.noun(),
                    post.ask,
                    post.session,
                    post.route,
                    if post.deliver.is_some() { ", answer waiting for the session" } else { "" },
                    if post.late_waits() { ", later replies waiting for the session" } else { "" },
                    post.permalink.as_deref().unwrap_or(&post.ts)
                );
                if let Some(error) = &post.error {
                    println!("    {} yet: {}", if error.starts_with(KEEPING) { "later reply not kept" } else { "answer not recorded" }, error);
                }
                if let Some(error) = &post.attach_error {
                    println!("    files not uploaded yet: {}", error);
                }
                if !post.attaching.is_empty() {
                    let names: Vec<String> = post.attaching.iter().map(|k| file_name(k.split('|').next().unwrap_or(k))).collect();
                    println!("    files whose upload did not confirm (twapp slack resume --route {} sends them again): {}", post.route, names.join(", "));
                }
            }
            0
        }
        SlackCommands::Resume { route } => {
            if let Some(name) = &route {
                if !routes.iter().any(|r| &r.name == name) {
                    let known: Vec<&str> = routes.iter().map(|r| r.name.as_str()).collect();
                    eprintln!("Error: no route named {} (routes: {})", name, if known.is_empty() { "none".to_string() } else { known.join(", ") });
                    return 1;
                }
            }
            let held = |name: &str| {
                state.routes.get(name).is_some_and(|e| e.error.is_some()) || state.sending.iter().any(|s| s.route == name) || state.posts.iter().any(|p| p.route == name && !p.attaching.is_empty())
            };
            let wanted: Vec<String> = routes.iter().map(|r| r.name.clone()).filter(|n| route.as_ref().is_none_or(|r| r == n)).filter(|n| held(n)).collect();
            if wanted.is_empty() {
                match route {
                    Some(name) => println!("{} is not stopped or failing, and has no uploads that did not confirm.", name),
                    None => println!("No route is stopped or failing, or has uploads that did not confirm."),
                }
                return 0;
            }
            if let Err(e) = request_resume(&wanted) {
                eprintln!("Error: {}", e);
                return 1;
            }
            println!("Asked the window to start calls again on {}; it does within 20 seconds while it runs.", wanted.join(", "));
            0
        }
        // Answered before the state is read.
        SlackCommands::Requests { .. } => 0,
    }
}

#[cfg(test)]
mod tests;
