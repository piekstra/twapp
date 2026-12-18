//! GitHub's side of the review view: one GraphQL query for the pull request,
//! its conversation, review threads, checks and commits, and the REST file
//! list for the diffs, both through `gh api`.

use serde_json::Value;

use super::{Check, Commit, Event, FileChange, PullView, Thread, ThreadComment};
use crate::gui::shell_env::{run_tool_sync, TOOL_GH};

const QUERY: &str = include_str!("github.graphql");
/// The most of each list the query asks for; more is reported as truncated.
const PAGE: u64 = 100;

/// `(owner, repo, number)` from `https://github.com/<owner>/<repo>/pull/<n>`,
/// with or without a trailing path such as `/files`.
pub fn parse_url(url: &str) -> Option<(String, String, u64)> {
    let rest = url.trim().strip_prefix("https://github.com/")?;
    let mut parts = rest.split(['/', '#', '?']);
    let owner = parts.next().filter(|s| !s.is_empty())?;
    let repo = parts.next().filter(|s| !s.is_empty())?;
    if parts.next()? != "pull" {
        return None;
    }
    let number = parts.next()?.parse().ok()?;
    Some((owner.to_string(), repo.to_string(), number))
}

fn gh(args: &[&str]) -> Result<Value, String> {
    let out = run_tool_sync(&TOOL_GH, args)?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err.lines().next().unwrap_or("gh failed").chars().take(300).collect());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("reading gh output: {e}"))
}

pub fn fetch(owner: &str, repo: &str, number: u64) -> Result<PullView, String> {
    let query = format!("query={QUERY}");
    let data = gh(&["api", "graphql", "-f", &query, "-F", &format!("owner={owner}"), "-F", &format!("name={repo}"), "-F", &format!("number={number}")])?;
    let files = gh(&["api", &format!("repos/{owner}/{repo}/pulls/{number}/files?per_page=100"), "--paginate", "--slurp"])?;
    let url = format!("https://github.com/{owner}/{repo}/pull/{number}");
    parse(&url, &format!("{owner}/{repo}"), number, &data, &files)
}

fn s(v: &Value, pointer: &str) -> String {
    v.pointer(pointer).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn n(v: &Value, pointer: &str) -> u64 {
    v.pointer(pointer).and_then(Value::as_u64).unwrap_or_default()
}

fn nodes<'a>(v: &'a Value, pointer: &str) -> &'a [Value] {
    v.pointer(pointer).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default()
}

/// A login, or "ghost" for a deleted account, as GitHub shows it.
fn login(v: &Value) -> String {
    Some(s(v, "/author/login")).filter(|l| !l.is_empty()).unwrap_or_else(|| "ghost".into())
}

