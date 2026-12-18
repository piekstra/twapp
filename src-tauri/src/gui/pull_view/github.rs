//! GitHub's side of the review view: one GraphQL query for the pull request,
//! its conversation, review threads, checks, commits and preview deployments,
//! and, once it is merged, one for its repository's environments, both
//! through `gh api`.

use serde_json::Value;

use super::{pictures_in, Check, Commit, Deploy, Event, Origin, Outcome, Picture, PullState, PullView, ReviewDecision, ReviewState, Thread, ThreadComment};
use crate::gui::shell_env::{run_tool_sync, TOOL_GH};

const QUERY: &str = include_str!("github.graphql");
/// The most of each list the query asks for; more is reported as truncated.
const PAGE: u64 = 100;
const THREAD_PAGE: u64 = 50;

/// Whether `name` can be a GitHub owner or repository name. Must match
/// `pullUrl` in `hub/pullLinks.ts`.
fn is_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// `(owner, repo, number)` from `https://github.com/<owner>/<repo>/pull/<n>`,
/// with or without a tab, anchor or query after it.
pub fn parse_url(url: &str) -> Option<(String, String, u64)> {
    let rest = url.trim().strip_prefix("https://github.com/")?;
    let (path, _) = rest.split_once(['#', '?']).unwrap_or((rest, ""));
    let mut parts = path.split('/');
    let owner = parts.next().filter(|s| is_name(s))?;
    let repo = parts.next().filter(|s| is_name(s))?;
    if parts.next()? != "pull" {
        return None;
    }
    let number = parts.next()?;
    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((owner.to_string(), repo.to_string(), number.parse().ok()?))
}

fn gh(args: &[&str]) -> Result<Value, String> {
    let out = run_tool_sync(&TOOL_GH, args)?;
    if !out.status.success() {
        // GraphQL errors on some fields (a token that cannot read deployments)
        // fail the command but still answer the rest; `parse` names them.
        if let Some(v) = serde_json::from_slice::<Value>(&out.stdout).ok().filter(|v| v.pointer("/data").is_some_and(|d| !d.is_null())) {
            return Ok(v);
        }
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err.lines().next().unwrap_or("gh failed").chars().take(300).collect());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("reading gh output: {e}"))
}

/// The GraphQL query with its owner and repository as strings (`-f`: `-F`
/// would read a value starting with `@` as a file).
fn graphql(query: &str, owner: &str, repo: &str, number: Option<u64>) -> Result<Value, String> {
    let query = format!("query={query}");
    let owner = format!("owner={owner}");
    let name = format!("name={repo}");
    let number = number.map(|n| format!("number={n}"));
    let mut args = vec!["api", "graphql", "-f", &query, "-f", &owner, "-f", &name];
    if let Some(number) = &number {
        args.extend(["-F", number]);
    }
    gh(&args)
}

pub fn fetch(owner: &str, repo: &str, number: u64, automated: &[String]) -> Result<PullView, String> {
    let data = graphql(QUERY, owner, repo, Some(number))?;
    let url = format!("https://github.com/{owner}/{repo}/pull/{number}");
    let mut view = parse(&url, &format!("{owner}/{repo}"), number, &data, automated)?;
    let jobs = job_environments(&environment_candidates(&data), |id| recorded_for_a_job(owner, repo, id));
    view.deploys.retain(|d| !jobs.contains(&d.environment));
    // Deployments add to the view; a failure to read them leaves the rest.
    match environment_deploys(owner, repo, &data, &jobs) {
        Ok(deploys) => view.deploys.extend(deploys),
        Err(e) => view.truncated.push(format!("no environments, since GitHub did not answer ({e})")),
    }
    Ok(view)
}

