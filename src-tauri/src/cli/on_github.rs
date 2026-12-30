//! Decisions a teammate answers by approving on GitHub under their own
//! login (`decision add --ask <person> --on-github <URL>`): an approving
//! review of a pull request at the commit it had when asked, or the approval
//! of a workflow run's deployments waiting on an environment's reviewers.
//!
//! The teammate needs no twapp: the card links to the page on GitHub, and
//! the window reads GitHub on the route's pass (`slack::Engine`), recording
//! the decision once a person it asks has approved, requested changes or
//! rejected there. Nothing is run under anyone else's identity, and a reply
//! in the card's thread still answers as any `--ask` decision's does.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What the teammate is asked to approve, pinned when the decision is added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OnGithub {
    /// An approving review of the pull request at `sha`, its head when
    /// asked: an approval of an older commit does not count, one of a newer
    /// commit asks for a new decision.
    Review { owner: String, repo: String, number: u64, sha: String },
    /// Approval of the run's deployments to every one of `environments`,
    /// those waiting when asked. `prior` holds the answers the run already
    /// listed then (`prior_of`): GitHub keeps one list for every attempt of
    /// a run, so those belong to an earlier attempt and count for nothing.
    Deployment {
        owner: String,
        repo: String,
        run: u64,
        environments: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        prior: Vec<String>,
    },
}

impl OnGithub {
    /// The page the teammate approves on.
    pub fn url(&self) -> String {
        match self {
            OnGithub::Review { owner, repo, number, .. } => format!("https://github.com/{owner}/{repo}/pull/{number}/files"),
            OnGithub::Deployment { owner, repo, run, .. } => format!("https://github.com/{owner}/{repo}/actions/runs/{run}"),
        }
    }

    /// The line the card carries, saying where to approve and what counts.
    pub fn card_line(&self) -> String {
        match self {
            OnGithub::Review { sha, .. } => format!(
                "Approve on GitHub under your own login: {} (the review counts at commit {}).",
                self.url(),
                &sha[..sha.len().min(12)]
            ),
            OnGithub::Deployment { environments, .. } => {
                format!("Approve the deployment to {} on GitHub under your own login: {}", environments.join(", "), self.url())
            }
        }
    }
}

/// What a URL names: a pull request or a workflow run, before it is pinned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Pull { owner: String, repo: String, number: u64 },
    Run { owner: String, repo: String, run: u64 },
}

pub fn parse_target(url: &str) -> Result<Target, String> {
    let bad = || format!("--on-github takes a pull request URL (https://github.com/<owner>/<repo>/pull/<n>) or a workflow run URL (.../actions/runs/<id>), not {url}");
    let rest = url.trim().strip_prefix("https://github.com/").ok_or_else(bad)?;
    let parts: Vec<&str> = rest.trim_end_matches('/').split('/').collect();
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    match parts.as_slice() {
        [owner, repo, "pull", n] if ok(owner) && ok(repo) => Ok(Target::Pull { owner: owner.to_string(), repo: repo.to_string(), number: n.parse().map_err(|_| bad())? }),
        [owner, repo, "actions", "runs", id] if ok(owner) && ok(repo) => Ok(Target::Run { owner: owner.to_string(), repo: repo.to_string(), run: id.parse().map_err(|_| bad())? }),
        _ => Err(bad()),
    }
}

/// One run approval as `prior` keeps it: who, what, and for which
/// environments.
fn approval_key(approval: &Value) -> String {
    let login = approval.pointer("/user/login").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
    let state = approval.get("state").and_then(Value::as_str).unwrap_or("");
    let mut envs: Vec<&str> = approval.get("environments").and_then(Value::as_array).into_iter().flatten().filter_map(|e| e.get("name").and_then(Value::as_str)).collect();
    envs.sort_unstable();
    format!("{login} {state} {}", envs.join(","))
}

/// The answers a run lists now, for `OnGithub::Deployment::prior`.
pub fn prior_of(listed: &Value) -> Vec<String> {
    listed.as_array().into_iter().flatten().map(approval_key).collect()
}

/// How a person it asks answered on GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// The GitHub login, as GitHub wrote it.
    pub login: String,
    pub approved: bool,
    /// The decision's answer.
    pub answer: String,
    /// Where it was given.
    pub link: String,
}