/// Build the view from the GraphQL answer and the slurped REST file pages.
pub fn parse(url: &str, repo: &str, number: u64, data: &Value, files: &Value) -> Result<PullView, String> {
    let pr = data.pointer("/data/repository/pullRequest").filter(|v| !v.is_null()).ok_or_else(|| {
        let msg = s(data, "/errors/0/message");
        if msg.is_empty() { "GitHub returned no pull request".to_string() } else { msg }
    })?;
    let state = match s(pr, "/state").as_str() {
        "MERGED" => "merged",
        "CLOSED" => "closed",
        _ if pr.get("isDraft").and_then(Value::as_bool) == Some(true) => "draft",
        _ => "open",
    };
    let mut truncated = Vec::new();
    let mut over = |what: &str, total: u64| {
        if total > PAGE {
            truncated.push(format!("only the first {PAGE} of {total} {what}"));
        }
    };
    over("comments", n(pr, "/comments/totalCount"));
    over("reviews", n(pr, "/reviews/totalCount"));
    over("review threads", n(pr, "/reviewThreads/totalCount"));
    let commit_count = n(pr, "/commits/totalCount");
    if commit_count > PAGE {
        truncated.push(format!("only the last {PAGE} of {commit_count} commits"));
    }

    let commit_nodes = nodes(pr, "/commits/nodes");
    let commits = commit_nodes
        .iter()
        .map(|c| Commit {
            sha: s(c, "/commit/oid"),
            title: s(c, "/commit/messageHeadline"),
            author: Some(s(c, "/commit/author/user/login")).filter(|l| !l.is_empty()).unwrap_or_else(|| s(c, "/commit/author/name")),
            at: s(c, "/commit/committedDate"),
        })
        .collect();
    let checks = commit_nodes.last().map(|c| nodes(c, "/commit/statusCheckRollup/contexts/nodes").iter().map(check).collect()).unwrap_or_default();

    let mut timeline: Vec<Event> = nodes(pr, "/comments/nodes")
        .iter()
        .map(|c| Event::Comment { author: login(c), at: s(c, "/createdAt"), body: s(c, "/body"), url: s(c, "/url") })
        .collect();
    // A review with no text only carries its threads' comments, which the
    // threads show; an approval or a request for changes says something alone.
    timeline.extend(nodes(pr, "/reviews/nodes").iter().filter_map(|r| {
        let state = s(r, "/state").to_lowercase();
        let body = s(r, "/body");
        if body.trim().is_empty() && state == "commented" {
            return None;
        }
        Some(Event::Review { author: login(r), at: s(r, "/submittedAt"), state, body, url: s(r, "/url") })
    }));
    timeline.sort_by(|a, b| at(a).cmp(at(b)));

    let threads = nodes(pr, "/reviewThreads/nodes")
        .iter()
        .map(|t| {
            let comments = nodes(t, "/comments/nodes");
            Thread {
                path: s(t, "/path"),
                line: t.get("line").and_then(Value::as_u64),
                original_line: t.get("originalLine").and_then(Value::as_u64),
                resolved: t.get("isResolved").and_then(Value::as_bool).unwrap_or(false),
                outdated: t.get("isOutdated").and_then(Value::as_bool).unwrap_or(false),
                diff_hunk: comments.first().map(|c| s(c, "/diffHunk")).unwrap_or_default(),
                comments: comments.iter().map(|c| ThreadComment { author: login(c), at: s(c, "/createdAt"), body: s(c, "/body"), url: s(c, "/url") }).collect(),
            }
        })
        .collect();

    let files: Vec<FileChange> = files
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|page| page.as_array().cloned().unwrap_or_default())
        .map(|f| FileChange {
            path: s(&f, "/filename"),
            previous_path: f.get("previous_filename").and_then(Value::as_str).map(str::to_string),
            status: match s(&f, "/status").as_str() {
                "added" => "added",
                "removed" => "removed",
                "renamed" => "renamed",
                _ => "modified",
            }
            .to_string(),
            additions: n(&f, "/additions"),
            deletions: n(&f, "/deletions"),
            patch: f.get("patch").and_then(Value::as_str).map(str::to_string),
        })
        .collect();
    let file_count = n(pr, "/changedFiles");
    if (files.len() as u64) < file_count {
        truncated.push(format!("only {} of {} changed files", files.len(), file_count));
    }

    Ok(PullView {
        url: url.to_string(),
        forge: "GitHub".into(),
        repo: repo.to_string(),
        number,
        title: s(pr, "/title"),
        body: s(pr, "/body"),
        state: state.into(),
        author: login(pr),
        created_at: s(pr, "/createdAt"),
        updated_at: s(pr, "/updatedAt"),
        base: s(pr, "/baseRefName"),
        head: s(pr, "/headRefName"),
        labels: nodes(pr, "/labels/nodes").iter().map(|l| s(l, "/name")).collect(),
        review: Some(s(pr, "/reviewDecision").to_lowercase()).filter(|r| !r.is_empty()),
        mergeable: match (state, s(pr, "/mergeable").as_str()) {
            ("open" | "draft", "MERGEABLE") => Some("mergeable".into()),
            ("open" | "draft", "CONFLICTING") => Some("conflicting".into()),
            _ => None,
        },
        additions: n(pr, "/additions"),
        deletions: n(pr, "/deletions"),
        checks,
        commits,
        commit_count,
        files,
        file_count,
        timeline,
        threads,
        truncated,
    })
}

fn at(e: &Event) -> &str {
    match e {
        Event::Comment { at, .. } | Event::Review { at, .. } => at,
    }
}

