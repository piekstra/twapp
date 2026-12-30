//! Reading a pull request's checks or a GitHub Actions run with `gh`, for
//! the status engine's `PollContext::gh_run` (`status::gh_runs`).

use serde_json::Value;

use super::shell_env::{run_tool_sync, TOOL_GH};
use crate::status::feeds::FeedDetail;
use crate::status::gh_runs::{describe, describe_checks, Target};

fn gh(args: &[&str]) -> Result<Value, String> {
    let out = run_tool_sync(&TOOL_GH, args)?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{}: {}", out.status, err.lines().next().unwrap_or("").chars().take(200).collect::<String>()));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("not JSON: {e}"))
}

/// The pull request's checks, or the run and its jobs, or why they could
/// not be read.
pub fn fetch(target: &Target) -> Result<(FeedDetail, Option<u8>), String> {
    match target {
        Target::Checks(pr) => {
            let (repo, number) = (format!("{}/{}", pr.owner, pr.repo), pr.number.to_string());
            let view = gh(&["pr", "view", &number, "-R", &repo, "--json", "title,url,statusCheckRollup"])?;
            Ok(describe_checks(pr, &view))
        }
        Target::Run(run) => {
            let base = format!("repos/{}/{}/actions/runs/{}", run.owner, run.repo, run.id);
            let summary = gh(&["api", &base])?;
            let jobs = gh(&["api", &format!("{base}/jobs?per_page=100")])?;
            Ok(describe(run, &summary, &jobs))
        }
    }
}
