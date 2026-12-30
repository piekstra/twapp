//! The owner's own posts in a route's channel, outside every card's thread.
//! An answer written there instead of in a card's thread would reach no
//! session, so twapp takes each such post to the card it is for:
//!
//! - a card whose choice waits for words (`Post::held`) takes it first, as
//!   those words;
//! - else the one decision in the channel that is open, or was answered in
//!   the last `LATE_FIRST`, takes it: as the answer while open, as a later
//!   reply once answered;
//! - with several, the post's thread asks which, numbered newest first, and
//!   the owner's reply there decides; with none, the thread says so.
//!
//! Each route's channel is read every `CHANNEL_EVERY` from where it was last
//! read (from the route's first pass), and only the owner's posts count. A
//! route whose `requests:` channel is its own channel leaves it to the
//! requests engine. A failed read is logged and tried again on the next
//! read, without failing the route (slck before 4.0.109 cannot read a
//! channel's history as a table); one that hung fails the route, as any
//! hung call does.
//!
//! What twapp tells a post's thread is best effort: a reply that fails is
//! logged, and the post counts as handled once its effect is recorded, so a
//! notice that cannot be posted never applies a post twice. One that hung
//! fails the route after the post is marked read; a post already given to a
//! card, or asked about, is never taken again. A post whose
//! own calls (its link) keep failing is passed over after `POST_TRIES`, so
//! it does not hold up the posts after it.
use super::*;

/// Passes a post's own calls may fail before it is passed over.
const POST_TRIES: u32 = 3;

/// What a post's thread is told when no card is near.
fn none_near(route: &SlackRoute) -> String {
    let mut text = format!(
        "twapp could not tell which card this is for: no decision in this channel is open or was answered in the last {} minutes. Reply in the card's thread instead.",
        LATE_FIRST.num_minutes()
    );
    if let Some(requests) = route.requests.as_ref() {
        text.push_str(&format!(" New work goes in {}.", requests.channel_name.as_deref().map(|n| format!("#{}", n)).unwrap_or_else(|| format!("<#{}>", requests.channel))));
    }
    text
}

/// The number a reply picks, from 1 to `count`; none for anything else.
pub(super) fn number(reply: &str, count: usize) -> Option<usize> {
    let n: usize = bare(reply).trim_end_matches('.').parse().ok()?;
    (1..=count).contains(&n).then_some(n)
}

pub(super) fn skips(reply: &str) -> bool {
    matches!(bare(reply).as_str(), "skip" | "none" | "neither" | "no" | "leave it")
}

impl<S: Slack> Engine<S> {
    /// Read each route's channel for the owner's own posts and take each to
    /// its card, then read the threads of those twapp asked about.
    pub(super) fn read_channels(&mut self, state: &mut State, calls: &mut Calls, now: chrono::DateTime<chrono::Utc>) {
        for route in self.routes.clone() {
            if route.requests.as_ref().is_some_and(|r| r.channel == route.channel) || self.waits(state, &route.name, calls) {
                continue;
            }
            if self.channel_read.get(&route.name).is_some_and(|at| at.elapsed() < CHANNEL_EVERY) {
                continue;
            }
            self.channel_read.insert(route.name.clone(), Instant::now());
            match self.read_channel(state, &route, now) {
                Ok(called) => {
                    if self.channel_error.remove(&route.name).is_some() {
                        log_line(&self.state_path, &format!("route {}: reading the channel for the owner's own posts again", route.name));
                    }
                    if called {
                        calls.ok.insert(route.name.clone());
                    }
                }
                Err(e @ CallError::Hung(_)) => self.fail(state, &route.name, e, calls, now),
                Err(e) => {
                    let message = e.message().to_string();
                    if self.channel_error.get(&route.name) != Some(&message) {
                        log_line(&self.state_path, &format!("route {}: reading the channel for the owner's own posts failed: {}; tried again in a minute", route.name, message));
                        self.channel_error.insert(route.name.clone(), message);
                    }
                }
            }
        }
    }

