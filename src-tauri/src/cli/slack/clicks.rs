//! Button clicks, taken apart from the engine's passes: a pass makes one
//! Slack call after another and can take a minute, and a person who pressed a
//! button waits to see that it counted. For each route one thread records
//! clicks within a second or so (local files only) and another shows each on
//! its card, so a call that hangs holds up neither the recording nor another
//! route. The state file stays the engine's: it finds the answer in the
//! session's asks (`Engine::follow`) and sends it on from there.

use super::*;
use parking_lot::Mutex;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// How often a route's clicks are read. They are read from a local file.
const EVERY: Duration = Duration::from_secs(1);
/// The same for cards waiting to show theirs.
const SHOW_EVERY: Duration = Duration::from_millis(200);
/// After a failed edit the engine shows the clicks, for this long.
const LEAVE_TO_ENGINE: Duration = Duration::from_secs(60);

/// What the click threads and the engine tell each other about cards, so an
/// edit by one is neither repeated nor overwritten by the other.
#[derive(Default)]
pub struct Shared {
    cards: Mutex<HashMap<String, CardEdits>>,
    /// Routes where an edit hung, with the error: the engine stops them.
    hung: Mutex<HashMap<String, CallError>>,
}

#[derive(Default)]
struct CardEdits {
    /// Goes up when an edit by the engine starts and when it ends, so it is
    /// odd during one.
    engine: u64,
    /// Digest of the card a click thread showed last, with no edit by the
    /// engine during it or since.
    shown: Option<String>,
}

/// Held while the engine edits a card.
pub struct Editing<'a>(&'a Shared, String);

impl Shared {
    fn step(&self, ts: &str) {
        let mut cards = self.cards.lock();
        let card = cards.entry(ts.to_string()).or_default();
        card.engine += 1;
        card.shown = None;
    }
    pub fn editing(&self, ts: &str) -> Editing<'_> {
        self.step(ts);
        Editing(self, ts.to_string())
    }
    /// The digest of the card a click thread left at `ts`.
    pub fn shown(&self, ts: &str) -> Option<String> {
        self.cards.lock().get(ts).and_then(|c| c.shown.clone())
    }
    pub fn take_hung(&self, route: &str) -> Option<CallError> {
        self.hung.lock().remove(route)
    }
    /// The engine's count, or none while it edits the card.
    fn begin(&self, ts: &str) -> Option<u64> {
        let engine = self.cards.lock().get(ts).map_or(0, |c| c.engine);
        engine.is_multiple_of(2).then_some(engine)
    }
    /// Whether the card still shows what was sent: an edit by the engine
    /// meanwhile may have landed after it, and then the engine compares again.
    fn end(&self, ts: &str, began: u64, digest: String) {
        let mut cards = self.cards.lock();
        let card = cards.entry(ts.to_string()).or_default();
        if card.engine == began {
            card.shown = Some(digest);
        }
    }
}

impl Drop for Editing<'_> {
    fn drop(&mut self) {
        self.0.step(&self.1);
    }
}

/// One route's clicks.
pub struct Clicks<S: Slack> {
    route: SlackRoute,
    slack: S,
    state_path: PathBuf,
    shared: Arc<Shared>,
    /// Clicks dealt with, by message and time.
    handled: Mutex<HashSet<(String, String)>>,
    /// Cards to show as answered.
    due: Mutex<Vec<Post>>,
    /// Until when the engine shows the clicks, after a failed edit.
    held: Mutex<Option<Instant>>,
}

impl<S: Slack> Clicks<S> {
    pub fn new(route: SlackRoute, slack: S, state_path: PathBuf, shared: Arc<Shared>) -> Self {
        Self { route, slack, state_path, shared, handled: Mutex::default(), due: Mutex::default(), held: Mutex::default() }
    }

