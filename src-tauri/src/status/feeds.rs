//! Status feeds (https://github.com/piekstra/status-feed): a command-line
//! program appends what it does, one JSON object per line, to `<run>.jsonl`
//! in the directory `STATUS_FEED_DIR` names. An agent's Bash tool gives the
//! programs it runs no terminal, so their OSC 7501 reports never reach the
//! window; the file does.
//!
//! Each session's agent gets its own directory (`prepare`), removed when the
//! session leaves the window (`remove`). `FeedsReader` lists it each poll,
//! re-reads only the files whose size, modification time or inode changed,
//! and ties each run to the agent's command it came from (`attach`).

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use status_feed::{Condition, Feed, Here, Kind, Level, Record, State};

use super::proctree::ProcTable;
use super::runs::{Run, RunKind, RunState};

/// How long the file of a run that ended or was lost stays after its last
/// write.
const KEEP: Duration = Duration::from_secs(24 * 60 * 60);
/// How long a run listed on its own stays listed once it ended, as the
/// agent's own runs do.
const RECENT_MS: i64 = 30 * 60 * 1000;
/// A run listed on its own that ended faster than this is not listed, as a
/// quick foreground command is not.
const QUICK_MS: i64 = 10 * 1000;
/// Runs listed on their own at most.
const SHOWN: usize = 12;
/// How deep runs nest under their parents; a run deeper than this, or in a
/// loop of parents, is shown on its own.
const MAX_DEPTH: usize = 8;
/// Notes kept per run, the latest.
const NOTES: usize = 5;
const TEXT_CHARS: usize = 300;
/// Slack for comparing a feed's time with the transcript's.
const CLOCK_SLACK_MS: i64 = 2_000;

/// Where the sessions' feed directories are.
fn root() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join("twapp-tests/feeds");
    }
    dirs::home_dir().unwrap_or_default().join(".local/state/twapp/feeds")
}

/// A session's feed directory, named by a digest of its key, which is a path.
pub fn dir_of(key: &str) -> PathBuf {
    use sha2::Digest;
    let digest: String = sha2::Sha256::digest(key.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
    root().join(digest)
}

/// Makes the session's feed directory, owner-only as the format asks, for
/// its agent's environment. Refused when the name holds anything but this
/// user's directory, such as a link.
pub fn prepare(key: &str) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(root())?;
    let dir = dir_of(key);
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let meta = std::fs::symlink_metadata(&dir)?;
    let uid = unsafe { libc::getuid() };
    if !meta.is_dir() || meta.uid() != uid {
        return Err(std::io::Error::other(format!("{} is not a directory of this user's", dir.display())));
    }
    if meta.mode() & 0o777 != 0o700 {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(dir)
}

/// Removes a session's feed directory and every feed in it.
pub fn remove(key: &str) {
    let dir = dir_of(key);
    if let Err(e) = std::fs::remove_dir_all(&dir) {
        if e.kind() != std::io::ErrorKind::NotFound {
            log::warn!("removing the status feeds in {}: {}", dir.display(), e);
        }
    }
}

/// Removes what a crash, a failed wake or a session deleted outside twapp
/// left in the feed root: every entry that is not the directory of a session
/// in `open` and has not been written for a day. A directory's age is its
/// newest file's; a link is removed, never followed.
pub fn sweep(open: &[String], now: SystemTime) {
    sweep_in(&root(), open, now);
}

fn sweep_in(root: &Path, open: &[String], now: SystemTime) {
    let kept: std::collections::HashSet<std::ffi::OsString> =
        open.iter().filter_map(|k| dir_of(k).file_name().map(|n| n.to_os_string())).collect();
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        if kept.contains(&entry.file_name()) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        let mut newest = meta.modified().ok();
        if meta.is_dir() {
            for file in std::fs::read_dir(&path).into_iter().flatten().flatten() {
                if let Some(t) = file.metadata().ok().and_then(|m| m.modified().ok()) {
                    newest = newest.max(Some(t));
                }
            }
        }
        if !newest.is_some_and(|t| now.duration_since(t).unwrap_or_default() > KEEP) {
            continue;
        }
        let removed = if meta.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        if let Err(e) = removed {
            log::warn!("removing the stale status feeds in {}: {}", path.display(), e);
        }
    }
}

/// What a feed says about its run, for the window: the run's root record
/// and its other records as they stand (a run that ended or was lost keeps
/// only its done and error records, and its blocked ones while its end
/// waits on a person), its links, the actions that apply now, its latest
/// notes, its end, and the runs it started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedDetail {
    /// The run id, the file's name without `.jsonl`.
    pub run: String,
    pub app: String,
    pub version: Option<String>,
    pub title: Option<String>,
    pub condition: FeedCondition,
    pub root: Option<FeedRecord>,
    pub records: Vec<FeedRecord>,
    pub links: Vec<FeedLink>,
    pub actions: Vec<FeedAction>,
    pub notes: Vec<FeedNote>,
    pub end: Option<FeedEnd>,
    /// Runs whose `parent` names this one.
    pub children: Vec<FeedDetail>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedCondition {
    Running,
    Ended,
    /// Stopped without writing its end.
    Lost,
    /// Written where its process cannot be checked from here (another boot
    /// session, a container); shown as lost.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedRecord {
    /// `None` for the root record.
    pub id: Option<String>,
    pub title: Option<String>,
    /// `idle`, `working`, `blocked`, `done` or `error`.
    pub state: String,
    /// What a blocked record waits on: `permission`, `question` or `auth`.
    pub kind: Option<String>,
    /// In percent: the record's own, or its done of total.
    pub progress: Option<u8>,
    pub msg: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedLink {
    /// The record it belongs to; `None` for the run as a whole.
    pub record: Option<String>,
    pub rel: Option<String>,
    pub label: String,
    /// An `http` or `https` URL.
    pub url: String,
}

/// What would unblock a blocked record: a command the user may run, or a
/// URL where they act. Shown only; the window never runs or opens one by
/// itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedAction {
    pub record: Option<String>,
    pub label: String,
    pub command: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedNote {
    pub record: Option<String>,
    /// `info`, `warn` or `error`.
    pub level: String,
    pub msg: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedEnd {
    /// `done`, `error`, `idle`, or `blocked` when the work it started waits on
    /// a person.
    pub state: String,
    pub kind: Option<String>,
    pub exit: i64,
    pub msg: String,
}

#[derive(Debug)]
struct FeedFile {
    len: u64,
    modified: SystemTime,
    ino: u64,
    /// `None` for a file that is not a feed, or not yet: its run line is
    /// incomplete or broke a rule.
    feed: Option<Feed>,
}

/// Where a feed's run belongs, once known.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Tie {
    /// Under the agent's run with this id.
    Run(String),
    /// On its own: its process runs outside the agent's.
    Own,
}

/// What a poll knows to tie a feed's run to the agent's run it came from.
pub struct Lookup<'a> {
    pub here: &'a Here<'a>,
    /// The harness process; the agent's commands run below it.
    pub harness: Option<u32>,
    pub procs: &'a ProcTable,
    /// The file a process has as standard output (`proctree::stdout_path`).
    pub stdout: &'a dyn Fn(u32) -> Option<PathBuf>,
    /// A path as the kernel names it (`proctree::real_path`), for the output
    /// file a transcript may name through a link.
    pub real_path: &'a dyn Fn(&Path) -> PathBuf,
    pub now: SystemTime,
}