    /// One route's channel. Returns whether a Slack call was made.
    fn read_channel(&mut self, state: &mut State, route: &SlackRoute, now: chrono::DateTime<chrono::Utc>) -> Result<bool, CallError> {
        let to = Target::from(route);
        let Some(cursor) = state.routes.get(&route.name).and_then(|r| r.read_until.clone()) else {
            // Followed from now: what was written before is not an answer.
            if let Some(entry) = state.routes.get_mut(&route.name) {
                entry.read_until = Some(format!("{}.000000", now.timestamp()));
                self.save(state)?;
            }
            return Ok(false);
        };
        let mut posts = self.slack.history(&to, &cursor)?;
        posts.sort_by_key(|p| ts_key(&p.ts));
        self.notice_hung = None;
        for post in posts.into_iter().filter(|p| newer(&p.ts, &cursor)) {
            if post.user == route.owner && !unescape(&post.text).trim().is_empty() {
                match self.take_loose(state, route, &to, &post, now) {
                    Ok(()) => {
                        self.post_tries.remove(&post.ts);
                    }
                    Err(e @ CallError::Hung(_)) => return Err(e),
                    Err(e) => {
                        let tries = self.post_tries.entry(post.ts.clone()).or_insert(0);
                        *tries += 1;
                        if *tries < POST_TRIES {
                            return Err(e);
                        }
                        self.post_tries.remove(&post.ts);
                        log_line(&self.state_path, &format!("route {}: passed over the owner's post at {} after {} failed tries: {}", route.name, post.ts, POST_TRIES, e.message()));
                    }
                }
            }
            if let Some(entry) = state.routes.get_mut(&route.name) {
                entry.read_until = Some(post.ts.clone());
            }
            self.save(state)?;
            // A notice that hung: the post is read, and the route backs off.
            if let Some(hung) = self.notice_hung.take() {
                return Err(hung);
            }
        }
        self.read_loose(state, route, &to, now)?;
        match self.notice_hung.take() {
            Some(hung) => Err(hung),
            None => Ok(true),
        }
    }

    /// Take one of the owner's posts to its card, or ask which.
    fn take_loose(&mut self, state: &mut State, route: &SlackRoute, to: &Target, post: &Reply, now: chrono::DateTime<chrono::Utc>) -> Result<(), CallError> {
        let taken = state.loose.iter().any(|l| l.ts == post.ts) || state.posts.iter().any(|p| p.late.iter().any(|l| l.reply.ts == post.ts));
        if taken {
            return Ok(());
        }
        let text = unescape(&post.text).trim().to_string();
        let link = self.slack.permalink(to, &post.ts)?;
        let near = |p: &Post| {
            p.route == route.name
                && p.channel == route.channel
                && p.kind == AskKind::Decision
                && !p.gone
                && newer(&post.ts, &p.ts)
                && (p.held.is_some() || !p.closed || p.closed_for(now).is_some_and(|age| age < LATE_FIRST))
        };
        let mut cards: Vec<usize> = (0..state.posts.len()).filter(|&i| near(&state.posts[i])).collect();
        // Newest first.
        cards.sort_by_key(|&i| std::cmp::Reverse(ts_key(&state.posts[i].ts)));
        let held = cards.iter().copied().filter(|&i| state.posts[i].held.is_some()).max_by_key(|&i| state.posts[i].held.as_ref().map(|h| h.at.clone()));
        let chosen = held.or_else(|| (cards.len() == 1).then(|| cards[0]));
        match (chosen, cards.len()) {
            (Some(index), _) => self.attach_loose(state, index, &text, &post.ts, &link, to),
            (None, 0) => {
                log_line(&self.state_path, &format!("route {}: a post by the owner at {} is near no card; telling its thread", route.name, post.ts));
                self.notice(to, &post.ts, &none_near(route))
            }
            (None, _) => {
                cards.truncate(LOOSE_OFFERS);
                let mut question = String::from("Which card is this for? Reply here with its number, or `skip`:");
                for (n, &i) in cards.iter().enumerate() {
                    let p = &state.posts[i];
                    let title = p.title.clone().unwrap_or_else(|| p.ask.clone());
                    let name = p.from.as_ref().map(|f| f.session.clone()).unwrap_or_else(|| p.session.clone());
                    let card = p.permalink.as_ref().map(|l| format!(" (<{}|card>)", l)).unwrap_or_default();
                    question.push_str(&format!("\n*{}.* {}: {}{}", n + 1, escape(&name), escape(&title), card));
                }
                log_line(&self.state_path, &format!("route {}: a post by the owner at {} is near {} cards; asking in its thread which", route.name, post.ts, cards.len()));
                let offered = cards.iter().map(|&i| state.posts[i].ts.clone()).collect();
                state.loose.push(Loose { route: route.name.clone(), ts: post.ts.clone(), text, link, at: now.to_rfc3339(), offered, seen: None });
                self.save(state)?;
                self.notice(to, &post.ts, &question)
            }
        }
    }