/// The first answer on GitHub by one of `logins`, from the pull request's
/// reviews or the run's approvals as GitHub lists them. A person's latest
/// review counts (comments do not), as GitHub counts it; an approval counts
/// only at the pinned commit, a change request at any.
pub fn verdict(on: &OnGithub, listed: &Value, logins: &[String]) -> Option<Verdict> {
    let asked = |login: &str| logins.iter().any(|l| l.eq_ignore_ascii_case(login));
    let items = listed.as_array()?;
    match on {
        OnGithub::Review { sha, .. } => {
            let mut latest: Vec<(&str, &Value)> = Vec::new();
            for review in items {
                let (Some(login), Some(state)) = (review.pointer("/user/login").and_then(Value::as_str), review.get("state").and_then(Value::as_str)) else { continue };
                if !asked(login) || state == "COMMENTED" || state == "PENDING" {
                    continue;
                }
                latest.retain(|(l, _)| !l.eq_ignore_ascii_case(login));
                latest.push((login, review));
            }
            latest.into_iter().find_map(|(login, review)| {
                let text = |k: &str| review.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
                let link = text("html_url");
                match review.get("state").and_then(Value::as_str)? {
                    "APPROVED" if text("commit_id") == *sha => Some(Verdict { login: login.into(), approved: true, answer: format!("Approved on GitHub at {}", &sha[..sha.len().min(12)]), link }),
                    "CHANGES_REQUESTED" => {
                        let body = text("body");
                        let answer = if body.is_empty() { "Requested changes on GitHub".to_string() } else { format!("Requested changes on GitHub: {body}") };
                        Some(Verdict { login: login.into(), approved: false, answer, link })
                    }
                    _ => None,
                }
            })
        }
        OnGithub::Deployment { environments, prior, .. } => {
            // As many answers of each kind as were listed when asked are
            // the earlier attempts', wherever GitHub lists them.
            let mut earlier = prior.clone();
            let new: Vec<&Value> = items
                .iter()
                .filter(|a| {
                    let key = approval_key(a);
                    match earlier.iter().position(|k| *k == key) {
                        Some(i) => {
                            earlier.swap_remove(i);
                            false
                        }
                        None => true,
                    }
                })
                .collect();
            new.into_iter().find_map(|approval| {
                let login = approval.pointer("/user/login").and_then(Value::as_str)?;
                if !asked(login) {
                    return None;
                }
                let covered: Vec<&str> = approval.get("environments")?.as_array()?.iter().filter_map(|e| e.get("name").and_then(Value::as_str)).collect();
                let comment = approval.get("comment").and_then(Value::as_str).unwrap_or("").trim().to_string();
                let link = on.url();
                match approval.get("state").and_then(Value::as_str)? {
                    "approved" if environments.iter().all(|e| covered.contains(&e.as_str())) => {
                        Some(Verdict { login: login.into(), approved: true, answer: format!("Approved the deployment to {} on GitHub", environments.join(", ")), link })
                    }
                    "rejected" if environments.iter().any(|e| covered.contains(&e.as_str())) => {
                        let answer = if comment.is_empty() { "Rejected the deployment on GitHub".to_string() } else { format!("Rejected the deployment on GitHub: {comment}") };
                        Some(Verdict { login: login.into(), approved: false, answer, link })
                    }
                    _ => None,
                }
            })
        }
    }
}

/// Who among the people asked can answer on GitHub: those whose `people:`
/// entry gives a GitHub login. Refused when none does, since nobody's
/// approval could then be seen; otherwise the names of the rest, who can
/// still answer in Slack.
pub fn without_login(route: &super::config::SlackRoute, asked: &[super::asks::Asked]) -> Result<Vec<String>, String> {
    if asked.is_empty() {
        return Err("--on-github needs --ask: it names what the teammates asked approve on GitHub".into());
    }
    let (with, without): (Vec<&super::asks::Asked>, Vec<&super::asks::Asked>) = asked.iter().partition(|a| route.person(&a.id).is_some_and(|p| p.github.is_some()));
    if with.is_empty() {
        return Err(format!(
            "none of the people asked has a GitHub login under route {}'s people: (`Name: {{ slack: <id>, github: <login> }}`), so no approval on GitHub could be told apart; only the user can add one, in slack_asks in config.yaml",
            route.name
        ));
    }
    Ok(without.into_iter().map(|a| a.name.clone()).collect())
}

/// Reading GitHub for these decisions. `Gh` asks `gh`; tests use a fake.
pub trait Reader {
    /// What to approve, pinned now: the pull request's head, or the
    /// environments the run waits on. Refused for a closed pull request or a
    /// run with nothing waiting.
    fn pin(&self, target: &Target) -> Result<OnGithub, String>;
    /// The reviews or approvals GitHub lists for it, as JSON.
    fn listed(&self, on: &OnGithub) -> Result<Value, String>;
}

pub struct Gh;

fn gh_json(args: &[&str]) -> Result<Value, String> {
    let out = crate::gui::shell_env::run_tool_sync(&crate::gui::shell_env::TOOL_GH, args)?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("gh {}: {}", args.join(" "), err.lines().next().unwrap_or("failed").chars().take(200).collect::<String>()));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("reading gh output: {e}"))
}