/// The environments that may be an Actions job's rather than a place a
/// change runs, with their latest deployment's id: none of their deployments
/// names a URL, and some ran from a branch other than the default one (a
/// build or publish step runs for every pull request; a deploy job that names
/// no URL runs from the default branch or a tag). Only the environments the
/// view could show are considered: the pull request's own and the ones
/// deployed most recently.
fn environment_candidates(data: &Value) -> Vec<(String, u64)> {
    let default = s(data, "/data/repository/defaultBranchRef/name");
    let own = nodes(data, "/data/repository/pullRequest/lastCommit/nodes/0/commit/deployments/nodes");
    let recent = nodes(data, "/data/repository/recentDeployments/nodes");
    let mut names: Vec<String> = Vec::new();
    for d in own.iter().rev() {
        let name = s(d, "/environment");
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    // Enough of the environments `environment_deploys` draws from to fill
    // its list once jobs are left out.
    for name in lasting_environments(data).into_iter().take(2 * ENVIRONMENTS) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
        .into_iter()
        .filter_map(|name| {
            let of: Vec<&Value> = own.iter().chain(recent).filter(|d| s(d, "/environment") == name).collect();
            let has_url = of.iter().any(|d| !s(d, "/latestStatus/environmentUrl").is_empty());
            // A ref GitHub no longer has is most often a merged pull
            // request's deleted branch.
            let from_branch = of.iter().any(|d| match d.get("ref").filter(|r| !r.is_null()) {
                Some(r) => s(r, "/prefix") == "refs/heads/" && s(r, "/name") != default,
                None => true,
            });
            let latest = of.iter().map(|d| n(d, "/databaseId")).max().unwrap_or_default();
            (!has_url && from_branch && latest > 0).then_some((name, latest))
        })
        .collect()
}

/// Of the candidates, the environments that are an Actions job's. GitHub
/// records a deployment for every job that names an environment, and
/// workflows name one just to reach its secrets or a cloud role (a build's
/// registry login, a publish step); GitHub Actions recorded such a
/// deployment, where a deploy tool records its own. One call per candidate,
/// side by side.
fn job_environments(candidates: &[(String, u64)], recorded_for_a_job: impl Fn(u64) -> bool + Sync) -> std::collections::HashSet<String> {
    std::thread::scope(|scope| {
        let calls: Vec<_> = candidates.iter().map(|(name, id)| (name, scope.spawn(|| recorded_for_a_job(*id)))).collect();
        calls.into_iter().filter_map(|(name, call)| matches!(call.join(), Ok(true)).then(|| name.clone())).collect()
    })
}

/// Whether GitHub Actions recorded deployment `id` for a job's `environment`.
/// When GitHub does not answer (a token without deployment access, a rate
/// limit), the environment counts as a place and keeps showing.
fn recorded_for_a_job(owner: &str, repo: &str, id: u64) -> bool {
    run_tool_sync(&TOOL_GH, &["api", &format!("repos/{owner}/{repo}/deployments/{id}"), "--jq", ".performed_via_github_app.slug // \"\""])
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "github-actions")
}

/// The environments a merged change moves through, most recently deployed
/// first, from the repository's latest deployments: the ones in use. Previews
/// are told apart by name, which every common host (Vercel, Netlify, GitHub's
/// own preview environments) puts "preview" in; GitHub Pages and the Copilot
/// agent's environment deploy nothing a change moves through.
fn lasting_environments(data: &Value) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for d in nodes(data, "/data/repository/recentDeployments/nodes").iter().rev() {
        let name = s(d, "/environment");
        if !name.is_empty() && !name.to_lowercase().contains("preview") && name != "github-pages" && name != "copilot" && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

const DEPLOYMENT_FIELDS: &str = "environment state createdAt commitOid latestStatus { state environmentUrl logUrl }";
/// Environments whose latest deployment is older than this before the pull
/// request opened are no longer in use, and left out.
const STALE_DAYS: i64 = 30;
/// The most environments shown, the most recently deployed.
const ENVIRONMENTS: usize = 8;

/// Each lasting environment's latest deployments, once the pull request is
/// merged, with whether the latest good one includes the merge commit.
fn environment_deploys(owner: &str, repo: &str, data: &Value, jobs: &std::collections::HashSet<String>) -> Result<Vec<Deploy>, String> {
    let pr = data.pointer("/data/repository/pullRequest").cloned().unwrap_or_default();
    let merge = s(&pr, "/mergeCommit/oid");
    let environments: Vec<String> = lasting_environments(data).into_iter().filter(|e| !jobs.contains(e)).take(ENVIRONMENTS).collect();
    if merge.is_empty() || environments.is_empty() {
        return Ok(Vec::new());
    }
    let fields: String = environments
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let name = serde_json::to_string(e).unwrap_or_default();
            format!("e{i}: deployments(environments: [{name}], last: 10, orderBy: {{field: CREATED_AT, direction: ASC}}) {{ nodes {{ {DEPLOYMENT_FIELDS} }} }}\n")
        })
        .collect();
    let query = format!("query($owner: String!, $name: String!) {{ repository(owner: $owner, name: $name) {{ {fields} }} }}");
    let answer = graphql(&query, owner, repo, None)?;
    let lists: Vec<Vec<Value>> = (0..environments.len()).map(|i| nodes(&answer, &format!("/data/repository/e{i}/nodes")).to_vec()).collect();
    // Each environment's compare is its own call; they run side by side.
    let shas: Vec<String> = lists.iter().filter_map(|l| current(l)).map(|d| s(d, "/commitOid")).collect();
    let answers: std::collections::HashMap<String, Option<bool>> = std::thread::scope(|scope| {
        let calls: Vec<_> = shas.iter().map(|sha| (sha.clone(), scope.spawn(|| contains(owner, repo, &merge, sha)))).collect();
        calls.into_iter().map(|(sha, call)| (sha, call.join().ok().flatten())).collect()
    });
    Ok(lasting(&pr, &lists, |sha| answers.get(sha).copied().flatten()))
}