    /// Read the threads of the posts twapp asked about for the owner's
    /// number, and forget those past `LOOSE_FOR`.
    fn read_loose(&mut self, state: &mut State, route: &SlackRoute, to: &Target, now: chrono::DateTime<chrono::Utc>) -> Result<(), CallError> {
        let before = state.loose.len();
        state.loose.retain(|l| chrono::DateTime::parse_from_rfc3339(&l.at).is_ok_and(|at| now - at.with_timezone(&chrono::Utc) < LOOSE_FOR));
        if state.loose.len() != before {
            self.save(state)?;
        }
        let mine: Vec<Loose> = state.loose.iter().filter(|l| l.route == route.name).cloned().collect();
        for loose in mine {
            let since = loose.seen.clone().unwrap_or_else(|| loose.ts.clone());
            let read = match self.slack.replies(to, &loose.ts, Some(&since)) {
                Ok(read) => read,
                Err(e @ CallError::Hung(_)) => return Err(e),
                // Its post is gone: nothing more can be asked there.
                Err(e) if is_gone(&e) => {
                    log_line(&self.state_path, &format!("route {}: the owner's post at {} is gone; no longer asking which card it is for", route.name, loose.ts));
                    state.loose.retain(|l| l.ts != loose.ts);
                    self.save(state)?;
                    continue;
                }
                // The others are read all the same; this one again next time.
                Err(e) => {
                    log_line(&self.state_path, &format!("route {}: reading the thread of the owner's post at {} failed: {}", route.name, loose.ts, e.message()));
                    continue;
                }
            };
            let mut replies: Vec<Reply> = read.into_iter().filter(|r| r.ts != loose.ts && newer(&r.ts, &since)).collect();
            replies.sort_by_key(|r| ts_key(&r.ts));
            for reply in replies {
                let at = |state: &mut State| state.loose.iter().position(|l| l.ts == loose.ts);
                if let Some(i) = at(state) {
                    state.loose[i].seen = Some(reply.ts.clone());
                }
                if reply.user != route.owner {
                    continue;
                }
                if skips(&reply.text) {
                    state.loose.retain(|l| l.ts != loose.ts);
                    self.save(state)?;
                    self.notice(to, &loose.ts, "Left it; no session gets this.")?;
                    break;
                }
                let Some(n) = number(&reply.text, loose.offered.len()) else {
                    self.save(state)?;
                    self.notice(to, &loose.ts, &format!("Reply with a number from 1 to {}, or `skip`.", loose.offered.len()))?;
                    continue;
                };
                state.loose.retain(|l| l.ts != loose.ts);
                self.save(state)?;
                match state.posts.iter().position(|p| p.ts == loose.offered[n - 1] && p.channel == route.channel) {
                    Some(index) => self.attach_loose(state, index, &loose.text, &loose.ts, &loose.link, to)?,
                    None => self.notice(to, &loose.ts, "That card is no longer followed, so nothing was sent; reply in its thread.")?,
                }
                break;
            }
            self.save(state)?;
        }
        Ok(())
    }

    /// Give a post to a card: the held choice's words, the answer while the
    /// item is open, else a later reply, as if written in its thread; the
    /// post's thread says where it went.
    fn attach_loose(&mut self, state: &mut State, index: usize, text: &str, ts: &str, link: &str, to: &Target) -> Result<(), CallError> {
        let card = state.posts[index].clone();
        let dir = PathBuf::from(&card.session);
        let ask = asks::load_for_update(&dir).ok().and_then(|all| all.into_iter().find(|a| a.id == card.ask));
        let name = card.from.as_ref().map(|f| f.session.clone()).unwrap_or_else(|| card.session.clone());
        let title = ask.as_ref().map(|a| a.title.clone()).or(card.title.clone()).unwrap_or_else(|| card.ask.clone());
        let where_to = card.permalink.as_ref().map(|l| format!("<{}|{}>", l, escape(&title))).unwrap_or_else(|| escape(&title));
        let told = match ask.filter(|a| a.is_open() && !card.closed) {
            Some(open) => {
                let answer = match &card.held {
                    Some(held) => with_words(&held.answer, text),
                    None => pick(&open, text),
                };
                match self.record(state, index, &dir, &open, AskStatus::Done, &answer, &card.owner, link, true) {
                    Ok(_) => {
                        state.posts[index].held = None;
                        format!("Taken as your answer to {}, for *{}*.", where_to, escape(&name))
                    }
                    Err(CallError::Session(e)) => {
                        log_line(&self.state_path, &e);
                        format!("twapp could not record this as your answer to {}: {}. Answer it in its thread or in the window.", where_to, escape(&e))
                    }
                    Err(e) => return Err(e),
                }
            }
            None => {
                let reply = LaterReply { ts: ts.to_string(), text: text.to_string(), link: link.to_string(), user: None };
                state.posts[index].late.push(Late { reply, kept: false, told: false, told_kept: false, sent: false });
                format!("Sent to *{}* with its answered card {}.", escape(&name), where_to)
            }
        };
        self.save(state)?;
        log_line(&self.state_path, &format!("a post by the owner at {} goes to {} {} in {}", ts, card.kind.noun(), card.ask, card.session));
        self.notice(to, ts, &told)
    }

    /// Tell a post's thread something, best effort: a failure is logged,
    /// and one that hung is kept for `read_channel`, which fails the route
    /// once the post is marked read.
    fn notice(&mut self, to: &Target, ts: &str, text: &str) -> Result<(), CallError> {
        match self.slack.reply(to, ts, text) {
            Err(e @ CallError::Hung(_)) => {
                log_line(&self.state_path, &format!("telling the thread of the owner's post at {} hung: {}", ts, e.message()));
                self.notice_hung = Some(e);
                Ok(())
            }
            Err(e) => {
                log_line(&self.state_path, &format!("telling the thread of the owner's post at {} failed: {}", ts, e.message()));
                Ok(())
            }
            Ok(()) => Ok(()),
        }
    }
}