/// A session's feeds, read incrementally.
#[derive(Debug, Default)]
pub struct FeedsReader {
    dir: PathBuf,
    /// By run id.
    files: HashMap<String, FeedFile>,
    ties: HashMap<String, Tie>,
}

impl FeedsReader {
    /// Lists `dir` and reads the feeds that are new or changed since the
    /// last call.
    pub fn read(&mut self, dir: &Path) {
        if self.dir != dir {
            *self = FeedsReader { dir: dir.to_path_buf(), ..Default::default() };
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            self.files.clear();
            self.ties.clear();
            return;
        };
        let found: Vec<(String, std::fs::Metadata)> = entries
            .flatten()
            .filter_map(|e| {
                let run = e.file_name().into_string().ok()?.strip_suffix(".jsonl")?.to_string();
                let meta = e.metadata().ok().filter(|m| m.is_file())?;
                Some((run, meta))
            })
            .collect();
        self.files.retain(|run, _| found.iter().any(|(r, _)| r == run));
        for (run, meta) in found {
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let same = self
                .files
                .get(&run)
                .is_some_and(|f| f.len == meta.len() && f.modified == modified && f.ino == meta.ino());
            if same {
                continue;
            }
            let feed = status_feed::read_file(dir.join(format!("{run}.jsonl"))).ok();
            self.files.insert(run, FeedFile { len: meta.len(), modified, ino: meta.ino(), feed });
        }
        let files = &self.files;
        self.ties.retain(|run, _| files.contains_key(run));
    }

    /// Removes the files of runs that are not running, and of files that are
    /// not feeds, `KEEP` after their last write. A run that cannot be checked
    /// from here (every unfinished run, after a reboot) and has not written
    /// for that long is not live either.
    pub fn prune(&mut self, here: &Here, now: SystemTime) {
        let dir = &self.dir;
        self.files.retain(|run, f| {
            let old = now.duration_since(f.modified).is_ok_and(|age| age >= KEEP);
            let over = f.feed.as_ref().is_none_or(|feed| feed.condition(here) != Condition::Running);
            !(old && over) || std::fs::remove_file(dir.join(format!("{run}.jsonl"))).is_err()
        });
    }

    /// The runs whose process is `root` or one below it, each with the runs
    /// it started, oldest first. `seen` keeps the runs found on earlier
    /// calls, since a process can be looked up only while it runs.
    pub fn runs_below(&self, root: u32, procs: &ProcTable, here: &Here, seen: &mut std::collections::HashSet<String>) -> Vec<FeedDetail> {
        let items: HashMap<&str, Item> = self
            .files
            .iter()
            .filter_map(|(run, f)| {
                let feed = f.feed.as_ref()?;
                Some((run.as_str(), Item { feed, cond: feed.condition(here), modified: f.modified }))
            })
            .collect();
        let below: Vec<&str> = items
            .keys()
            .copied()
            .filter(|run| {
                let below = seen.contains(*run) || u32::try_from(items[run].feed.run.pid).is_ok_and(|pid| pid == root || procs.is_descendant(pid, root));
                if below {
                    seen.insert(run.to_string());
                }
                below
            })
            .collect();
        // Shown under its parent when that is one of them too; else on its
        // own, whatever parent outside the command it names.
        let mut roots: Vec<&str> = below.iter().copied().filter(|run| !(nested(&items, run) && parent(&items, run).is_some_and(|p| below.contains(&p)))).collect();
        roots.sort_by_key(|run| millis(&items[run].feed.run.t));
        roots.into_iter().map(|run| detail(&items, run, here)).collect()
    }

    /// The agent's runs with the feed runs that came from them, and the feed
    /// runs that came from none listed on their own (`RunKind::Feed`):
    /// running ones after the agent's running ones, ended ones after the
    /// agent's ended ones.
    ///
    /// A run is tied to the background shell whose output file its process,
    /// or an ancestor of it below the harness, has as standard output; else
    /// to the one foreground shell running, if there is exactly one and it
    /// began no later than the run. A tie holds once made, since a process
    /// can be looked up only while it runs. A run whose `parent` names
    /// another run in the directory shows under that run instead.
    pub fn attach(&mut self, runs: Vec<Run>, at: &Lookup) -> Vec<Run> {
        let items: HashMap<&str, Item> = self
            .files
            .iter()
            .filter_map(|(run, f)| {
                let feed = f.feed.as_ref()?;
                Some((run.as_str(), Item { feed, cond: feed.condition(at.here), modified: f.modified }))
            })
            .collect();

        let mut tied: HashMap<String, Vec<(&str, FeedDetail)>> = HashMap::new();
        let mut own = Vec::new();
        let mut roots: Vec<&str> = items.keys().copied().filter(|run| !nested(&items, run)).collect();
        roots.sort_by_key(|run| millis(&items[run].feed.run.t));
        for run in roots {
            let item = &items[run];
            let tie = match self.ties.get(run) {
                Some(tie) => Some(tie.clone()),
                None => {
                    let tie = decide(item, &runs, at);
                    if let Some(tie) = &tie {
                        self.ties.insert(run.to_string(), tie.clone());
                    }
                    tie
                }
            };
            let detail = detail(&items, run, at.here);
            match tie {
                Some(Tie::Run(id)) if runs.iter().any(|r| r.id == id) => tied.entry(id).or_default().push((run, detail)),
                _ => own.push((run, detail)),
            }
        }

        let mut runs = runs;
        for run in runs.iter_mut() {
            let Some(mut feeds) = tied.remove(&run.id) else { continue };
            // Several runs in one command (`a && b`): the latest started
            // shows on it, the others on their own.
            let latest = feeds.pop().expect("an entry has a feed");
            own.extend(feeds);
            let (run_id, detail) = latest;
            let told = headline(&items, run_id, at.here);
            run.progress = told.progress;
            run.waiting = told.waiting;
            if told.words.is_some() {
                run.last_event = told.words;
            }
            run.feed = Some(detail);
        }

        let mut listed: Vec<Run> = own
            .into_iter()
            .filter_map(|(run, detail)| own_run(&items, run, detail, at))
            .collect();
        listed.sort_by_key(|r| {
            let at = r.ended_at.as_deref().unwrap_or(&r.started_at);
            (r.state != RunState::Running, std::cmp::Reverse(millis(at)))
        });
        listed.truncate(SHOWN);
        let (mut running, ended): (Vec<Run>, Vec<Run>) = runs.into_iter().partition(|r| r.state == RunState::Running);
        let (own_running, own_ended): (Vec<Run>, Vec<Run>) = listed.into_iter().partition(|r| r.state == RunState::Running);
        running.extend(own_running);
        running.extend(ended);
        running.extend(own_ended);
        running
    }
}