impl Reader for Gh {
    fn pin(&self, target: &Target) -> Result<OnGithub, String> {
        match target {
            Target::Pull { owner, repo, number } => {
                let pull = gh_json(&["api", &format!("repos/{owner}/{repo}/pulls/{number}")])?;
                if pull.get("state").and_then(Value::as_str) != Some("open") {
                    return Err(format!("{owner}/{repo}#{number} is not open"));
                }
                let sha = pull.pointer("/head/sha").and_then(Value::as_str).ok_or("the pull request has no head commit")?;
                Ok(OnGithub::Review { owner: owner.clone(), repo: repo.clone(), number: *number, sha: sha.to_string() })
            }
            Target::Run { owner, repo, run } => {
                let pending = gh_json(&["api", &format!("repos/{owner}/{repo}/actions/runs/{run}/pending_deployments")])?;
                let environments: Vec<String> = pending.as_array().into_iter().flatten().filter_map(|p| p.pointer("/environment/name").and_then(Value::as_str).map(String::from)).collect();
                if environments.is_empty() {
                    return Err(format!("run {run} of {owner}/{repo} waits on no environment's approval"));
                }
                let mut on = OnGithub::Deployment { owner: owner.clone(), repo: repo.clone(), run: *run, environments, prior: vec![] };
                let listed = self.listed(&on)?;
                if let OnGithub::Deployment { prior, .. } = &mut on {
                    *prior = prior_of(&listed);
                }
                Ok(on)
            }
        }
    }

