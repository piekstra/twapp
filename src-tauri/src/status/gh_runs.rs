//! GitHub Actions runs a command waits on (`gh run watch`, or a script that
//! starts a workflow and waits), shown with the run's jobs as a status feed.
//! The run is found by its URL in the command or in its output, which `gh
//! workflow run` and `gh run watch` print, and read with `gh api` every
//! `REFRESH` while it is in progress, through the poll context's
//! `gh_run` (`gui::gh_runs::fetch`). The window never acts on the run.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::Value;

use super::feeds::{text, FeedCondition, FeedDetail, FeedLink, FeedRecord};
use super::runs::{Run, RunKind, RunState};

const REFRESH: Duration = Duration::from_secs(20);
/// How much of an output file's end is searched for a run URL.
const OUTPUT_TAIL: u64 = 64 * 1024;
/// A read still going after this is taken for stuck (`gh` hung), and the
/// run may be asked about again.
const STUCK: Duration = Duration::from_secs(120);

/// A GitHub Actions run: owner, repository and run id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RunRef {
    pub owner: String,
    pub repo: String,
    pub id: u64,
}

impl RunRef {
    fn url(&self) -> String {
        format!("https://github.com/{}/{}/actions/runs/{}", self.owner, self.repo, self.id)
    }
}

/// The last GitHub Actions run URL in `text`.
pub fn last_run_ref(text: &str) -> Option<RunRef> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"https://github\.com/([\w.-]+)/([\w.-]+)/actions/runs/(\d+)").expect("a valid pattern"));
    re.captures_iter(text).last().and_then(|c| {
        Some(RunRef { owner: c[1].to_string(), repo: c[2].to_string(), id: c[3].parse().ok()? })
    })
}

#[derive(Default)]
struct Entry {
    asked: Option<Instant>,
    /// The command that last asked, and whether it ran then.
    asked_by: Option<(String, bool)>,
    /// The commands that ended and have had a read made after that succeed:
    /// it holds how the run stood then.
    read_after_end: HashSet<String>,
    /// The commands that have seen a read reporting the run completed.
    /// GitHub keeps a run's id when it is re-run, so a command that starts
    /// after that reads it again.
    saw_completed: HashSet<String>,
    busy: bool,
    detail: Option<FeedDetail>,
    progress: Option<u8>,
    /// The last failure logged, so one retried every 20 seconds is logged once.
    last_error: Option<String>,
}

/// Whether to ask GitHub about the run now, for one command that waits on
/// it: every `REFRESH` while the command runs, and once it ended, until a
/// read made after that succeeds. A command that saw the run completed
/// does not ask again.
fn due(entry: &Entry, command: &str, running: bool, now: Instant) -> bool {
    let busy = entry.busy && entry.asked.is_some_and(|at| now.duration_since(at) < STUCK);
    if busy || entry.saw_completed.contains(command) {
        return false;
    }
    let waited = entry.asked.is_none_or(|at| now.duration_since(at) >= REFRESH);
    if running {
        return waited;
    }
    let asked_since_end = entry.asked_by.as_ref().is_some_and(|(c, ran)| c == command && !ran);
    !entry.read_after_end.contains(command) && (!asked_since_end || waited)
}

/// Reads a run and its jobs, or says why it could not.
pub type Fetch = fn(&RunRef) -> Result<(FeedDetail, Option<u8>), String>;

/// A `Fetch` that reads nothing, for polls that are not the window's.
pub fn no_fetch(_: &RunRef) -> Result<(FeedDetail, Option<u8>), String> {
    Err("not read outside the window".into())
}

/// An output file's length when it was searched, and the run it named.
type Searched = (u64, Option<RunRef>);

/// The runs found so far and what GitHub last said about each.
#[derive(Default, Clone)]
pub struct GhRuns {
    entries: Arc<Mutex<HashMap<RunRef, Entry>>>,
    /// The run each command's output names, by command id, with the output
    /// file's length when it was searched, so a file is searched again only
    /// once it grew.
    found: Arc<Mutex<HashMap<String, Searched>>>,
}