struct Item<'a> {
    feed: &'a Feed,
    cond: Condition,
    modified: SystemTime,
}

/// The run's parent, when it is another run in the directory.
fn parent<'a>(items: &HashMap<&'a str, Item<'a>>, run: &str) -> Option<&'a str> {
    let p = items.get(run)?.feed.run.parent.as_deref()?;
    items.get_key_value(p).map(|(k, _)| *k).filter(|k| *k != run)
}

/// Whether the run shows under its parent: it has one, and following
/// parents reaches a run without one, within `MAX_DEPTH` and without a loop.
fn nested(items: &HashMap<&str, Item>, run: &str) -> bool {
    let mut seen = vec![run];
    let mut at = run;
    for _ in 0..MAX_DEPTH {
        match parent(items, at) {
            None => return at != run,
            Some(p) if seen.contains(&p) => return false,
            Some(p) => {
                seen.push(p);
                at = p;
            }
        }
    }
    false
}

fn children<'a>(items: &HashMap<&'a str, Item<'a>>, run: &str) -> Vec<&'a str> {
    let mut kids: Vec<&str> = items
        .keys()
        .copied()
        .filter(|k| parent(items, k) == Some(run) && nested(items, k))
        .collect();
    kids.sort_by_key(|k| millis(&items[k].feed.run.t));
    kids
}

/// How a run's records are shown: one that cannot be checked from here reads
/// as lost, so nothing it left working or blocked looks live.
fn shown(cond: Condition) -> Condition {
    match cond {
        Condition::Running => Condition::Running,
        Condition::Ended => Condition::Ended,
        _ => Condition::Lost,
    }
}

fn detail(items: &HashMap<&str, Item>, run: &str, here: &Here) -> FeedDetail {
    let item = &items[run];
    let feed = item.feed;
    let cond = shown(item.cond);
    let live = feed.live(cond, here);
    FeedDetail {
        run: feed.run.run.clone(),
        app: feed.run.app.clone(),
        version: feed.run.version.as_deref().map(text),
        title: feed.run.title.as_deref().map(text),
        condition: match item.cond {
            Condition::Running => FeedCondition::Running,
            Condition::Ended => FeedCondition::Ended,
            Condition::Unknown => FeedCondition::Unknown,
            _ => FeedCondition::Lost,
        },
        root: live.iter().find(|r| r.id.is_none()).map(|r| record(r)),
        records: in_tree_order(live.iter().copied().filter(|r| r.id.is_some()).collect()).into_iter().map(record).collect(),
        links: feed
            .links
            .iter()
            .map(|l| FeedLink { record: l.id.clone(), rel: l.rel.clone(), label: text(&l.label), url: l.url.clone() })
            .collect(),
        actions: feed
            .live_actions(cond, here)
            .into_iter()
            .map(|a| FeedAction { record: a.id.clone(), label: text(&a.label), command: a.command.clone(), url: a.url.clone() })
            .collect(),
        notes: feed.notes[feed.notes.len().saturating_sub(NOTES)..]
            .iter()
            .map(|n| FeedNote { record: n.id.clone(), level: level_name(n.level).into(), msg: text(&n.msg) })
            .collect(),
        end: feed.end.as_ref().map(|e| FeedEnd {
            state: e.state.as_str().into(),
            kind: e.kind.map(|k| kind_name(k).into()),
            exit: e.exit,
            msg: text(&e.msg),
        }),
        children: children(items, run).into_iter().map(|k| detail(items, k, here)).collect(),
    }
}

/// Each record before the records beneath it, and records beside each other
/// in the order of their latest report, which puts stages that run one after
/// another in the order they ran. A missing parent sorts first.
fn in_tree_order(mut records: Vec<&Record>) -> Vec<&Record> {
    let times: HashMap<&str, i64> = records
        .iter()
        .filter_map(|r| Some((r.id.as_deref()?, millis(&r.t).unwrap_or(0))))
        .collect();
    records.sort_by_cached_key(|r| {
        let id = r.id.as_deref().unwrap_or("");
        let mut end = 0;
        id.split('/')
            .map(|segment| {
                end += segment.len();
                let at = times.get(&id[..end]).copied().unwrap_or(0);
                end += 1;
                (at, segment.to_string())
            })
            .collect::<Vec<_>>()
    });
    records
}

fn record(r: &Record) -> FeedRecord {
    FeedRecord {
        id: r.id.clone(),
        title: r.title.as_deref().map(text),
        state: r.state.as_str().into(),
        kind: r.kind.map(|k| kind_name(k).into()),
        progress: progress(r),
        msg: r.msg.as_deref().map(text),
    }
}

fn progress(r: &Record) -> Option<u8> {
    let p = r.progress.or_else(|| status_feed::percent(r.done?, r.total?))?;
    u8::try_from(p.clamp(0, 100)).ok()
}

/// What the run's command shows in the pill: how far the run is, what it
/// waits on, and what it says now.
struct Told {
    progress: Option<u8>,
    waiting: Option<String>,
    words: Option<String>,
}

