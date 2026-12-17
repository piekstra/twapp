//! GitHub Actions runs a command waits on (`gh run watch`, or a script that
//! starts a workflow and waits), shown with the run's jobs as a status feed.
//! The run is found by its URL in the command or in its output, which `gh
//! workflow run` and `gh run watch` print, and read with `gh api` every
//! `REFRESH` while it is in progress. The window never acts on the run.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::Value;

use super::feeds::{FeedCondition, FeedDetail, FeedLink, FeedRecord};
use super::runs::{Run, RunKind, RunState};

const REFRESH: Duration = Duration::from_secs(20);
/// How much of an output file's end is searched for a run URL.
const OUTPUT_TAIL: u64 = 64 * 1024;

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
    let re = regex::Regex::new(r"https://github\.com/([\w.-]+)/([\w.-]+)/actions/runs/(\d+)").expect("a valid pattern");
    re.captures_iter(text).last().and_then(|c| {
        Some(RunRef { owner: c[1].to_string(), repo: c[2].to_string(), id: c[3].parse().ok()? })
    })
}

#[derive(Default)]
struct Entry {
    asked: Option<Instant>,
    busy: bool,
    detail: Option<FeedDetail>,
    progress: Option<u8>,
}

/// The runs found so far and what GitHub last said about each.
#[derive(Default, Clone)]
pub struct GhRuns {
    entries: Arc<Mutex<HashMap<RunRef, Entry>>>,
}

impl GhRuns {
    /// Give each of the agent's commands that waits on a GitHub Actions run
    /// that run's jobs, fetching them again when due. A command a program's
    /// own status feed already describes is left as it is.
    pub fn attach(&self, mut runs: Vec<Run>, now: Instant) -> Vec<Run> {
        for run in runs.iter_mut() {
            if run.feed.is_some() || !matches!(run.kind, RunKind::Shell | RunKind::Monitor) {
                continue;
            }
            let found = last_run_ref(&run.command).or_else(|| {
                let path = run.output_path.as_deref()?;
                let (lines, _) = super::tail_lines(std::path::Path::new(path), OUTPUT_TAIL)?;
                last_run_ref(&lines.join("\n"))
            });
            let Some(found) = found else { continue };
            let due = {
                let mut entries = self.entries.lock();
                let entry = entries.entry(found.clone()).or_default();
                let ended = entry.detail.as_ref().is_some_and(|d| d.condition == FeedCondition::Ended);
                // A command that already ended is read once, for how the run ended.
                let wanted = !ended && (run.state == RunState::Running || entry.asked.is_none());
                let due = wanted && !entry.busy && entry.asked.is_none_or(|at| now.duration_since(at) >= REFRESH);
                if due {
                    entry.busy = true;
                    entry.asked = Some(now);
                }
                if let Some(detail) = &entry.detail {
                    run.feed = Some(detail.clone());
                    if run.state == RunState::Running {
                        run.progress = entry.progress;
                    }
                }
                due
            };
            if due {
                let entries = self.entries.clone();
                std::thread::spawn(move || {
                    let read = fetch(&found);
                    let mut entries = entries.lock();
                    let entry = entries.entry(found).or_default();
                    entry.busy = false;
                    if let Some((detail, progress)) = read {
                        entry.detail = Some(detail);
                        entry.progress = progress;
                    }
                });
            }
        }
        runs
    }
}

fn gh_api(path: &str) -> Option<Value> {
    let out = crate::gui::shell_env::run_tool_sync(&crate::gui::shell_env::TOOL_GH, &["api", path]).ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

fn fetch(run: &RunRef) -> Option<(FeedDetail, Option<u8>)> {
    let base = format!("repos/{}/{}/actions/runs/{}", run.owner, run.repo, run.id);
    let summary = gh_api(&base)?;
    let jobs = gh_api(&format!("{}/jobs?per_page=100", base))?;
    Some(describe(run, &summary, &jobs))
}

/// What a run and its jobs, as the GitHub API returns them, say: a feed with
/// one record per job, and how far the run is by steps done.
pub fn describe(run: &RunRef, summary: &Value, jobs: &Value) -> (FeedDetail, Option<u8>) {
    let s = |v: &Value, k: &str| v[k].as_str().map(str::to_string);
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
        links: vec![FeedLink { record: None, rel: None, label: format!("{}/{}#{}", run.owner, run.repo, run.id), url: s(summary, "html_url").unwrap_or_else(|| run.url()) }],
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
        ("completed", Some(c)) => ("error", None, Some(c.replace('_', " "))),
        ("completed", None) => ("done", None, None),
        ("waiting", _) => ("blocked", Some("permission"), Some("waits for a deployment review".into())),
        ("queued" | "pending" | "requested", _) => ("idle", None, Some("waits for a runner".into())),
        _ => {
            let step = steps.iter().find(|st| st["status"] == "in_progress").and_then(|st| st["name"].as_str());
            ("working", None, step.map(str::to_string))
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