/// Whether commit `sha` has `merge` in its history, from GitHub's compare.
fn contains(owner: &str, repo: &str, merge: &str, sha: &str) -> Option<bool> {
    let out = run_tool_sync(&TOOL_GH, &["api", &format!("repos/{owner}/{repo}/compare/{merge}...{sha}"), "--jq", ".status"]).ok()?;
    match String::from_utf8_lossy(&out.stdout).trim() {
        "identical" | "ahead" => Some(true),
        "behind" | "diverged" => Some(false),
        _ => None,
    }
}

fn deployment_state(d: &Value) -> Outcome {
    match s(d, "/state").as_str() {
        "ACTIVE" | "SUCCESS" => Outcome::Success,
        "FAILURE" | "ERROR" => Outcome::Failure,
        "PENDING" | "QUEUED" | "IN_PROGRESS" | "WAITING" => Outcome::Pending,
        _ => Outcome::Inactive,
    }
}

/// What runs in an environment, from its deployments (oldest first): the
/// active one (GitHub keeps one per environment, not always the newest, since
/// a deploy tool can record its run after the deployment it made), else the
/// last that went out.
fn current(list: &[Value]) -> Option<&Value> {
    list.iter().rev().find(|d| s(d, "/state") == "ACTIVE").or_else(|| list.iter().rev().find(|d| went_out(d)))
}

/// Whether a deployment went out: active now, or active until a later one
/// replaced it.
fn went_out(d: &Value) -> bool {
    matches!(s(d, "/state").as_str(), "ACTIVE" | "SUCCESS" | "INACTIVE")
}

fn link(d: &Value, field: &str) -> Option<String> {
    Some(s(d, &format!("/latestStatus/{field}"))).filter(|u| u.starts_with("https://"))
}

/// The pull request's own deployments: its last commit's, newest per
/// environment.
fn previews(pr: &Value) -> Vec<Deploy> {
    let mut out: Vec<Deploy> = Vec::new();
    for d in nodes(pr, "/lastCommit/nodes/0/commit/deployments/nodes").iter().rev() {
        let environment = s(d, "/environment");
        if out.iter().any(|o| o.environment == environment) {
            continue;
        }
        let state = deployment_state(d);
        out.push(Deploy {
            environment,
            state,
            at: s(d, "/createdAt"),
            includes: (state == Outcome::Success).then_some(true),
            deployed_at: None,
            preview: true,
            url: link(d, "environmentUrl"),
            log_url: link(d, "logUrl"),
        });
    }
    out
}