/// From the root record, or the record that is blocked: the run's root
/// first, then its other records, then the runs it started. With neither,
/// what the latest working record says, then how the run ended.
fn headline(items: &HashMap<&str, Item>, run: &str, here: &Here) -> Told {
    let item = &items[run];
    let live = item.feed.live(shown(item.cond), here);
    let root = live.iter().find(|r| r.id.is_none());
    let blocked = blocked_in(items, run, here);
    let working = live.iter().filter(|r| r.id.is_some() && r.state == State::Working).max_by_key(|r| millis(&r.t));
    Told {
        progress: root.and_then(|r| progress(r)),
        waiting: blocked.as_ref().map(|(kind, _)| kind.clone()),
        words: blocked
            .and_then(|(_, words)| words)
            .or_else(|| root.and_then(|r| words(r)))
            .or_else(|| working.and_then(|r| words(r)))
            .or_else(|| item.feed.end.as_ref().map(|e| text(&e.msg))),
    }
}

/// What the first blocked record in the run, then in the runs it started,
/// waits on ("input" when it does not say) and what it says.
fn blocked_in(items: &HashMap<&str, Item>, run: &str, here: &Here) -> Option<(String, Option<String>)> {
    let item = &items[run];
    let live = item.feed.live(shown(item.cond), here);
    let mut blocked = live.iter().filter(|r| r.state == State::Blocked);
    if let Some(r) = blocked.next() {
        let kind = r.kind.map(kind_name).unwrap_or("input");
        return Some((kind.to_string(), words(r)));
    }
    children(items, run).into_iter().find_map(|k| blocked_in(items, k, here))
}

/// A record's message, after its title when it is not the root.
fn words(r: &Record) -> Option<String> {
    let msg = r.msg.as_deref().map(text);
    let title = r.title.as_deref().filter(|_| r.id.is_some()).map(text);
    match (title, msg) {
        (Some(t), Some(m)) => Some(format!("{t}: {m}")),
        (t, m) => m.or(t),
    }
}

/// Where a feed's run belongs, or `None` when it cannot be told yet: a
/// running process this poll's process table does not show.
fn decide(item: &Item, runs: &[Run], at: &Lookup) -> Option<Tie> {
    let foreground = || {
        let start = millis(&item.feed.run.t)?;
        let mut shells = runs.iter().filter(|r| {
            r.kind == RunKind::Shell
                && !r.background
                && r.state == RunState::Running
                && millis(&r.started_at).is_some_and(|s| s <= start + CLOCK_SLACK_MS)
        });
        match (shells.next(), shells.next()) {
            (Some(r), None) => Some(Tie::Run(r.id.clone())),
            _ => None,
        }
    };
    if item.cond != Condition::Running {
        return foreground();
    }
    match origin(item.feed.run.pid, at) {
        Origin::Agent(paths) => runs
            .iter()
            .find(|r| {
                r.kind == RunKind::Shell
                    && r.background
                    && r.output_path.as_deref().is_some_and(|p| {
                        let named = Path::new(p);
                        let real = (at.real_path)(named);
                        paths.iter().any(|w| *w == real || w == named)
                    })
            })
            .map(|r| Tie::Run(r.id.clone()))
            .or_else(foreground),
        Origin::Elsewhere => Some(Tie::Own),
        Origin::Unknown => None,
    }
}

enum Origin {
    /// Below the harness: the files the process and each ancestor of it
    /// below the harness have as standard output.
    Agent(Vec<PathBuf>),
    /// In the process table, not below the harness.
    Elsewhere,
    /// Not in the process table, or no harness runs.
    Unknown,
}

fn origin(pid: i64, at: &Lookup) -> Origin {
    let (Some(harness), Ok(pid)) = (at.harness, u32::try_from(pid)) else {
        return Origin::Unknown;
    };
    if !at.procs.contains(pid) {
        return Origin::Unknown;
    }
    if !at.procs.is_descendant(pid, harness) {
        return Origin::Elsewhere;
    }
    let mut paths = Vec::new();
    let mut p = pid;
    for _ in 0..64 {
        if p == harness {
            break;
        }
        paths.extend((at.stdout)(p));
        let Some(entry) = at.procs.get(p) else { break };
        p = entry.ppid;
    }
    Origin::Agent(paths)
}

/// A feed's run listed on its own, while it runs or its end waits on a
/// person, and for half an hour after it ended unless it took only seconds.
fn own_run(items: &HashMap<&str, Item>, run: &str, detail: FeedDetail, at: &Lookup) -> Option<Run> {
    let item = &items[run];
    let feed = item.feed;
    let (state, ended_at, exit_code) = match (shown(item.cond), &feed.end) {
        (Condition::Running, _) => (RunState::Running, None, None),
        (Condition::Ended, Some(end)) => {
            let state = match end.state {
                State::Done => RunState::Done,
                State::Error => RunState::Failed,
                State::Blocked if end.exit == 0 => RunState::Done,
                State::Blocked => RunState::Failed,
                _ => RunState::Stopped,
            };
            (state, Some(end.t.clone()), i32::try_from(end.exit).ok())
        }
        _ => (RunState::Stopped, Some(stamp(item.modified)), None),
    };
    if state != RunState::Running && !feed.waiting(at.here) {
        let now = chrono::DateTime::<chrono::Utc>::from(at.now).timestamp_millis();
        let (start, end) = (millis(&feed.run.t)?, ended_at.as_deref().and_then(millis)?);
        if now - end > RECENT_MS || end - start < QUICK_MS {
            return None;
        }
    }
    let told = headline(items, run, at.here);
    let app = match &detail.version {
        Some(v) => format!("{} {}", feed.run.app, v),
        None => feed.run.app.clone(),
    };
    Some(Run {
        id: format!("feed:{run}"),
        task_id: None,
        kind: RunKind::Feed,
        description: detail.title.clone().or_else(|| Some(feed.run.app.clone())),
        command: app,
        background: false,
        started_at: feed.run.t.clone(),
        ended_at,
        state,
        exit_code,
        output_path: None,
        last_event: told.words,
        progress: told.progress,
        waiting: told.waiting,
        feed: Some(detail),
    })
}

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Permission => "permission",
        Kind::Question => "question",
        Kind::Auth => "auth",
    }
}

fn level_name(l: Level) -> &'static str {
    match l {
        Level::Info => "info",
        Level::Warn => "warn",
        Level::Error => "error",
    }
}

/// A feed's text as the window shows it: clipped, without the invisible
/// format characters the format lets through outside commands and URLs.
pub(super) fn text(s: &str) -> String {
    let s: String = s.chars().filter(|c| !format_char(*c)).collect();
    let s = s.trim();
    if s.chars().count() <= TEXT_CHARS {
        return s.to_string();
    }
    let mut out: String = s.chars().take(TEXT_CHARS - 1).collect();
    out.push('…');
    out
}

