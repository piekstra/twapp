//! Reading a GitHub Actions run with `gh api`, for the status engine's
//! `PollContext::gh_run` (`status::gh_runs`).

use std::collections::HashSet;

use parking_lot::Mutex;
use serde_json::Value;

use super::shell_env::{run_tool_sync, TOOL_GH};
use crate::status::feeds::FeedDetail;
use crate::status::gh_runs::{describe, RunRef};

/// Failures already logged, so one retried every 20 seconds is logged once.
static LOGGED: Mutex<Option<HashSet<String>>> = parking_lot::const_mutex(None);

fn gh_api(path: &str) -> Result<Value, String> {
    let out = run_tool_sync(&TOOL_GH, &["api", path])?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{}: {}", out.status, err.lines().next().unwrap_or("").chars().take(200).collect::<String>()));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("not JSON: {e}"))
}

/// The run and its jobs, or `None` with the reason logged.
pub fn fetch(run: &RunRef) -> Option<(FeedDetail, Option<u8>)> {
    let base = format!("repos/{}/{}/actions/runs/{}", run.owner, run.repo, run.id);
    let read = gh_api(&base).and_then(|summary| Ok((summary, gh_api(&format!("{base}/jobs?per_page=100"))?)));
    match read {
        Ok((summary, jobs)) => Some(describe(run, &summary, &jobs)),
        Err(e) => {
            let line = format!("could not read GitHub Actions run {}/{}#{}: {e}", run.owner, run.repo, run.id);
            if LOGGED.lock().get_or_insert_with(HashSet::new).insert(line.clone()) {
                log::warn!("{line}");
            }
            None
        }
    }
}