/// One entry per environment from its deployments (oldest first), leaving out
/// environments unused since well before the pull request opened. A
/// deployment made before the merge cannot include it, so only later ones are
/// compared.
fn lasting(pr: &Value, lists: &[Vec<Value>], mut contains: impl FnMut(&str) -> Option<bool>) -> Vec<Deploy> {
    let opened = chrono::DateTime::parse_from_rfc3339(&s(pr, "/createdAt")).ok();
    let merged = s(pr, "/mergedAt");
    let mut out = Vec::new();
    for list in lists {
        let Some(latest) = list.last() else { continue };
        let at = s(latest, "/createdAt");
        let stale = match (opened, chrono::DateTime::parse_from_rfc3339(&at).ok()) {
            (Some(o), Some(a)) => a < o - chrono::Duration::days(STALE_DAYS),
            _ => false,
        };
        if stale {
            continue;
        }
        let good = current(list);
        // Shown: an attempt after it that is still going or failed, else it.
        let shown = match good {
            Some(g) if went_out(latest) || s(latest, "/createdAt") <= s(g, "/createdAt") => g,
            _ => latest,
        };
        let at = s(shown, "/createdAt");
        let includes = good.and_then(|g| if s(g, "/createdAt") < merged { Some(false) } else { contains(&s(g, "/commitOid")) });
        out.push(Deploy {
            environment: s(latest, "/environment"),
            state: deployment_state(shown),
            includes,
            deployed_at: good.map(|g| s(g, "/createdAt")).filter(|g| *g != at),
            at,
            preview: false,
            url: good.and_then(|g| link(g, "environmentUrl")).or_else(|| link(latest, "environmentUrl")),
            log_url: link(shown, "logUrl"),
        });
    }
    // Newest first.
    out.sort_by(|a, b| b.at.cmp(&a.at));
    out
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

/// Whether a person, automation or nobody visible wrote a comment or review.
/// GitHub marks an app's account as a `Bot`; a reviewer that signs in as a
/// user is only known by its login.
fn origin(v: &Value, automated: &[String]) -> Origin {
    if v.get("isMinimized").and_then(Value::as_bool) == Some(true) {
        Origin::Hidden
    } else if s(v, "/author/__typename") == "Bot" || automated.iter().any(|a| a.eq_ignore_ascii_case(&login(v))) {
        Origin::Automation
    } else {
        Origin::Person
    }
}

/// Pictures GitHub hosts: uploads and its image proxy. Anything else would
/// load from its author's server.
fn hosted(src: &str) -> bool {
    // The host ends where a browser ends it; one with a user part is not GitHub's.
    let Some(rest) = src.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    !host.contains('@') && host.to_ascii_lowercase().ends_with(".githubusercontent.com")
}

/// Build the view from the GraphQL answer.
pub fn parse(url: &str, repo: &str, number: u64, data: &Value, automated: &[String]) -> Result<PullView, String> {
    let pr = data.pointer("/data/repository/pullRequest").filter(|v| !v.is_null()).ok_or_else(|| {
        let msg = s(data, "/errors/0/message");
        if msg.is_empty() { "GitHub returned no pull request".to_string() } else { msg }
    })?;
    let state = match s(pr, "/state").as_str() {
        "MERGED" => PullState::Merged,
        "CLOSED" => PullState::Closed,
        _ if pr.get("isDraft").and_then(Value::as_bool) == Some(true) => PullState::Draft,
        _ => PullState::Open,
    };
    let live = matches!(state, PullState::Open | PullState::Draft);
    let mut truncated: Vec<String> = nodes(data, "/errors")
        .iter()
        .map(|e| format!("nothing GitHub refused to send ({})", s(e, "/message").chars().take(200).collect::<String>()))
        .collect();
    let mut over = |what: &str, total: u64, page: u64| {
        if total > page {
            truncated.push(format!("only the first {page} of {total} {what}"));
        }
    };
    over("comments", n(pr, "/comments/totalCount"), PAGE);
    over("reviews", n(pr, "/reviews/totalCount"), PAGE);
    over("review threads", n(pr, "/reviewThreads/totalCount"), PAGE);
    let last = pr.pointer("/lastCommit/nodes/0/commit").cloned().unwrap_or_default();
    over("checks", n(&last, "/statusCheckRollup/contexts/totalCount"), PAGE);
    let long_threads = nodes(pr, "/reviewThreads/nodes").iter().filter(|t| n(t, "/comments/totalCount") > THREAD_PAGE).count();
    if long_threads > 0 {
        truncated.push(format!("only the first {THREAD_PAGE} comments of {long_threads} long thread{}", if long_threads == 1 { "" } else { "s" }));
    }
    let commit_count = n(pr, "/commits/totalCount");
    if commit_count > PAGE {
        truncated.push(format!("only the last {PAGE} of {commit_count} commits"));
    }

    let commits = nodes(pr, "/commits/nodes")
        .iter()
        .map(|c| Commit {
            sha: s(c, "/commit/oid"),
            title: s(c, "/commit/messageHeadline"),
            author: Some(s(c, "/commit/author/user/login")).filter(|l| !l.is_empty()).unwrap_or_else(|| s(c, "/commit/author/name")),
            at: s(c, "/commit/committedDate"),
        })
        .collect();
    let checks = nodes(&last, "/statusCheckRollup/contexts/nodes").iter().map(check).collect();

    let mut timeline: Vec<Event> = nodes(pr, "/comments/nodes")
        .iter()
        .map(|c| Event::Comment { author: login(c), at: s(c, "/createdAt"), body: s(c, "/body"), url: s(c, "/url"), from: origin(c, automated) })
        .collect();
    // A review with no text only carries its threads' comments, which the
    // threads show; an approval or a request for changes says something alone.
    // The viewer's own review still being written is theirs alone.
    timeline.extend(nodes(pr, "/reviews/nodes").iter().filter_map(|r| {
        let state = match s(r, "/state").as_str() {
            "APPROVED" => ReviewState::Approved,
            "CHANGES_REQUESTED" => ReviewState::ChangesRequested,
            "DISMISSED" => ReviewState::Dismissed,
            "COMMENTED" => ReviewState::Commented,
            _ => return None,
        };
        let body = s(r, "/body");
        if body.trim().is_empty() && state == ReviewState::Commented {
            return None;
        }
        Some(Event::Review { author: login(r), at: s(r, "/submittedAt"), state, body, url: s(r, "/url"), from: origin(r, automated) })
    }));
    timeline.sort_by(|a, b| a.at().cmp(b.at()));

    let mut pictures: Vec<Picture> = pictures_in(&s(pr, "/bodyHTML"), hosted)
        .into_iter()
        .map(|(src, alt)| Picture { src, alt, author: None, at: s(pr, "/createdAt"), url: None })
        .collect();
    let mut posted: Vec<Picture> = nodes(pr, "/comments/nodes")
        .iter()
        .map(|c| (c, "/createdAt"))
        .chain(nodes(pr, "/reviews/nodes").iter().filter(|r| s(r, "/state") != "PENDING").map(|r| (r, "/submittedAt")))
        .flat_map(|(c, at)| {
            pictures_in(&s(c, "/bodyHTML"), hosted).into_iter().map(move |(src, alt)| Picture { src, alt, author: Some(login(c)), at: s(c, at), url: Some(s(c, "/url")) })
        })
        .collect();
    posted.sort_by(|a, b| a.at.cmp(&b.at));
    for p in posted {
        if !pictures.iter().any(|q| q.src == p.src) {
            pictures.push(p);
        }
    }

    let threads = nodes(pr, "/reviewThreads/nodes")
        .iter()
        .map(|t| {
            let comments = nodes(t, "/comments/nodes");
            // On a removed line GitHub's `line` is the old file's.
            let on_new = s(t, "/diffSide") != "LEFT";
            Thread {
                path: s(t, "/path"),
                line: t.get("line").and_then(Value::as_u64).filter(|_| on_new),
                original_line: t.get("originalLine").and_then(Value::as_u64),
                resolved: t.get("isResolved").and_then(Value::as_bool).unwrap_or(false),
                outdated: t.get("isOutdated").and_then(Value::as_bool).unwrap_or(false),
                diff_hunk: comments.first().map(|c| s(c, "/diffHunk")).unwrap_or_default(),
                comments: comments.iter().map(|c| ThreadComment { author: login(c), from: origin(c, automated), at: s(c, "/createdAt"), body: s(c, "/body"), url: s(c, "/url") }).collect(),
            }
        })
        .collect();

    Ok(PullView {
        url: url.to_string(),
        forge: "GitHub".into(),
        repo: repo.to_string(),
        number,
        title: s(pr, "/title"),
        body: s(pr, "/body"),
        state,
        author: login(pr),
        created_at: s(pr, "/createdAt"),
        updated_at: s(pr, "/updatedAt"),
        base: s(pr, "/baseRefName"),
        head: s(pr, "/headRefName"),
        labels: nodes(pr, "/labels/nodes").iter().map(|l| s(l, "/name")).collect(),
        review: match s(pr, "/reviewDecision").as_str() {
            "APPROVED" => Some(ReviewDecision::Approved),
            "CHANGES_REQUESTED" => Some(ReviewDecision::ChangesRequested),
            "REVIEW_REQUIRED" => Some(ReviewDecision::ReviewRequired),
            _ => None,
        },
        conflicts: match s(pr, "/mergeable").as_str() {
            "MERGEABLE" if live => Some(false),
            "CONFLICTING" if live => Some(true),
            _ => None,
        },
        additions: n(pr, "/additions"),
        deletions: n(pr, "/deletions"),
        file_count: n(pr, "/changedFiles"),
        checks,
        commits,
        commit_count,
        timeline,
        threads,
        pictures,
        deploys: previews(pr),
        truncated,
    })
}

fn check(c: &Value) -> Check {
    if c.get("__typename").and_then(Value::as_str) == Some("StatusContext") {
        let state = match s(c, "/state").as_str() {
            "SUCCESS" => Outcome::Success,
            "FAILURE" | "ERROR" => Outcome::Failure,
            _ => Outcome::Pending,
        };
        return Check { name: s(c, "/context"), state, url: c.get("targetUrl").and_then(Value::as_str).map(str::to_string) };
    }
    let state = if s(c, "/status") != "COMPLETED" {
        Outcome::Pending
    } else {
        match s(c, "/conclusion").as_str() {
            "SUCCESS" => Outcome::Success,
            "SKIPPED" | "NEUTRAL" => Outcome::Inactive,
            _ => Outcome::Failure,
        }
    };
    Check { name: s(c, "/name"), state, url: c.get("detailsUrl").and_then(Value::as_str).map(str::to_string) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let path = format!("{}/tests/fixtures/pull_view/{}", env!("CARGO_MANIFEST_DIR"), name);
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    fn fixture_view() -> PullView {
        parse("https://github.com/acme/web/pull/7", "acme/web", 7, &fixture("github-graphql.json"), &["Review-Robot".to_string()]).unwrap()
    }

    #[test]
    fn names_the_pull_request_in_a_url() {
        assert_eq!(parse_url("https://github.com/acme/web/pull/12"), Some(("acme".into(), "web".into(), 12)));
        assert_eq!(parse_url("https://github.com/acme/web.js/pull/12/files#diff-1"), Some(("acme".into(), "web.js".into(), 12)));
        assert_eq!(parse_url("https://github.com/acme/web/pull/12#issuecomment-4"), Some(("acme".into(), "web".into(), 12)));
        assert_eq!(parse_url("https://github.com/acme/web/issues/12"), None);
        assert_eq!(parse_url("https://github.com/acme/web/pull/12abc"), None);
        assert_eq!(parse_url("https://github.com/@secrets/web/pull/1"), None);
        assert_eq!(parse_url("https://github.com/../web/pull/1"), None);
        assert_eq!(parse_url("https://gitlab.com/acme/web/pull/12"), None);
    }

    #[test]
    fn reads_a_pull_request_with_its_conversation_checks_pictures_and_previews() {
        let view = fixture_view();
        assert_eq!(view.title, "Cache rendered pages");
        assert_eq!(view.state, PullState::Open);
        assert_eq!(view.review, Some(ReviewDecision::ChangesRequested));
        assert_eq!(view.conflicts, Some(false));
        assert_eq!(view.labels, vec!["performance"]);
        assert_eq!(view.file_count, 3);
        assert_eq!(
            view.checks.iter().map(|c| (c.name.as_str(), c.state)).collect::<Vec<_>>(),
            vec![("test", Outcome::Failure), ("lint", Outcome::Success), ("label", Outcome::Inactive), ("deploy/preview", Outcome::Pending)]
        );
        assert_eq!(view.commits.len(), 2);
        assert_eq!(view.commits[1].author, "Sam Example");
        // Oldest first; the review with no text is left to its thread, and the
        // viewer's pending review is left out.
        let kinds: Vec<String> = view
            .timeline
            .iter()
            .map(|e| match e {
                Event::Comment { from, .. } => format!("comment {from:?}"),
                Event::Review { state, from, .. } => format!("{state:?} {from:?}"),
            })
            .collect();
        // An app's account, a login named as automated (in any case) and a
        // comment the forge hides are told apart from people.
        assert_eq!(kinds, vec!["comment Automation", "comment Hidden", "comment Person", "Commented Automation", "ChangesRequested Person"]);
        assert_eq!(view.threads[2].comments[0].from, Origin::Automation);
        assert_eq!(view.threads[1].comments[1].from, Origin::Person);
        assert_eq!(view.threads.len(), 3);
        assert!(view.threads[0].resolved && view.threads[0].outdated && view.threads[0].line.is_none());
        assert_eq!(view.threads[1].line, Some(14));
        assert_eq!(view.threads[1].comments.len(), 2);
        // On a removed line: no line in the new file.
        assert_eq!((view.threads[2].line, view.threads[2].original_line), (None, Some(12)));
        assert_eq!(view.truncated, vec!["only the first 100 of 140 comments", "only the first 50 comments of 1 long thread"]);
        // The description's picture first, then the review's; the badge and emoji are left out.
        assert_eq!(view.pictures.iter().map(|p| (p.alt.as_str(), p.author.as_deref())).collect::<Vec<_>>(), vec![("Change map: who sees what", None), ("Hit rate over an hour", Some("riley-example"))]);
        assert_eq!(view.pictures[0].src, "https://private-user-images.githubusercontent.com/1/map.png?jwt=a&x=1");
        // The newest deployment per preview environment.
        assert_eq!(
            view.deploys.iter().map(|d| (d.environment.as_str(), d.state, d.includes, d.url.as_deref())).collect::<Vec<_>>(),
            vec![("Storybook", Outcome::Failure, None, None), ("Preview – web", Outcome::Success, Some(true), Some("https://web-7.example.com"))]
        );
        assert_eq!(lasting_environments(&fixture("github-graphql.json")), vec!["production", "staging"]);
    }

    /// The window's UI check renders `scripts/fixtures/pull-view.json`; this
    /// keeps it what the parser makes of the GitHub fixture, so the two cannot
    /// drift. `UPDATE_FIXTURES=1` writes it again.
    #[test]
    fn the_ui_fixture_is_the_parsers_output() {
        let path = format!("{}/../scripts/fixtures/pull-view.json", env!("CARGO_MANIFEST_DIR"));
        let made = serde_json::to_string_pretty(&fixture_view()).unwrap() + "\n";
        if std::env::var("UPDATE_FIXTURES").is_ok() {
            std::fs::write(&path, &made).unwrap();
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), made, "run with UPDATE_FIXTURES=1 to write it again");
    }

    #[test]
    fn tells_whether_each_environment_has_the_merged_change() {
        let pr = serde_json::json!({"createdAt": "2030-03-01T00:00:00Z", "mergedAt": "2030-03-02T00:00:00Z"});
        let d = |env: &str, state: &str, at: &str, sha: &str| serde_json::json!({"environment": env, "state": state, "createdAt": at, "commitOid": sha, "latestStatus": {"environmentUrl": format!("https://{sha}.example.com"), "logUrl": null}});
        let lists = vec![
            // Deployed after the merge, from a commit that has it.
            vec![d("production", "INACTIVE", "2030-03-01T12:00:00Z", "old"), d("production", "ACTIVE", "2030-03-03T00:00:00Z", "has")],
            // Its latest attempt failed; the good one before it predates the merge.
            vec![d("staging", "ACTIVE", "2030-03-01T18:00:00Z", "before"), d("staging", "FAILURE", "2030-03-04T00:00:00Z", "broken")],
            // Deployed after the merge, but GitHub could not compare.
            vec![d("qa", "ACTIVE", "2030-03-02T06:00:00Z", "unknown")],
            // Unused since long before the pull request.
            vec![d("legacy", "ACTIVE", "2029-06-01T00:00:00Z", "ancient")],
            // The active deployment is older than a later record of the same run.
            vec![d("prd", "ACTIVE", "2030-03-03T01:00:00Z", "has"), d("prd", "INACTIVE", "2030-03-03T02:00:00Z", "replaced")],
        ];
        let mut asked = Vec::new();
        let deploys = lasting(&pr, &lists, |sha| {
            asked.push(sha.to_string());
            (sha == "has").then_some(true)
        });
        assert_eq!(asked, vec!["has", "unknown", "has"], "a deployment from before the merge is not compared");
        assert_eq!(
            deploys.iter().map(|d| (d.environment.as_str(), d.state, d.includes, d.deployed_at.as_deref(), d.url.as_deref())).collect::<Vec<_>>(),
            vec![
                ("staging", Outcome::Failure, Some(false), Some("2030-03-01T18:00:00Z"), Some("https://before.example.com")),
                ("prd", Outcome::Success, Some(true), None, Some("https://has.example.com")),
                ("production", Outcome::Success, Some(true), None, Some("https://has.example.com")),
                ("qa", Outcome::Success, None, None, Some("https://unknown.example.com")),
            ]
        );
    }

    #[test]
    fn leaves_out_environments_a_job_names_for_its_secrets() {
        let d = |env: &str, id: u64, r: &str, url: &str| {
            let prefix = if r.starts_with(char::is_numeric) { "refs/tags/" } else { "refs/heads/" };
            serde_json::json!({"environment": env, "databaseId": id, "ref": {"name": r, "prefix": prefix}, "latestStatus": {"environmentUrl": url}})
        };
        let data = serde_json::json!({"data": {"repository": {
            "defaultBranchRef": {"name": "main"},
            "recentDeployments": {"nodes": [
                // A build job's credentials, run for pull request branches.
                d("base-pull", 1, "feature-a", ""),
                // Deployed by a tool, from version tags.
                d("prod", 2, "1.0.3", ""),
                // A deploy job with no URL, from the default branch.
                d("staging", 3, "main", ""),
                // Once given a URL, a place even when another run had none.
                d("docs", 4, "feature-b", "https://docs.example.com"),
                d("docs", 5, "feature-c", ""),
                d("base-pull", 6, "feature-c", ""),
                // Every run's branch since deleted.
                serde_json::json!({"environment": "image-push", "databaseId": 8, "ref": null, "latestStatus": {"environmentUrl": ""}}),
            ]},
            "pullRequest": {"lastCommit": {"nodes": [{"commit": {"deployments": {"nodes": [
                d("publish", 7, "feature-c", ""),
            ]}}}]}},
        }}});
        let candidates = environment_candidates(&data);
        assert_eq!(candidates, vec![("publish".to_string(), 7), ("image-push".to_string(), 8), ("base-pull".to_string(), 6)]);
        // GitHub Actions recorded 6 and 8; a deploy tool recorded 7 from a branch.
        let mut jobs: Vec<_> = job_environments(&candidates, |id| id == 6 || id == 8).into_iter().collect();
        jobs.sort();
        assert_eq!(jobs, vec!["base-pull", "image-push"]);
    }

    /// `cargo test --lib live_github -- --ignored --nocapture` reads a real
    /// pull request through `gh` (`PULL_VIEW_URL`, a public one by default);
    /// `PULL_VIEW_DUMP=<file>` writes the view as JSON.
    #[test]
    #[ignore]
    fn live_github() {
        let url = std::env::var("PULL_VIEW_URL").unwrap_or_else(|_| "https://github.com/cli/cli/pull/15365".into());
        let started = std::time::Instant::now();
        let view = super::super::fetch(&url).unwrap();
        println!(
            "{} in {:?}: files={} threads={} timeline={} checks={} commits={} pictures={} deploys={:#?} truncated={:?}",
            view.title,
            started.elapsed(),
            view.file_count,
            view.threads.len(),
            view.timeline.len(),
            view.checks.len(),
            view.commits.len(),
            view.pictures.len(),
            view.deploys,
            view.truncated
        );
        if let Ok(out) = std::env::var("PULL_VIEW_DUMP") {
            std::fs::write(out, serde_json::to_string_pretty(&view).unwrap()).unwrap();
        }
        assert!(!view.title.is_empty());
    }

    #[test]
    fn says_why_there_is_no_pull_request() {
        let data = serde_json::json!({"data": {"repository": {"pullRequest": null}}, "errors": [{"message": "Could not resolve to a PullRequest with the number of 9."}]});
        let err = parse("u", "acme/web", 9, &data, &[]).unwrap_err();
        assert!(err.contains("Could not resolve"), "{err}");
    }

    #[test]
    fn shows_the_rest_when_github_refuses_part_of_it() {
        let mut data = fixture("github-graphql.json");
        data["errors"] = serde_json::json!([{"message": "Resource not accessible by integration"}]);
        let view = parse("u", "acme/web", 7, &data, &[]).unwrap();
        assert!(view.truncated[0].contains("Resource not accessible"), "{:?}", view.truncated);
    }

    #[test]
    fn takes_pictures_only_from_github_hosts() {
        assert!(hosted("https://private-user-images.githubusercontent.com/1/a.png?jwt=x"));
        for src in [
            "https://tracker.example?x.githubusercontent.com/p.png",
            "https://tracker.example#x.githubusercontent.com/p.png",
            "https://tracker.example\\x.githubusercontent.com/p.png",
            "https://me@x.githubusercontent.com/p.png",
            "http://x.githubusercontent.com/p.png",
        ] {
            assert!(!hosted(src), "{src}");
        }
    }
}