/// Unicode general category Cf, as status-feed's rules list it.
fn format_char(c: char) -> bool {
    matches!(c as u32,
        0x00AD | 0x0600..=0x0605 | 0x061C | 0x06DD | 0x070F | 0x0890..=0x0891 | 0x08E2 | 0x180E
        | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF
        | 0xFFF9..=0xFFFB | 0x110BD | 0x110CD | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3
        | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F)
}

fn millis(rfc3339: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(rfc3339).ok().map(|t| t.timestamp_millis())
}

fn stamp(t: SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/status/feeds");
    const LOOP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/status/feeds-loop");
    /// Running, its gate blocked on an approval; started `CHILD`.
    const RELEASE: &str = "20990101T091000Z-shipit-4101-a1b2";
    const CHILD: &str = "20990101T091200Z-buildit-4102-c3d4";
    /// Ended done, with a working record left behind.
    const ENDED: &str = "20990101T090000Z-shipit-4103-e5f6";
    /// Ended blocked, its approval still awaited.
    const WAITING: &str = "20990101T090500Z-shipit-4104-a7b8";
    /// No end, its process gone, its gate left blocked.
    const LOST: &str = "20990101T090600Z-shipit-4105-c9d0";
    /// No end, written in another boot session.
    const UNKNOWN: &str = "20990101T090700Z-shipit-4106-e1f2";
    const OUTPUT: &str = "/private/tmp/claude-501/-p/s1/tasks/b1.output";

    /// The harness (100) runs a Bash call's shell (200), which runs the
    /// release (4101), which runs the build (4102). A shell tab's shell
    /// (300) runs nothing of the agent's.
    const AGENT_PROCS: &str = "    1     0 100 0.0 launchd\n  100     1 100 0.0 claude\n  200   100 100 0.0 /bin/zsh\n 4101   200 100 0.0 shipit\n 4102  4101 100 0.0 buildit\n  300     1 100 0.0 /bin/zsh\n";
    /// The same release run from the shell tab.
    const TAB_PROCS: &str = "    1     0 100 0.0 launchd\n  100     1 100 0.0 claude\n  300     1 100 0.0 /bin/zsh\n 4101   300 100 0.0 shipit\n 4102  4101 100 0.0 buildit\n";

    fn at(t: &str) -> SystemTime {
        chrono::DateTime::parse_from_rfc3339(t).unwrap().into()
    }

    fn now() -> SystemTime {
        at("2099-01-01T09:20:00Z")
    }

    /// A copy of a fixture directory whose files were last written at
    /// 09:15, removed when dropped.
    struct Dir(PathBuf);

    impl Dir {
        fn of(fixtures: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("twapp-feeds-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            for entry in std::fs::read_dir(fixtures).unwrap().flatten() {
                std::fs::copy(entry.path(), dir.join(entry.file_name())).unwrap();
            }
            let d = Dir(dir);
            for entry in std::fs::read_dir(&d.0).unwrap().flatten() {
                d.written(&entry.path(), at("2099-01-01T09:15:00Z"));
            }
            d
        }

        fn file(&self, run: &str) -> PathBuf {
            self.0.join(format!("{run}.jsonl"))
        }

        fn written(&self, path: &Path, t: SystemTime) {
            std::fs::File::options().write(true).open(path).unwrap().set_modified(t).unwrap();
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn shell(id: &str, background: bool, started: &str, output: Option<&str>) -> Run {
        Run {
            id: id.into(),
            task_id: background.then(|| format!("task-{id}")),
            kind: RunKind::Shell,
            description: Some(format!("call {id}")),
            command: "./release.sh".into(),
            background,
            started_at: started.into(),
            ended_at: None,
            state: RunState::Running,
            exit_code: None,
            output_path: output.map(str::to_string),
            last_event: None,
            progress: None,
            waiting: None,
            feed: None,
        }
    }

    /// One poll at `when`: the processes in `procs`, those of `alive` running,
    /// and `stdout` the files processes have as standard output.
    fn poll(reader: &mut FeedsReader, runs: Vec<Run>, procs: &str, alive: &[i64], stdout: &[(u32, &str)], when: SystemTime) -> Vec<Run> {
        let alive: HashSet<i64> = alive.iter().copied().collect();
        let check = move |pid: i64, _: chrono::DateTime<chrono::FixedOffset>| alive.contains(&pid);
        let here = Here { boot: "", pidns: "", alive: Some(&check), now: Some(when.into()) };
        let files: HashMap<u32, PathBuf> = stdout.iter().map(|(p, f)| (*p, PathBuf::from(f))).collect();
        let lookup = |pid: u32| files.get(&pid).cloned();
        let procs = ProcTable::parse(procs);
        reader.attach(runs, &Lookup { here: &here, harness: Some(100), procs: &procs, stdout: &lookup, real_path: &Path::to_path_buf, now: when })
    }

    fn find<'a>(runs: &'a [Run], id: &str) -> &'a Run {
        runs.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("no run {id} in {:?}", runs.iter().map(|r| &r.id).collect::<Vec<_>>()))
    }

    fn ids(records: &[FeedRecord]) -> Vec<&str> {
        records.iter().map(|r| r.id.as_deref().unwrap_or("")).collect()
    }

    #[test]
    fn the_runs_below_a_process_are_found_and_kept_once_it_ends() {
        let d = Dir::of(FIXTURES);
        let mut reader = FeedsReader::default();
        reader.read(&d.0);
        let alive: HashSet<i64> = [4101, 4102].into_iter().collect();
        let check = move |pid: i64, _: chrono::DateTime<chrono::FixedOffset>| alive.contains(&pid);
        let here = Here { boot: "", pidns: "", alive: Some(&check), now: Some(now().into()) };
        let mut seen = HashSet::new();
        // The shell that ran the release: its run, with the run it started under it.
        let runs = reader.runs_below(200, &ProcTable::parse(AGENT_PROCS), &here, &mut seen);
        assert_eq!(runs.iter().map(|r| r.run.as_str()).collect::<Vec<_>>(), vec![RELEASE]);
        assert_eq!(runs[0].children.iter().map(|r| r.run.as_str()).collect::<Vec<_>>(), vec![CHILD]);
        // A run whose parent run is outside the process shows on its own.
        let child = reader.runs_below(4102, &ProcTable::parse(AGENT_PROCS), &here, &mut HashSet::new());
        assert_eq!(child.iter().map(|r| r.run.as_str()).collect::<Vec<_>>(), vec![CHILD]);
        // Another shell's process has none.
        assert!(reader.runs_below(300, &ProcTable::parse(AGENT_PROCS), &here, &mut HashSet::new()).is_empty());
        // Once its processes are gone, the run found before is still its.
        let gone = ProcTable::parse("    1     0 100 0.0 launchd\n");
        assert_eq!(reader.runs_below(200, &gone, &here, &mut seen).iter().map(|r| r.run.as_str()).collect::<Vec<_>>(), vec![RELEASE]);
    }

    #[test]
    fn a_run_shows_on_the_background_shell_whose_output_its_shell_writes() {
        let d = Dir::of(FIXTURES);
        let mut reader = FeedsReader::default();
        reader.read(&d.0);
        let runs = vec![
            shell("toolu_fg", false, "2099-01-01T09:09:00Z", None),
            shell("toolu_bg", true, "2099-01-01T09:09:30Z", Some(OUTPUT)),
        ];
        // The release's own output is a pipe; its parent shell's is the task file.
        let out = poll(&mut reader, runs, AGENT_PROCS, &[4101, 4102], &[(200, OUTPUT)], now());
        let bg = find(&out, "toolu_bg");
        let feed = bg.feed.as_ref().expect("the release's feed");
        assert_eq!((feed.run.as_str(), feed.app.as_str(), feed.version.as_deref()), (RELEASE, "shipit", Some("1.42.0")));
        assert_eq!(feed.condition, FeedCondition::Running);
        assert_eq!(feed.root.as_ref().map(|r| (r.progress, r.msg.as_deref())), Some((Some(40), Some("Waiting on the gate"))));
        // The line with a bad id is ignored; the rest are the stages, in the
        // order they ran.
        assert_eq!(ids(&feed.records), ["api", "api/run", "api/gate", "api/infra"]);
        assert_eq!(feed.records[1].msg.as_deref(), Some("Workflow 9123 started"));
        let gate = &feed.records[2];
        assert_eq!((gate.state.as_str(), gate.kind.as_deref()), ("blocked", Some("permission")));
        assert_eq!(feed.records[3].progress, Some(60), "3 of 5 tasks");
        assert_eq!(
            feed.links,
            [FeedLink { record: Some("api/run".into()), rel: Some("run".into()), label: "Deploy workflow run".into(), url: "https://ci.example.com/runs/9123".into() }]
        );
        assert_eq!(
            feed.actions,
            [FeedAction { record: Some("api/gate".into()), label: "Approve the production apply".into(), command: Some("shipit approve 11f72f".into()), url: None }]
        );
        assert_eq!(feed.notes.iter().map(|n| (n.level.as_str(), n.msg.as_str())).collect::<Vec<_>>(), [("warn", "Production carries little traffic before 9am")]);
        // The build it started shows under it, not on its own.
        assert_eq!(feed.children.iter().map(|c| c.run.as_str()).collect::<Vec<_>>(), [CHILD]);
        assert_eq!(feed.children[0].root.as_ref().and_then(|r| r.progress), Some(60));
        assert!(out.iter().all(|r| r.id != format!("feed:{CHILD}") && r.id != format!("feed:{RELEASE}")));
        // The pill reads the root's progress and the blocked record, whose
        // message held a zero-width space.
        assert_eq!(bg.waiting.as_deref(), Some("permission"));
        assert_eq!(bg.progress, Some(40));
        assert_eq!(bg.last_event.as_deref(), Some("Gate: Apply waits on environment protection"));
        assert!(find(&out, "toolu_fg").feed.is_none());
    }

    #[test]
    fn a_run_no_output_matches_shows_on_the_one_foreground_shell_running() {
        let d = Dir::of(FIXTURES);
        let fg_out = "/private/tmp/claude-501/-p/s1/tasks/fg.output";
        let mut reader = FeedsReader::default();
        reader.read(&d.0);
        let out = poll(&mut reader, vec![shell("toolu_fg", false, "2099-01-01T09:09:00Z", None)], AGENT_PROCS, &[4101], &[(200, fg_out)], now());
        assert_eq!(find(&out, "toolu_fg").feed.as_ref().map(|f| f.run.as_str()), Some(RELEASE));

        // Two foreground shells running: neither is known to be its.
        let mut reader = FeedsReader::default();
        reader.read(&d.0);
        let two = vec![shell("toolu_a", false, "2099-01-01T09:09:00Z", None), shell("toolu_b", false, "2099-01-01T09:09:10Z", None)];
        let out = poll(&mut reader, two, AGENT_PROCS, &[4101], &[], now());
        assert!(find(&out, "toolu_a").feed.is_none() && find(&out, "toolu_b").feed.is_none());
        let own = find(&out, &format!("feed:{RELEASE}"));
        assert_eq!((own.kind, own.state, own.waiting.as_deref()), (RunKind::Feed, RunState::Running, Some("permission")));
        assert_eq!((own.description.as_deref(), own.command.as_str()), (Some("release api 2.4.1 to production"), "shipit 1.42.0"));

        // A foreground shell that began after the run did not start it.
        let mut reader = FeedsReader::default();
        reader.read(&d.0);
        let out = poll(&mut reader, vec![shell("toolu_late", false, "2099-01-01T09:14:00Z", None)], AGENT_PROCS, &[4101], &[], now());
        assert!(find(&out, "toolu_late").feed.is_none());
        find(&out, &format!("feed:{RELEASE}"));
    }

    #[test]
    fn several_runs_in_one_command_show_the_latest_on_it() {
        let d = Dir::of(FIXTURES);
        let mut reader = FeedsReader::default();
        reader.read(&d.0);
        let out = poll(&mut reader, vec![shell("toolu_fg", false, "2099-01-01T08:59:00Z", None)], AGENT_PROCS, &[4101], &[], now());
        assert_eq!(find(&out, "toolu_fg").feed.as_ref().map(|f| f.run.as_str()), Some(RELEASE));
        // An earlier one that ended is listed on its own.
        assert_eq!(find(&out, &format!("feed:{ENDED}")).state, RunState::Done);
    }

    #[test]
    fn a_tie_holds_after_the_process_ends_and_nothing_left_working_stays_live() {
        let d = Dir::of(FIXTURES);
        let mut reader = FeedsReader::default();
        reader.read(&d.0);
        let runs = || vec![shell("toolu_bg", true, "2099-01-01T09:09:30Z", Some(OUTPUT))];
        poll(&mut reader, runs(), AGENT_PROCS, &[4101], &[(200, OUTPUT)], now());
        // Killed: no process, no end line.
        let out = poll(&mut reader, runs(), "", &[], &[], now());
        let bg = find(&out, "toolu_bg");
        let feed = bg.feed.as_ref().expect("still tied");
        assert_eq!(feed.condition, FeedCondition::Lost);
        assert_eq!(ids(&feed.records), ["api/run"], "only what finished stays");
        assert!(feed.root.is_none() && feed.actions.is_empty());
        assert_eq!((bg.waiting.as_deref(), bg.progress, bg.last_event.as_deref()), (None, None, None));
    }

    #[test]
    fn a_run_outside_the_agent_is_listed_on_its_own_for_good() {
        let d = Dir::of(FIXTURES);
        let mut reader = FeedsReader::default();
        reader.read(&d.0);
        let runs = || vec![shell("toolu_bg", true, "2099-01-01T09:09:30Z", Some(OUTPUT))];
        let out = poll(&mut reader, runs(), TAB_PROCS, &[4101], &[(300, OUTPUT)], now());
        assert!(find(&out, "toolu_bg").feed.is_none());
        assert_eq!(find(&out, &format!("feed:{RELEASE}")).state, RunState::Running);
        // Running ones come before ended ones, the agent's first.
        let states: Vec<_> = out.iter().map(|r| (r.kind, r.state == RunState::Running)).collect();
        assert_eq!(&states[..2], [(RunKind::Shell, true), (RunKind::Feed, true)]);
        let out = poll(&mut reader, runs(), AGENT_PROCS, &[4101], &[(200, OUTPUT)], now());
        assert!(find(&out, "toolu_bg").feed.is_none());
    }

    #[test]
    fn a_run_not_in_the_process_table_yet_is_decided_on_a_later_poll() {
        let d = Dir::of(FIXTURES);
        let mut reader = FeedsReader::default();
        reader.read(&d.0);
        let runs = || vec![shell("toolu_bg", true, "2099-01-01T09:09:30Z", Some(OUTPUT))];
        let out = poll(&mut reader, runs(), "  100     1 100 0.0 claude\n", &[4101], &[], now());
        find(&out, &format!("feed:{RELEASE}"));
        let out = poll(&mut reader, runs(), AGENT_PROCS, &[4101], &[(200, OUTPUT)], now());
        assert_eq!(find(&out, "toolu_bg").feed.as_ref().map(|f| f.run.as_str()), Some(RELEASE));
    }

    #[test]
    fn ended_lost_and_unknown_runs_keep_only_what_is_still_true() {
        let d = Dir::of(FIXTURES);
        let mut reader = FeedsReader::default();
        reader.read(&d.0);
        let out = poll(&mut reader, Vec::new(), AGENT_PROCS, &[], &[], now());

        let ended = find(&out, &format!("feed:{ENDED}"));
        assert_eq!((ended.state, ended.exit_code, ended.ended_at.as_deref()), (RunState::Done, Some(0), Some("2099-01-01T09:05:00.000Z")));
        let feed = ended.feed.as_ref().unwrap();
        assert_eq!(ids(&feed.records), ["web/run", "web/check"], "the watch it left working is gone");
        assert_eq!(feed.end, Some(FeedEnd { state: "done".into(), kind: None, exit: 0, msg: "web serves 7.0.2 in staging".into() }));
        assert_eq!(ended.last_event.as_deref(), Some("web serves 7.0.2 in staging"));

        // Its end waits on a person: the gate and its action stay.
        let waiting = find(&out, &format!("feed:{WAITING}"));
        let feed = waiting.feed.as_ref().unwrap();
        assert_eq!(ids(&feed.records), ["worker/run", "worker/gate"]);
        assert_eq!(feed.actions.iter().map(|a| a.command.as_deref()).collect::<Vec<_>>(), [Some("shipit approve 22a81b")]);
        assert_eq!(waiting.waiting.as_deref(), Some("permission"));

        for run in [LOST, UNKNOWN] {
            let r = find(&out, &format!("feed:{run}"));
            let feed = r.feed.as_ref().unwrap();
            assert_eq!(r.state, RunState::Stopped, "{run}");
            assert!(feed.actions.is_empty() && r.waiting.is_none(), "{run}: its gate is not live");
            assert!(feed.records.iter().all(|x| x.state == "done" || x.state == "error"), "{run}");
        }
        assert_eq!(find(&out, &format!("feed:{UNKNOWN}")).feed.as_ref().unwrap().condition, FeedCondition::Unknown);
        assert!(out.iter().all(|r| !r.id.contains("not-a-feed")));

        // Half an hour on, only the wait is still listed.
        let later = poll(&mut reader, Vec::new(), AGENT_PROCS, &[], &[], at("2099-01-01T09:50:00Z"));
        assert_eq!(later.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), [format!("feed:{WAITING}")]);
    }

    #[test]
    fn runs_naming_each_other_as_parent_are_each_listed() {
        let d = Dir::of(LOOP);
        let mut reader = FeedsReader::default();
        reader.read(&d.0);
        let out = poll(&mut reader, Vec::new(), "", &[4201, 4202], &[], now());
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|r| r.feed.as_ref().is_some_and(|f| f.children.is_empty())));
    }

    #[test]
    fn only_files_that_changed_are_read_again() {
        let d = Dir::of(FIXTURES);
        let mut reader = FeedsReader::default();
        reader.read(&d.0);
        let path = d.file(ENDED);
        let meta = std::fs::metadata(&path).unwrap();
        // The same size and time: not read again, so still a feed.
        std::fs::write(&path, "x".repeat(meta.len() as usize)).unwrap();
        d.written(&path, meta.modified().unwrap());
        reader.read(&d.0);
        assert!(reader.files[ENDED].feed.is_some());
        d.written(&path, now());
        reader.read(&d.0);
        assert!(reader.files[ENDED].feed.is_none());

        let mut f = std::fs::File::options().append(true).open(d.file(LOST)).unwrap();
        std::io::Write::write_all(&mut f, b"{\"type\":\"end\",\"t\":\"2099-01-01T09:08:00.000Z\",\"exit\":1,\"state\":\"error\",\"msg\":\"apply failed\"}\n").unwrap();
        reader.read(&d.0);
        let out = poll(&mut reader, Vec::new(), "", &[], &[], now());
        let lost = find(&out, &format!("feed:{LOST}"));
        assert_eq!((lost.state, lost.exit_code), (RunState::Failed, Some(1)));

        std::fs::remove_file(d.file(LOST)).unwrap();
        reader.read(&d.0);
        assert!(!reader.files.contains_key(LOST));
    }

    #[test]
    fn files_of_runs_over_for_a_day_are_removed() {
        let d = Dir::of(FIXTURES);
        let day_ago = now() - KEEP - Duration::from_secs(60);
        for run in [RELEASE, ENDED, LOST, UNKNOWN, "not-a-feed"] {
            d.written(&d.file(run), day_ago);
        }
        d.written(&d.file(WAITING), now() - KEEP + Duration::from_secs(60));
        let mut reader = FeedsReader::default();
        reader.read(&d.0);
        let alive = |pid: i64, _: chrono::DateTime<chrono::FixedOffset>| pid == 4101;
        reader.prune(&Here { boot: "", pidns: "", alive: Some(&alive), now: Some(now().into()) }, now());
        let mut left: Vec<String> = std::fs::read_dir(&d.0).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        let mut kept: Vec<String> = [RELEASE, CHILD, WAITING].iter().map(|r| format!("{r}.jsonl")).collect();
        kept.sort();
        assert_eq!(left, kept, "a quiet running run, a recent wait and recent runs stay");
        assert_eq!(reader.files.len(), 3);
    }

    #[test]
    fn the_sweep_removes_what_no_open_session_holds_after_a_day() {
        let root = std::env::temp_dir().join(format!("twapp-feeds-sweep-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let open_key = "/work/open".to_string();
        let aged = |path: &Path, t: SystemTime| std::fs::File::open(path).unwrap().set_modified(t).unwrap();
        let day_ago = now() - KEEP - Duration::from_secs(60);
        let dir = |name: &str, t: SystemTime, file: Option<SystemTime>| {
            let d = root.join(name);
            std::fs::create_dir_all(&d).unwrap();
            if let Some(ft) = file {
                std::fs::write(d.join("r.jsonl"), "").unwrap();
                aged(&d.join("r.jsonl"), ft);
            }
            aged(&d, t);
            d
        };
        let open = dir(dir_of(&open_key).file_name().unwrap().to_str().unwrap(), day_ago, Some(day_ago));
        let orphan = dir("0000000000000001", day_ago, Some(day_ago));
        let recent = dir("0000000000000002", day_ago, Some(now()));
        let empty = dir("0000000000000003", day_ago, None);
        std::fs::write(root.join("stray"), "").unwrap();
        aged(&root.join("stray"), day_ago);
        let target = std::env::temp_dir().join(format!("twapp-feeds-sweep-target-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&target).unwrap();
        std::os::unix::fs::symlink(&target, root.join("0000000000000004")).unwrap();

        sweep_in(&root, &[open_key], now() + Duration::from_secs(60));
        assert!(open.is_dir(), "an open session's directory stays, however old");
        assert!(recent.is_dir(), "a directory written within a day stays");
        assert!(!orphan.exists() && !empty.exists() && !root.join("stray").exists(), "what no open session holds goes after a day");
        assert!(std::fs::symlink_metadata(root.join("0000000000000004")).is_err() && target.is_dir(), "a link goes, its target stays");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&target);
    }

    #[test]
    fn a_session_directory_is_owner_only_and_goes_with_the_session() {
        use std::os::unix::fs::PermissionsExt;
        let key = format!("/work/feeds-{}", uuid::Uuid::new_v4());
        let dir = prepare(&key).unwrap();
        assert_eq!(dir, dir_of(&key));
        let mode = |p: &Path| std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.join("r.jsonl"), "").unwrap();
        assert_eq!(prepare(&key).unwrap(), dir);
        assert_eq!(mode(&dir), 0o700);
        remove(&key);
        assert!(!dir.exists());
        remove(&key);

        // A link in its place is refused, and removing it leaves its target.
        let target = std::env::temp_dir().join(format!("twapp-feeds-target-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&target).unwrap();
        std::os::unix::fs::symlink(&target, &dir).unwrap();
        assert!(prepare(&key).is_err());
        remove(&key);
        assert!(target.is_dir() && std::fs::symlink_metadata(&dir).is_err());
        let _ = std::fs::remove_dir_all(&target);
    }

    #[test]
    fn text_loses_invisible_characters_and_is_clipped() {
        assert_eq!(text(" Dispatching the\u{200b} deploy\u{feff} "), "Dispatching the deploy");
        let long = text(&"a".repeat(TEXT_CHARS + 10));
        assert_eq!((long.chars().count(), long.ends_with('…')), (TEXT_CHARS, true));
    }

    /// `TWAPP_LIVE_FEEDS=<dir> cargo test live_feeds -- --ignored --nocapture`
    /// prints the runs a real feed directory gives, as the window gets them.
    /// With `TWAPP_LIVE_HARNESS=<pid>` and `TWAPP_LIVE_OUTPUT=<task output
    /// file>`, a background shell with that output file stands for the
    /// agent's call, and the real process table and standard output lookups
    /// tie the runs to it; `TWAPP_LIVE_FOREGROUND=1` adds a running
    /// foreground call.
    #[test]
    #[ignore]
    fn live_feeds() {
        let dir = PathBuf::from(std::env::var("TWAPP_LIVE_FEEDS").expect("TWAPP_LIVE_FEEDS"));
        let harness = std::env::var("TWAPP_LIVE_HARNESS").ok().and_then(|p| p.parse().ok());
        let hour_ago = stamp(SystemTime::now() - Duration::from_secs(3600));
        let mut runs = Vec::new();
        if let Ok(output) = std::env::var("TWAPP_LIVE_OUTPUT") {
            runs.push(shell("live_background", true, &hour_ago, Some(&output)));
        }
        if std::env::var("TWAPP_LIVE_FOREGROUND").is_ok() {
            runs.push(shell("live_foreground", false, &hour_ago, None));
        }
        let mut reader = FeedsReader::default();
        let started = std::time::Instant::now();
        reader.read(&dir);
        let now = SystemTime::now();
        let here = Here::this_host(now.into());
        let procs = ProcTable::snapshot();
        let out = reader.attach(
            runs,
            &Lookup {
                here: &here,
                harness,
                procs: &procs,
                stdout: &crate::status::proctree::stdout_path,
                real_path: &crate::status::proctree::real_path,
                now,
            },
        );
        println!("read and attached in {:?}", started.elapsed());
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
    }
}