fn check(c: &Value) -> Check {
    if c.get("__typename").and_then(Value::as_str) == Some("StatusContext") {
        let state = match s(c, "/state").as_str() {
            "SUCCESS" => "success",
            "FAILURE" | "ERROR" => "failure",
            _ => "pending",
        };
        return Check { name: s(c, "/context"), state: state.into(), url: c.get("targetUrl").and_then(Value::as_str).map(str::to_string) };
    }
    let state = if s(c, "/status") != "COMPLETED" {
        "pending"
    } else {
        match s(c, "/conclusion").as_str() {
            "SUCCESS" => "success",
            "SKIPPED" => "skipped",
            "NEUTRAL" => "neutral",
            _ => "failure",
        }
    };
    Check { name: s(c, "/name"), state: state.into(), url: c.get("detailsUrl").and_then(Value::as_str).map(str::to_string) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let path = format!("{}/tests/fixtures/pull_view/{}", env!("CARGO_MANIFEST_DIR"), name);
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn names_the_pull_request_in_a_url() {
        assert_eq!(parse_url("https://github.com/acme/web/pull/12"), Some(("acme".into(), "web".into(), 12)));
        assert_eq!(parse_url("https://github.com/acme/web/pull/12/files#diff-1"), Some(("acme".into(), "web".into(), 12)));
        assert_eq!(parse_url("https://github.com/acme/web/issues/12"), None);
        assert_eq!(parse_url("https://github.com/acme/web/pull/x"), None);
        assert_eq!(parse_url("https://gitlab.com/acme/web/pull/12"), None);
    }

    #[test]
    fn reads_a_pull_request_with_reviews_threads_checks_and_files() {
        let view = parse("https://github.com/acme/web/pull/7", "acme/web", 7, &fixture("github-graphql.json"), &fixture("github-files.json")).unwrap();
        assert_eq!(view.title, "Cache rendered pages");
        assert_eq!(view.state, "open");
        assert_eq!(view.review.as_deref(), Some("changes_requested"));
        assert_eq!(view.mergeable.as_deref(), Some("mergeable"));
        assert_eq!(view.labels, vec!["performance"]);
        // The second commit's checks are the ones shown.
        assert_eq!(view.checks.iter().map(|c| (c.name.as_str(), c.state.as_str())).collect::<Vec<_>>(), vec![("test", "failure"), ("lint", "success"), ("label", "skipped"), ("deploy/preview", "pending")]);
        assert_eq!(view.commits.len(), 2);
        assert_eq!(view.commits[1].author, "Sam Example");
        // Oldest first; the review with no text is left to its thread.
        let kinds: Vec<&str> = view.timeline.iter().map(|e| match e { Event::Comment { .. } => "comment", Event::Review { state, .. } => state }).collect();
        assert_eq!(kinds, vec!["comment", "changes_requested"]);
        assert_eq!(view.threads.len(), 2);
        assert!(view.threads[0].resolved && view.threads[0].outdated && view.threads[0].line.is_none());
        assert_eq!(view.threads[1].line, Some(14));
        assert_eq!(view.threads[1].comments.len(), 2);
        assert_eq!(view.files.len(), 3);
        assert_eq!(view.files[1].previous_path.as_deref(), Some("src/old_cache.rs"));
        assert!(view.files[2].patch.is_none());
        assert_eq!(view.truncated, vec!["only the first 100 of 140 comments"]);
    }

    /// `cargo test --lib live_github -- --ignored --nocapture` reads a real
    /// public pull request through `gh`.
    #[test]
    #[ignore]
    fn live_github() {
        let view = super::super::fetch("https://github.com/cli/cli/pull/15365").unwrap();
        println!("{} files={} threads={} timeline={} checks={} commits={} truncated={:?}", view.title, view.files.len(), view.threads.len(), view.timeline.len(), view.checks.len(), view.commits.len(), view.truncated);
        assert!(!view.files.is_empty() && !view.threads.is_empty() && !view.checks.is_empty());
        if let Ok(out) = std::env::var("PULL_VIEW_DUMP") {
            std::fs::write(out, serde_json::to_string_pretty(&view).unwrap()).unwrap();
        }
    }

    /// Writes the fixture's view for the window's UI check
    /// (`scripts/fixtures/pull-view.json`).
    #[test]
    #[ignore]
    fn dump_fixture_view() {
        let view = parse("https://github.com/acme/web/pull/7", "acme/web", 7, &fixture("github-graphql.json"), &fixture("github-files.json")).unwrap();
        let out = format!("{}/../scripts/fixtures/pull-view.json", env!("CARGO_MANIFEST_DIR"));
        std::fs::write(out, serde_json::to_string_pretty(&view).unwrap() + "\n").unwrap();
    }

    #[test]
    fn says_why_there_is_no_pull_request() {
        let data = serde_json::json!({"data": {"repository": {"pullRequest": null}}, "errors": [{"message": "Could not resolve to a PullRequest with the number of 9."}]});
        let err = parse("u", "acme/web", 9, &data, &serde_json::json!([])).unwrap_err();
        assert!(err.contains("Could not resolve"), "{err}");
    }
}