    /// Record the clicks of the owner, or of a teammate a decision asks, on
    /// open cards. Returns whether any was. A
    /// click that answers nothing is the engine's to log, and one that could
    /// not be recorded is tried again here and by the engine, which keeps the
    /// error.
    pub fn take(&self) -> bool {
        let Ok(state) = read_state(&self.state_path) else { return false };
        let routes = std::slice::from_ref(&self.route);
        let open: HashMap<&str, &Post> = state.posts.iter().filter(|p| !p.closed && p.route_in(routes).is_some()).map(|p| (p.ts.as_str(), p)).collect();
        let Some(since) = open.keys().min_by_key(|ts| ts_key(ts)) else { return false };
        // The engine logs a listener that takes no clicks.
        let Ok(mut clicks) = self.slack.clicks(&Target::from(&self.route), since) else { return false };
        clicks.sort_by_key(|c| ts_key(&c.at));
        let mut recorded = false;
        for click in clicks {
            let Some(post) = open.get(click.message.as_str()).filter(|p| p.channel == click.channel && p.may_answer(&click.user)) else { continue };
            let key = (click.message.clone(), click.at.clone());
            if post.clicks_seen.as_deref().is_some_and(|seen| !newer(&click.at, seen)) || self.handled.lock().contains(&key) {
                continue;
            }
            let Some(link) = &post.permalink else { continue };
            let dir = Path::new(&post.session);
            let Ok(asks) = asks::load_for_update(dir) else { continue };
            let answer = asks.iter().find(|a| a.id == post.ask && a.is_open()).and_then(|ask| Some((ask, clicked(ask, &click.action, &click.value)?)));
            // A choice that asks for words is the engine's: it waits for them.
            if answer.as_ref().is_some_and(|(ask, answer)| ask.kind == AskKind::Decision && !denies(&click.action) && wants_words(answer)) {
                continue;
            }
            if let Some((ask, answer)) = answer {
                let status = if denies(&click.action) { AskStatus::Dropped } else { AskStatus::Done };
                if close_from_slack(dir, ask, status, &answer, &click.user, &post.owner, link).is_err() {
                    continue;
                }
                log_line(&self.state_path, &format!("recorded {} {} in {} from {}", ask.kind.noun(), ask.id, post.session, link));
                self.due.lock().push((*post).clone());
                recorded = true;
            }
            self.handled.lock().insert(key);
        }
        recorded
    }

    /// Show one answered card as answered, an approval's first. Returns
    /// whether another waits.
    pub fn show_one(&self) -> bool {
        let post = {
            let mut due = self.due.lock();
            if due.is_empty() {
                return false;
            }
            let first = due.iter().position(|p| p.kind == AskKind::Approval).unwrap_or(0);
            due.remove(first)
        };
        self.show(post);
        !self.due.lock().is_empty()
    }

    /// Edit the card. Whatever is not done here the engine's next pass does.
    fn show(&self, post: Post) {
        let held = self.held.lock().is_some_and(|until| Instant::now() < until);
        // A route whose calls fail waits, as the engine's calls do.
        let failing = read_state(&self.state_path).ok().and_then(|s| s.routes.get(&post.route).map(|r| r.error.is_some())).unwrap_or(true);
        let Some(from) = post.from.as_ref().filter(|_| !held && !failing) else { return };
        let Some(began) = self.shared.begin(&post.ts) else {
            // The engine is editing it: this one goes after.
            self.due.lock().push(post);
            return;
        };
        let Some(ask) = asks::load(Path::new(&post.session)).into_iter().find(|a| a.id == post.ask && !a.is_open()) else { return };
        let card = closed_card(Some(&ask), post.kind, post.title.as_deref(), Origin { session: &from.session, effort: from.effort.as_deref() }, &post.owner, Some(&post));
        if card.over_limits().is_some() {
            return;
        }
        match self.slack.update(&post.target(), &post.ts, &card) {
            Ok(()) => self.shared.end(&post.ts, began, card.digest()),
            // Slack refuses this card: the engine shows it another way.
            Err(e) if refuses_card(&e) => {}
            Err(e) => {
                log_line(&self.state_path, &format!("the card for {} {} does not show its answer yet: {}", post.kind.noun(), post.ask, e.message()));
                *self.held.lock() = Some(Instant::now() + LEAVE_TO_ENGINE);
                if matches!(e, CallError::Hung(_)) {
                    self.shared.hung.lock().insert(post.route.clone(), e);
                }
            }
        }
    }
}

/// The threads taking each route's clicks; they end when this is dropped.
pub struct Takers(Arc<AtomicBool>);

impl Takers {
    /// `changed` runs after answers were recorded.
    pub fn start(routes: &[SlackRoute], state_path: &Path, shared: &Arc<Shared>, changed: impl Fn() + Clone + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        for route in routes {
            let clicks = Arc::new(Clicks::new(route.clone(), Slck, state_path.to_path_buf(), shared.clone()));
            let (taking, showing) = (clicks.clone(), clicks);
            let (stop_taking, stop_showing) = (stop.clone(), stop.clone());
            let changed = changed.clone();
            std::thread::spawn(move || {
                while !stop_taking.load(Ordering::Relaxed) {
                    if taking.take() {
                        changed();
                    }
                    std::thread::sleep(EVERY);
                }
            });
            std::thread::spawn(move || {
                while !stop_showing.load(Ordering::Relaxed) {
                    showing.show_one();
                    std::thread::sleep(SHOW_EVERY);
                }
            });
        }
        Self(stop)
    }
}

impl Drop for Takers {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}