impl GhRuns {
    /// The run a command's output names, read only from a task output file.
    fn in_output(&self, run: &Run) -> Option<RunRef> {
        let path = std::path::Path::new(run.output_path.as_deref()?);
        let is_task_output = path.extension().is_some_and(|e| e == "output")
            && path.parent().and_then(std::path::Path::file_name).is_some_and(|d| d == "tasks");
        if !is_task_output {
            return None;
        }
        let len = std::fs::metadata(path).ok()?.len();
        if let Some((seen, found)) = self.found.lock().get(&run.id) {
            if *seen == len {
                return found.clone();
            }
        }
        let found = super::tail_lines(path, OUTPUT_TAIL).and_then(|(lines, _)| last_run_ref(&lines.join("\n")));
        self.found.lock().insert(run.id.clone(), (len, found.clone()));
        found
    }

    /// Give each of the agent's commands that waits on a GitHub Actions run
    /// that run's jobs, asking GitHub with `fetch` when due (`due`). A
    /// command a program's own status feed already describes is left as it
    /// is. A read that fails is tried again on the same terms, and the
    /// command shows what was last read, or only itself.
    pub fn attach(&self, mut runs: Vec<Run>, now: Instant, fetch: Fetch) -> Vec<Run> {
        for run in runs.iter_mut() {
            if run.feed.is_some() || !matches!(run.kind, RunKind::Shell | RunKind::Monitor) {
                continue;
            }
            let found = last_run_ref(&run.command).or_else(|| self.in_output(run));
            let Some(found) = found else { continue };
            let running = run.state == RunState::Running;
            let ask = {
                let mut entries = self.entries.lock();
                let entry = entries.entry(found.clone()).or_default();
                let ask = due(entry, &run.id, running, now);
                if ask {
                    entry.busy = true;
                    entry.asked = Some(now);
                    entry.asked_by = Some((run.id.clone(), running));
                }
                ask
            };
            if ask {
                let (entries, key, command) = (self.entries.clone(), found.clone(), run.id.clone());
                let read = move || {
                    let read = fetch(&key);
                    let mut entries = entries.lock();
                    let entry = entries.entry(key.clone()).or_default();
                    entry.busy = false;
                    match read {
                        Ok((detail, progress)) => {
                            if detail.condition == FeedCondition::Ended {
                                entry.saw_completed.insert(command.clone());
                            }
                            entry.detail = Some(detail);
                            entry.progress = progress;
                            entry.last_error = None;
                            if !running {
                                entry.read_after_end.insert(command);
                            }
                        }
                        Err(e) if entry.last_error.as_ref() != Some(&e) => {
                            log::warn!("could not read GitHub Actions run {}/{}#{}: {e}", key.owner, key.repo, key.id);
                            entry.last_error = Some(e);
                        }
                        Err(_) => {}
                    }
                };
                if cfg!(test) {
                    read();
                } else {
                    std::thread::spawn(read);
                }
            }
            if let Some(detail) = self.entries.lock().get(&found).and_then(|e| e.detail.clone().map(|d| (d, e.progress))) {
                run.progress = if running { detail.1 } else { None };
                run.feed = Some(detail.0);
            }
        }
        runs
    }
}

/// What a run and its jobs, as the GitHub API returns them, say: a feed with
/// one record per job, and how far the run is by steps done.
pub fn describe(run: &RunRef, summary: &Value, jobs: &Value) -> (FeedDetail, Option<u8>) {
    let s = |v: &Value, k: &str| v[k].as_str().map(text).filter(|t| !t.is_empty());
    let mut done = 0usize;
    let mut total = 0usize;
    let records: Vec<FeedRecord> = jobs["jobs"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|job| {
            let steps = job["steps"].as_array().cloned().unwrap_or_default();
            let finished = steps.iter().filter(|st| st["status"] == "completed").count();
            done += finished;
            total += steps.len();
            let (state, kind, msg) = job_state(job, &steps);
            FeedRecord {
                id: Some(format!("job-{}", job["id"].as_u64().unwrap_or_default())),
                title: s(job, "name"),
                state: state.to_string(),
                kind: kind.map(str::to_string),
                progress: (!steps.is_empty() && state == "working").then(|| (finished * 100 / steps.len()) as u8),
                msg,
            }
        })
        .collect();
    let ended = summary["status"] == "completed";
    let title = s(summary, "display_title").or_else(|| s(summary, "name"));
    let detail = FeedDetail {
        run: run.id.to_string(),
        app: "GitHub Actions".into(),
        version: None,
        title: match (s(summary, "name"), &title) {
            (Some(workflow), Some(t)) if &workflow != t => Some(format!("{}: {}", workflow, t)),
            _ => title,
        },
        condition: if ended { FeedCondition::Ended } else { FeedCondition::Running },
        root: None,
        records,
        links: vec![FeedLink { record: None, rel: None, label: format!("{}/{}#{}", run.owner, run.repo, run.id), url: s(summary, "html_url").filter(|u| u.starts_with("https://github.com/")).unwrap_or_else(|| run.url()) }],
        actions: Vec::new(),
        notes: Vec::new(),
        end: None,
        children: Vec::new(),
    };
    let progress = (!ended && total > 0).then(|| (done * 100 / total).min(99) as u8);
    (detail, progress)
}

