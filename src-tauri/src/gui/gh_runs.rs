//! Reading a GitHub Actions run with `gh api`, for the status engine's
//! `PollContext::gh_run` (`status::gh_runs`).

use serde_json::Value;

use super::shell_env::{run_tool_sync, TOOL_GH};
use crate::status::feeds::FeedDetail;
use crate::status::gh_runs::{describe, RunRef};

fn gh_api(path: &str) -> Result<Value, String> {
    let out = run_tool_sync(&TOOL_GH, &["api", path])?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{}: {}", out.status, err.lines().next().unwrap_or("").chars().take(200).collect::<String>()));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("not JSON: {e}"))
}

/// The run and its jobs, or why they could not be read.
pub fn fetch(run: &RunRef) -> Result<(FeedDetail, Option<u8>), String> {
    let base = format!("repos/{}/{}/actions/runs/{}", run.owner, run.repo, run.id);
    let summary = gh_api(&base)?;
    let jobs = gh_api(&format!("{base}/jobs?per_page=100"))?;
    Ok(describe(run, &summary, &jobs))
}