    fn listed(&self, on: &OnGithub) -> Result<Value, String> {
        match on {
            OnGithub::Review { owner, repo, number, .. } => gh_json(&["api", "--paginate", "--slurp", &format!("repos/{owner}/{repo}/pulls/{number}/reviews?per_page=100")])
                .map(|pages| Value::Array(pages.as_array().into_iter().flatten().flat_map(|p| p.as_array().cloned().unwrap_or_default()).collect())),
            OnGithub::Deployment { owner, repo, run, .. } => gh_json(&["api", &format!("repos/{owner}/{repo}/actions/runs/{run}/approvals")]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let path = format!("{}/tests/fixtures/github/{name}", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn logins(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    const HEAD: &str = "ee06de38d233f28514301887117b9f04cf6233b4";

    fn review() -> OnGithub {
        OnGithub::Review { owner: "owner".into(), repo: "app".into(), number: 12, sha: HEAD.into() }
    }

    #[test]
    fn a_url_names_a_pull_request_or_a_run() {
        assert_eq!(parse_target("https://github.com/owner/app/pull/12"), Ok(Target::Pull { owner: "owner".into(), repo: "app".into(), number: 12 }));
        assert_eq!(parse_target("https://github.com/owner/app/actions/runs/49898843460/"), Ok(Target::Run { owner: "owner".into(), repo: "app".into(), run: 49898843460 }));
        assert!(parse_target("https://github.com/owner/app/pull/12/files").is_err());
        assert!(parse_target("owner/app#12").is_err());
        assert!(parse_target("https://github.com/owner/app/actions/runs/49898843460/job/1").is_err());
    }

    #[test]
    fn an_approval_counts_only_at_the_pinned_commit() {
        let reviews = fixture("pull-reviews.json");
        assert_eq!(verdict(&review(), &reviews, &logins(&["dana-gh"])), None, "dana approved an older commit");
        let v = verdict(&review(), &reviews, &logins(&["sam-gh"])).unwrap();
        assert!(v.approved, "sam's latest review, after a comment, approves the head; logins ignore case");
        assert_eq!(v.login, "Sam-GH");
        assert_eq!(v.answer, "Approved on GitHub at ee06de38d233");
        assert_eq!(v.link, "https://github.com/owner/app/pull/12#pullrequestreview-6531929936");
    }

    #[test]
    fn a_change_request_answers_no() {
        let v = verdict(&review(), &fixture("pull-reviews.json"), &logins(&["pat-gh", "nobody"])).unwrap();
        assert!(!v.approved);
        assert_eq!(v.answer, "Requested changes on GitHub: Please keep the old flag");
    }

    #[test]
    fn a_later_review_replaces_an_earlier_one() {
        let reviews = serde_json::json!([
            {"user": {"login": "pat-gh"}, "state": "CHANGES_REQUESTED", "commit_id": "old", "body": "no", "html_url": "u1"},
            {"user": {"login": "pat-gh"}, "state": "APPROVED", "commit_id": HEAD, "body": "", "html_url": "u2"}
        ]);
        let v = verdict(&review(), &reviews, &logins(&["pat-gh"])).unwrap();
        assert!(v.approved && v.link == "u2");
    }

    #[test]
    fn a_deployment_approval_covers_every_environment_asked() {
        let on = |envs: &[&str]| OnGithub::Deployment { owner: "owner".into(), repo: "app".into(), run: 49898843460, environments: logins(envs), prior: vec![] };
        let approvals = fixture("run-approvals.json");
        let v = verdict(&on(&["production"]), &approvals, &logins(&["dana-gh"])).unwrap();
        assert!(v.approved);
        assert_eq!(v.answer, "Approved the deployment to production on GitHub");
        assert_eq!(v.link, "https://github.com/owner/app/actions/runs/49898843460");
        assert_eq!(verdict(&on(&["production"]), &approvals, &logins(&["sam-gh"])), None, "a bot's comment naming someone is not their approval");
        assert_eq!(verdict(&on(&["production", "staging"]), &approvals, &logins(&["dana-gh"])), None, "staging still waits");
        let v = verdict(&on(&["production"]), &fixture("run-rejected.json"), &logins(&["sam-gh"])).unwrap();
        assert!(!v.approved);
        assert_eq!(v.answer, "Rejected the deployment on GitHub: Not before the freeze ends");
    }

    #[test]
    fn someone_asked_needs_a_github_login() {
        let route = crate::cli::config::parse_slack_routes(
            &serde_yaml::from_str("slack_asks:\n  routes:\n    - name: work\n      profile: p\n      channel: C1\n      owner: U0ME000001\n      people:\n        Dana: { slack: U0DANA0001, github: dana-gh }\n        Kim: U0KIM00001\n").unwrap(),
        )
        .remove(0);
        let a = |id: &str, name: &str| crate::cli::asks::Asked { id: id.into(), name: name.into() };
        assert_eq!(without_login(&route, &[a("U0DANA0001", "Dana"), a("U0KIM00001", "Kim")]), Ok(vec!["Kim".to_string()]));
        assert!(without_login(&route, &[a("U0KIM00001", "Kim")]).unwrap_err().contains("GitHub login"));
        assert!(without_login(&route, &[]).unwrap_err().contains("needs --ask"));
    }

    #[test]
    fn an_answer_listed_when_pinned_is_an_earlier_attempts() {
        let approvals = fixture("run-approvals.json");
        let pinned = OnGithub::Deployment { owner: "owner".into(), repo: "app".into(), run: 49898843460, environments: logins(&["production"]), prior: prior_of(&approvals) };
        assert_eq!(verdict(&pinned, &approvals, &logins(&["dana-gh"])), None, "dana approved an earlier attempt of the run");
        let mut again = approvals.as_array().unwrap().clone();
        again.push(serde_json::json!({"comment": "", "environments": [{"id": 996140977, "name": "production"}], "state": "approved", "user": {"login": "dana-gh", "type": "User"}}));
        let v = verdict(&pinned, &serde_json::Value::Array(again.clone()), &logins(&["dana-gh"])).unwrap();
        assert!(v.approved, "a further approval by dana is new, wherever GitHub lists it");
        again.reverse();
        assert!(verdict(&pinned, &serde_json::Value::Array(again), &logins(&["dana-gh"])).is_some_and(|v| v.approved));
    }

    #[test]
    fn the_card_says_where_to_approve() {
        assert_eq!(review().card_line(), "Approve on GitHub under your own login: https://github.com/owner/app/pull/12/files (the review counts at commit ee06de38d233).");
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Reads real reviews and approvals through `gh`:
    /// `cargo test --lib live_on_github -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_on_github_reads_real_approvals() {
        let target = parse_target("https://github.com/piekstra/twapp/pull/314").unwrap();
        match Gh.pin(&target) {
            Ok(pinned) => {
                println!("pinned: {pinned:?}");
                let listed = Gh.listed(&pinned).unwrap();
                println!("reviews: {}", listed.as_array().map_or(0, |a| a.len()));
                println!("verdict for piekstra-dev: {:?}", verdict(&pinned, &listed, &["piekstra-dev".to_string()]));
                println!("verdict for someone else: {:?}", verdict(&pinned, &listed, &["nobody-here".to_string()]));
            }
            Err(e) => println!("pin: {e}"),
        }
        let run = OnGithub::Deployment { owner: "cli".into(), repo: "cli".into(), run: 49898843460, environments: vec!["production".into()], prior: vec![] };
        let listed = Gh.listed(&run).unwrap();
        let reviewer = listed.as_array().unwrap().iter().filter_map(|a| a.pointer("/user/login").and_then(Value::as_str)).find(|l| !l.ends_with("[bot]")).unwrap().to_string();
        println!("deployment verdict for its human approver: {:?}", verdict(&run, &listed, &[reviewer]));
        println!("pin of a finished run: {:?}", Gh.pin(&Target::Run { owner: "cli".into(), repo: "cli".into(), run: 49898843460 }));
    }
}