/// A job's state for a feed record, what it waits on, and what it is doing.
fn job_state(job: &Value, steps: &[Value]) -> (&'static str, Option<&'static str>, Option<String>) {
    match (job["status"].as_str().unwrap_or(""), job["conclusion"].as_str()) {
        ("completed", Some("success" | "skipped" | "neutral")) => ("done", None, None),
        ("completed", Some(c)) => ("error", None, Some(text(&c.replace('_', " ")))),
        ("completed", None) => ("done", None, None),
        ("waiting", _) => ("blocked", Some("permission"), Some("waits for a deployment review".into())),
        ("queued" | "pending" | "requested", _) => ("idle", None, Some("waits for a runner".into())),
        _ => {
            let step = steps.iter().find(|st| st["status"] == "in_progress").and_then(|st| st["name"].as_str());
            ("working", None, step.map(text))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_url_is_found_in_a_command_or_its_output() {
        let r = last_run_ref("Created https://github.com/acme/app/actions/runs/12 then https://github.com/acme/app.svc/actions/runs/345/job/9");
        assert_eq!(r, Some(RunRef { owner: "acme".into(), repo: "app.svc".into(), id: 345 }));
        assert_eq!(last_run_ref("gh run watch $R --exit-status"), None);
        assert_eq!(last_run_ref("https://github.com/acme/app/pull/3"), None);
    }

    fn shell(id: &str, state: RunState, command: &str) -> Run {
        Run {
            id: id.into(),
            task_id: None,
            kind: RunKind::Shell,
            description: None,
            command: command.into(),
            background: true,
            started_at: "2099-01-01T09:00:00Z".into(),
            ended_at: None,
            state,
            exit_code: None,
            output_path: None,
            last_event: None,
            progress: None,
            waiting: None,
            feed: None,
        }
    }

    static READS: Mutex<Vec<bool>> = parking_lot::const_mutex(Vec::new());
    static COMPLETED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    fn stand_in(r: &RunRef) -> Result<(FeedDetail, Option<u8>), String> {
        let done = COMPLETED.load(std::sync::atomic::Ordering::SeqCst);
        READS.lock().push(done);
        let summary = serde_json::json!({"name": "ci", "status": if done { "completed" } else { "in_progress" }});
        Ok(describe(r, &summary, &serde_json::json!({"jobs": []})))
    }

    #[test]
    fn a_run_is_read_while_the_command_runs_and_once_after_it_ends() {
        let gh = GhRuns::default();
        let cmd = "gh run watch https://github.com/acme/app/actions/runs/9";
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let reads = || READS.lock().len();

        let out = gh.attach(vec![shell("a", RunState::Running, cmd)], at(0), stand_in);
        assert_eq!(out[0].feed.as_ref().unwrap().app, "GitHub Actions");
        gh.attach(vec![shell("a", RunState::Running, cmd)], at(5), stand_in);
        assert_eq!(reads(), 1, "not again within 20 s");
        gh.attach(vec![shell("a", RunState::Running, cmd)], at(21), stand_in);
        assert_eq!(reads(), 2);

        // A first watcher gives up while a second one starts on the same run.
        gh.attach(vec![shell("a", RunState::Stopped, cmd), shell("b", RunState::Running, cmd)], at(22), stand_in);
        assert_eq!(reads(), 3, "read at once for the one that ended");
        gh.attach(vec![shell("a", RunState::Stopped, cmd), shell("b", RunState::Running, cmd)], at(43), stand_in);
        assert_eq!(reads(), 4, "the running one keeps it read");

        // The run completes and the second watcher ends: read once more.
        COMPLETED.store(true, std::sync::atomic::Ordering::SeqCst);
        let out = gh.attach(vec![shell("a", RunState::Stopped, cmd), shell("b", RunState::Done, cmd)], at(44), stand_in);
        assert_eq!(reads(), 5);
        assert_eq!(out[1].feed.as_ref().unwrap().condition, FeedCondition::Ended);
        assert_eq!(out[1].progress, None);
        gh.attach(vec![shell("b", RunState::Done, cmd)], at(200), stand_in);
        assert_eq!(reads(), 5, "a command that saw it completed does not read it again");

        // Re-run under the same id: a new watcher reads it again.
        COMPLETED.store(false, std::sync::atomic::Ordering::SeqCst);
        let out = gh.attach(vec![shell("b", RunState::Done, cmd), shell("d", RunState::Running, cmd)], at(210), stand_in);
        assert_eq!(reads(), 6);
        assert_eq!(out[1].feed.as_ref().unwrap().condition, FeedCondition::Running);

        let mut own = shell("c", RunState::Running, cmd);
        own.feed = out[1].feed.clone();
        own.feed.as_mut().unwrap().app = "mdep".into();
        assert_eq!(gh.attach(vec![own], at(300), stand_in)[0].feed.as_ref().unwrap().app, "mdep", "a program's own feed stays");
    }

    #[test]
    fn a_failed_read_after_the_command_ended_is_tried_again() {
        let now = Instant::now();
        let failed = Entry { asked: Some(now), asked_by: Some(("a".into(), false)), ..Default::default() };
        assert!(!due(&failed, "a", false, now), "asked after the end and failed: waits");
        assert!(due(&failed, "a", false, now + REFRESH), "then tries again");
        assert!(due(&failed, "b", false, now), "another command that ended asks at once");
        let read = Entry { read_after_end: ["a".to_string()].into(), ..Default::default() };
        assert!(!due(&read, "a", false, now));
        let stuck = Entry { busy: true, asked: Some(now), ..Default::default() };
        assert!(!due(&stuck, "a", true, now + REFRESH));
        assert!(due(&stuck, "a", true, now + STUCK), "a read that hung no longer holds the run");
    }

    #[test]
    fn jobs_become_records_and_steps_say_how_far_the_run_is() {
        let fixture = |name: &str| -> Value {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/status/gh_runs").join(name);
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
        };
        let run = RunRef { owner: "acme".into(), repo: "app".into(), id: 77 };
        let (detail, progress) = describe(&run, &fixture("run.json"), &fixture("jobs.json"));
        assert_eq!(detail.title.as_deref(), Some("Build snapshot: Build the user service"));
        assert_eq!(detail.condition, FeedCondition::Running);
        let states: Vec<_> = detail.records.iter().map(|r| (r.title.clone().unwrap(), r.state.clone(), r.msg.clone())).collect();
        assert_eq!(
            states,
            [
                ("test".into(), "done".into(), None),
                ("build".into(), "working".into(), Some("Publish the image".into())),
                ("deploy".into(), "idle".into(), Some("waits for a runner".into())),
                ("approve".into(), "blocked".into(), Some("waits for a deployment review".into())),
                ("lint".into(), "error".into(), Some("timed out".into())),
            ]
        );
        assert_eq!(detail.records[1].progress, Some(50));
        assert_eq!(progress, Some(62), "5 of 8 steps");
        assert_eq!(detail.links[0].url, "https://github.com/acme/app/actions/runs/77");

        let mut ended = fixture("run.json");
        ended["status"] = "completed".into();
        let (detail, progress) = describe(&run, &ended, &fixture("jobs.json"));
        assert_eq!((detail.condition, progress), (FeedCondition::Ended, None));
    }
}
