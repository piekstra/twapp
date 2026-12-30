//! Whom a decision asks, from what GitHub already records: the code owners
//! of the files a pull request changes, or an environment's required
//! reviewers (`decision add --ask codeowners:<PR URL>`, `--ask
//! environment:<owner/repo>:<name>`).
//!
//! GitHub names logins and teams; teams expand to their members, and each
//! login maps to a Slack id through the route's `people:` `github:` entries.
//! The result is stored on the decision as named people are, so the window
//! still checks it against `people:` on every pass. Logins nobody mapped are
//! reported, never guessed.

use super::asks::Asked;
use super::config::{is_github_login, SlackRoute};

/// Where `--ask` takes its people from, when it names no one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// The code owners of the files the pull request changes, and the
    /// reviewers already requested on it.
    Codeowners { owner: String, repo: String, number: u64 },
    /// The required reviewers of a deployment environment.
    Environment { owner: String, repo: String, name: String },
}

impl Source {
    pub fn label(&self) -> String {
        match self {
            Source::Codeowners { owner, repo, number } => format!("code owners of {owner}/{repo}#{number}"),
            Source::Environment { owner, repo, name } => format!("reviewers of {owner}/{repo} environment {name}"),
        }
    }
}

/// The source an `--ask` value names, or None for a person's name or id.
pub fn parse_source(given: &str) -> Option<Result<Source, String>> {
    let given = given.trim();
    if let Some(url) = given.strip_prefix("codeowners:") {
        return Some(crate::gui::pull_view::github::parse_url(url.trim()).map(|(owner, repo, number)| Source::Codeowners { owner, repo, number }).ok_or_else(|| {
            format!("codeowners: takes a pull request URL (https://github.com/<owner>/<repo>/pull/<n>), not {}", url.trim())
        }));
    }
    if let Some(rest) = given.strip_prefix("environment:") {
        let parsed = rest.trim().split_once(':').and_then(|(repo, name)| {
            let (owner, repo) = repo.split_once('/')?;
            let name = name.trim();
            (is_repo_part(owner) && is_repo_part(repo) && !name.is_empty()).then(|| Source::Environment { owner: owner.into(), repo: repo.into(), name: name.into() })
        });
        return Some(parsed.ok_or_else(|| format!("environment: takes <owner>/<repo>:<environment>, not {}", rest.trim())));
    }
    None
}

fn is_repo_part(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// A login or a team, as CODEOWNERS and environments name them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reviewer {
    User(String),
    /// `org/team-slug`.
    Team(String, String),
}

/// Why a read of GitHub failed: not found (or hidden, which GitHub answers
/// the same way), or anything else, which is not taken for an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GhError {
    NotFound,
    Other(String),
}

impl GhError {
    fn message(self, what: &str) -> String {
        match self {
            GhError::NotFound => format!("{what}: not found"),
            GhError::Other(e) => format!("{what}: {e}"),
        }
    }
}

/// What a source needs from GitHub. `GhGithub` asks `gh`; tests use a fake.
pub trait Github {
    /// The login `gh` is signed in as: the user, who is never asked.
    fn me(&self) -> Result<String, String>;
    /// The pull request's author, base branch, changed files and requested
    /// reviewers.
    fn pull(&self, owner: &str, repo: &str, number: u64) -> Result<Pull, String>;
    /// The CODEOWNERS file GitHub would use on that branch, if there is one.
    fn codeowners(&self, owner: &str, repo: &str, branch: &str) -> Result<Option<String>, String>;
    fn environment_reviewers(&self, owner: &str, repo: &str, name: &str) -> Result<Vec<Reviewer>, String>;
    fn team_members(&self, org: &str, slug: &str) -> Result<Vec<String>, GhError>;
}

#[derive(Debug, Clone, Default)]
pub struct Pull {
    pub author: String,
    pub base: String,
    pub files: Vec<String>,
    pub requested: Vec<Reviewer>,
}

/// One rule of a CODEOWNERS file.
#[derive(Debug)]
struct Rule {
    pattern: regex::Regex,
    owners: Vec<Reviewer>,
}

/// A CODEOWNERS file: for each path the owners of its last matching rule.
#[derive(Debug, Default)]
pub struct Codeowners {
    rules: Vec<Rule>,
}

impl Codeowners {
    /// Lines GitHub would not take (a bad pattern) are skipped, as GitHub
    /// skips them; owners that are emails cannot map to anyone and are left
    /// out.
    pub fn parse(text: &str) -> Codeowners {
        let mut rules = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut words = line.split_whitespace();
            let Some(pattern) = words.next().and_then(pattern_regex) else { continue };
            let owners = words
                .take_while(|w| !w.starts_with('#'))
                .filter_map(|w| {
                    // The file is the repository's, so any owner GitHub could
                    // not hold is left out before it reaches a request.
                    let w = w.strip_prefix('@')?;
                    match w.split_once('/') {
                        Some((org, team)) => (is_github_login(org) && is_team_slug(team)).then(|| Reviewer::Team(org.to_string(), team.to_string())),
                        None => is_github_login(w).then(|| Reviewer::User(w.to_string())),
                    }
                })
                .collect();
            rules.push(Rule { pattern, owners });
        }
        Codeowners { rules }
    }

    /// The owners of a path: its last matching rule's, which may be none.
    pub fn owners_of(&self, path: &str) -> &[Reviewer] {
        self.rules.iter().rev().find(|r| r.pattern.is_match(path)).map_or(&[], |r| &r.owners)
    }
}

fn is_team_slug(text: &str) -> bool {
    !text.is_empty() && text.len() <= 100 && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// A CODEOWNERS pattern as a regex over a repository path, with the
/// gitignore rules GitHub follows: a leading or inner `/` anchors it to the
/// root, otherwise it matches at any depth; `*` stays within a directory,
/// `**` crosses them; a match on a directory covers everything under it.
/// GitHub does not support `!`, `[` ranges or `\` escapes, so such patterns
/// are skipped.
fn pattern_regex(pattern: &str) -> Option<regex::Regex> {
    if pattern.starts_with('!') || pattern.contains('[') || pattern.contains('\\') {
        return None;
    }
    let dir_only = pattern.ends_with('/');
    let body = pattern.trim_end_matches('/');
    let anchored = body.contains('/');
    let body = body.trim_start_matches('/');
    if body.is_empty() {
        return None;
    }
    let mut re = String::from("^");
    if !anchored && !body.starts_with("**") {
        re.push_str("(?:.*/)?");
    }
    let chars: Vec<char> = body.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' if chars.get(i + 1) == Some(&'*') => {
                if chars.get(i + 2) == Some(&'/') {
                    re.push_str("(?:.*/)?");
                    i += 3;
                } else {
                    re.push_str(".*");
                    i += 2;
                }
            }
            '*' => {
                re.push_str("[^/]*");
                i += 1;
            }
            '?' => {
                re.push_str("[^/]");
                i += 1;
            }
            c => {
                re.push_str(&regex::escape(&c.to_string()));
                i += 1;
            }
        }
    }
    // A last segment of a lone `*` matches files in that directory only;
    // a pattern of `*` alone is the default for every path.
    let lone_star = body.ends_with("/*") && !body.ends_with("**");
    re.push_str(if dir_only {
        "/.*$"
    } else if lone_star {
        "$"
    } else {
        "(?:/.*)?$"
    });
    regex::Regex::new(&re).ok()
}

/// The people the sources name that the route lists, each once, and the
/// logins it does not map. Refused when nobody maps, so a decision is never
/// posted to no one.
pub fn resolve(route: &SlackRoute, sources: &[Source], named: &[Asked], github: &dyn Github) -> Result<(Vec<Asked>, Vec<String>), String> {
    let me = github.me()?;
    let mut logins: Vec<String> = Vec::new();
    // Sources that name nobody, and teams whose members the user cannot read
    // (GitHub answers 404 outside the org), reported with the logins nobody
    // maps.
    let mut unreadable: Vec<String> = Vec::new();
    let add = |login: String, logins: &mut Vec<String>| {
        if !login.eq_ignore_ascii_case(&me) && !logins.iter().any(|l| l.eq_ignore_ascii_case(&login)) {
            logins.push(login);
        }
    };
    for source in sources {
        let (reviewers, skip) = match source {
            Source::Codeowners { owner, repo, number } => {
                let pull = github.pull(owner, repo, *number)?;
                let file = github.codeowners(owner, repo, &pull.base)?;
                let codeowners = file.as_deref().map(Codeowners::parse).unwrap_or_default();
                let mut found: Vec<Reviewer> = Vec::new();
                for path in &pull.files {
                    for r in codeowners.owners_of(path) {
                        if !found.contains(r) {
                            found.push(r.clone());
                        }
                    }
                }
                for r in pull.requested {
                    if !found.contains(&r) {
                        found.push(r);
                    }
                }
                (found, Some(pull.author))
            }
            Source::Environment { owner, repo, name } => (github.environment_reviewers(owner, repo, name)?, None),
        };
        if reviewers.is_empty() {
            unreadable.push(format!("nobody GitHub names as the {}", source.label()));
            continue;
        }
        for r in reviewers {
            let members = match r {
                Reviewer::User(login) => vec![login],
                Reviewer::Team(org, slug) => match github.team_members(&org, &slug) {
                    Ok(members) => members,
                    // GitHub answers not found for a team outside the user's
                    // view.
                    Err(GhError::NotFound) => {
                        unreadable.push(format!("@{org}/{slug} (team members not readable)"));
                        continue;
                    }
                    Err(e) => return Err(e.message(&format!("reading the members of @{org}/{slug}"))),
                },
            };
            for login in members {
                if skip.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(&login)) {
                    continue;
                }
                add(login, &mut logins);
            }
        }
    }
    let mut asked: Vec<Asked> = named.to_vec();
    let mut unmapped = unreadable;
    for login in logins {
        match route.by_github(&login) {
            Some(p) if p.id != route.owner => {
                if !asked.iter().any(|a| a.id == p.id) {
                    asked.push(Asked { id: p.id.clone(), name: p.name.clone() });
                }
            }
            Some(_) => {}
            None => unmapped.push(login),
        }
    }
    if asked.is_empty() {
        let named = if unmapped.is_empty() { "nobody but you".to_string() } else { unmapped.join(", ") };
        return Err(format!(
            "Not asked: {named}; route {}'s people: maps nobody GitHub names (a person maps with `Name: {{ slack: <id>, github: <login> }}`); only the user can add someone, in slack_asks in config.yaml",
            route.name
        ));
    }
    Ok((asked, unmapped))
}

/// `Github` through `gh`.
pub struct GhGithub;

impl GhGithub {
    fn call(&self, args: &[&str]) -> Result<String, GhError> {
        let out = crate::gui::shell_env::run_tool_sync(&crate::gui::shell_env::TOOL_GH, args).map_err(GhError::Other)?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            // gh ends the message of a failed request with its status.
            if err.contains("(HTTP 404)") {
                return Err(GhError::NotFound);
            }
            return Err(GhError::Other(err.lines().next().unwrap_or("failed").chars().take(200).collect()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    }

    fn api(&self, path: &str, jq: &str) -> Result<String, String> {
        self.call(&["api", "--paginate", path, "--jq", jq]).map_err(|e| e.message(&format!("gh api {path}")))
    }

    fn lines(&self, path: &str, jq: &str) -> Result<Vec<String>, String> {
        Ok(self.api(path, jq)?.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
    }
}

/// A path segment or query value, percent-encoded: a branch or environment
/// name may hold `/`, `?`, `#` or spaces.
fn encode(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn reviewer_of(line: &str) -> Option<Reviewer> {
    let (kind, name) = line.split_once(' ')?;
    match kind {
        "User" => is_github_login(name).then(|| Reviewer::User(name.to_string())),
        "Team" => name.split_once('/').map(|(o, t)| Reviewer::Team(o.to_string(), t.to_string())),
        _ => None,
    }
}

impl Github for GhGithub {
    fn me(&self) -> Result<String, String> {
        Ok(self.api("user", ".login")?.trim().to_string())
    }

    fn pull(&self, owner: &str, repo: &str, number: u64) -> Result<Pull, String> {
        let base = format!("repos/{owner}/{repo}/pulls/{number}");
        let head = self.lines(&base, r#".user.login, .base.ref, (.requested_reviewers[] | "User \(.login)"), (.requested_teams[] | "Team \(.slug)")"#)?;
        let mut head = head.into_iter();
        let (author, branch) = (head.next().unwrap_or_default(), head.next().unwrap_or_default());
        let requested = head
            .filter_map(|l| match l.strip_prefix("Team ") {
                Some(slug) => Some(Reviewer::Team(owner.to_string(), slug.to_string())),
                None => reviewer_of(&l),
            })
            .collect();
        let files = self.lines(&format!("{base}/files?per_page=100"), ".[].filename")?;
        Ok(Pull { author, base: branch, files, requested })
    }

    fn codeowners(&self, owner: &str, repo: &str, branch: &str) -> Result<Option<String>, String> {
        // GitHub reads the first of these that exists.
        let branch = encode(branch);
        for path in [".github/CODEOWNERS", "CODEOWNERS", "docs/CODEOWNERS"] {
            match self.call(&["api", "-H", "Accept: application/vnd.github.raw", &format!("repos/{owner}/{repo}/contents/{path}?ref={branch}")]) {
                Ok(text) => return Ok(Some(text)),
                Err(GhError::NotFound) => continue,
                Err(e) => return Err(e.message(&format!("reading {path}"))),
            }
        }
        Ok(None)
    }

    fn environment_reviewers(&self, owner: &str, repo: &str, name: &str) -> Result<Vec<Reviewer>, String> {
        let name = encode(name);
        let lines = self.lines(
            &format!("repos/{owner}/{repo}/environments/{name}"),
            r#".protection_rules[]? | select(.type == "required_reviewers") | .reviewers[] | if .type == "Team" then "Team \(.reviewer.slug)" else "User \(.reviewer.login)" end"#,
        )?;
        Ok(lines
            .iter()
            .filter_map(|l| match l.strip_prefix("Team ") {
                Some(slug) => Some(Reviewer::Team(owner.to_string(), slug.to_string())),
                None => reviewer_of(l),
            })
            .collect())
    }

    fn team_members(&self, org: &str, slug: &str) -> Result<Vec<String>, GhError> {
        let out = self.call(&["api", "--paginate", &format!("orgs/{org}/teams/{slug}/members?per_page=100"), "--jq", ".[].login"])?;
        Ok(out.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn an_ask_names_a_source_or_a_person() {
        assert_eq!(
            parse_source("codeowners:https://github.com/owner/app/pull/12"),
            Some(Ok(Source::Codeowners { owner: "owner".into(), repo: "app".into(), number: 12 }))
        );
        assert_eq!(
            parse_source("environment:owner/app:production"),
            Some(Ok(Source::Environment { owner: "owner".into(), repo: "app".into(), name: "production".into() }))
        );
        assert!(matches!(parse_source("codeowners:owner/app#12"), Some(Err(_))), "only a full pull request URL");
        assert_eq!(
            parse_source("codeowners:https://github.com/owner/app/pull/12/files#diff-1"),
            Some(Ok(Source::Codeowners { owner: "owner".into(), repo: "app".into(), number: 12 })),
            "a link to a tab or an anchor of the pull request, as the review view takes it"
        );
        assert!(matches!(parse_source("environment:owner/app"), Some(Err(_))), "the environment is required");
        assert_eq!(parse_source("Dana"), None);
        assert_eq!(parse_source("U0DANA0001"), None);
    }

    #[test]
    fn the_last_matching_rule_owns_a_path() {
        let file = "\
# comment
*                   @org/everyone
*.rs                @rusty
/docs/              @writer docs@example.com
src/cli/            @cli-owner @org/cli
**/tests/**         @tester
apps/*/config.json  @config
/src/cli/legacy.rs
README.md           @readme # trailing comment
!negated            @nobody
";
        let c = Codeowners::parse(file);
        let users = |p: &str| c.owners_of(p).to_vec();
        let u = |l: &str| Reviewer::User(l.into());
        assert_eq!(users("index.html"), vec![Reviewer::Team("org".into(), "everyone".into())]);
        assert_eq!(users("src/main.rs"), vec![u("rusty")], "*.rs matches at any depth");
        assert_eq!(users("docs/guide/a.md"), vec![u("writer")], "an email owner maps to nobody");
        assert_eq!(users("other/docs/a.md"), vec![Reviewer::Team("org".into(), "everyone".into())], "a leading / anchors");
        assert_eq!(users("src/cli/mod.rs"), vec![u("cli-owner"), Reviewer::Team("org".into(), "cli".into())], "an inner / anchors, later rules win");
        assert_eq!(users("x/src/cli/mod.rs"), vec![u("rusty")]);
        assert_eq!(users("a/tests/b/c.txt"), vec![u("tester")]);
        assert_eq!(users("apps/web/config.json"), vec![u("config")]);
        assert_eq!(users("apps/web/nested/config.json"), vec![Reviewer::Team("org".into(), "everyone".into())], "* stays in one directory");
        assert!(users("src/cli/legacy.rs").is_empty(), "a rule without owners leaves the path unowned");
        assert_eq!(users("pkg/README.md"), vec![u("readme")]);
    }

    #[test]
    fn a_trailing_star_stays_in_its_directory() {
        let c = Codeowners::parse("/docs/build-app/ @builder\ndocs/* @docs\n");
        let u = |l: &str| vec![Reviewer::User(l.into())];
        assert_eq!(c.owners_of("docs/getting-started.md"), u("docs"));
        assert_eq!(c.owners_of("docs/build-app/troubleshooting.md"), u("builder"), "docs/* does not take nested files from their owners");
        let all = Codeowners::parse("* @everyone\n");
        assert_eq!(all.owners_of("a/b/c.txt"), u("everyone"), "a lone * is the default for every path");
    }

    #[test]
    fn owners_github_could_not_hold_are_left_out() {
        let c = Codeowners::parse("* @good @x/../../user @bad?query @org/team#x @-dash @org/ok_team-1\n");
        assert_eq!(c.owners_of("a"), vec![Reviewer::User("good".into()), Reviewer::Team("org".into(), "ok_team-1".into())]);
    }

    struct Fake {
        pull: Pull,
        codeowners: Option<String>,
        environment: Vec<Reviewer>,
        teams: HashMap<String, Vec<String>>,
    }

    impl Github for Fake {
        fn me(&self) -> Result<String, String> {
            Ok("Me-Login".into())
        }
        fn pull(&self, _: &str, _: &str, _: u64) -> Result<Pull, String> {
            Ok(self.pull.clone())
        }
        fn codeowners(&self, _: &str, _: &str, branch: &str) -> Result<Option<String>, String> {
            assert_eq!(branch, "main", "read on the pull request's base");
            Ok(self.codeowners.clone())
        }
        fn environment_reviewers(&self, _: &str, _: &str, _: &str) -> Result<Vec<Reviewer>, String> {
            Ok(self.environment.clone())
        }
        fn team_members(&self, org: &str, slug: &str) -> Result<Vec<String>, GhError> {
            if slug == "broken" {
                return Err(GhError::Other("API rate limit exceeded".into()));
            }
            self.teams.get(&format!("{org}/{slug}")).cloned().ok_or(GhError::NotFound)
        }
    }

    fn route() -> SlackRoute {
        crate::cli::config::parse_slack_routes(&serde_yaml::from_str(
            "slack_asks:\n  routes:\n    - name: work\n      profile: p\n      channel: C1\n      owner: U0ME000001\n      people:\n        Me: { slack: U0ME000001, github: me-login }\n        Dana: { slack: U0DANA0001, github: dana }\n        Sam: { slack: U0SAM00001, github: sam }\n        Kim: U0KIM00001\n",
        ).unwrap())
        .remove(0)
    }

    fn fake() -> Fake {
        Fake {
            pull: Pull {
                author: "sam".into(),
                base: "main".into(),
                files: vec!["src/a.rs".into(), "docs/b.md".into()],
                requested: vec![Reviewer::User("lee".into())],
            },
            codeowners: Some("*.rs @org/core\n/docs/ @dana\n".into()),
            environment: vec![Reviewer::User("dana".into()), Reviewer::Team("owner".into(), "ops".into())],
            teams: HashMap::from([("org/core".into(), vec!["sam".into(), "me-login".into(), "dana".into(), "pat".into()]), ("owner/ops".into(), vec!["sam".into()])]),
        }
    }

    fn names(asked: &[Asked]) -> Vec<&str> {
        asked.iter().map(|a| a.name.as_str()).collect()
    }

    #[test]
    fn code_owners_map_to_people_without_the_author_or_the_user() {
        let source = Source::Codeowners { owner: "owner".into(), repo: "app".into(), number: 12 };
        let (asked, unmapped) = resolve(&route(), &[source], &[], &fake()).unwrap();
        assert_eq!(names(&asked), vec!["Dana"], "sam wrote it and the user is not asked; dana once though named twice");
        assert_eq!(unmapped, vec!["pat", "lee"], "team members and requested reviewers nobody mapped are reported");
    }

    #[test]
    fn environment_reviewers_expand_teams() {
        let source = Source::Environment { owner: "owner".into(), repo: "app".into(), name: "production".into() };
        let (asked, unmapped) = resolve(&route(), &[source], &[], &fake()).unwrap();
        assert_eq!(names(&asked), vec!["Dana", "Sam"]);
        assert!(unmapped.is_empty());
    }

    #[test]
    fn a_team_that_cannot_be_read_is_reported_not_fatal() {
        let mut f = fake();
        f.environment = vec![Reviewer::User("dana".into()), Reviewer::Team("other".into(), "secret".into())];
        let source = Source::Environment { owner: "owner".into(), repo: "app".into(), name: "production".into() };
        let (asked, unmapped) = resolve(&route(), &[source], &[], &f).unwrap();
        assert_eq!(names(&asked), vec!["Dana"]);
        assert_eq!(unmapped, vec!["@other/secret (team members not readable)"]);
    }

    #[test]
    fn a_named_person_is_enough_when_github_maps_nobody() {
        let mut f = fake();
        f.environment = vec![Reviewer::User("pat".into())];
        let source = Source::Environment { owner: "owner".into(), repo: "app".into(), name: "production".into() };
        let named = vec![Asked { id: "U0KIM00001".into(), name: "Kim".into() }];
        let (asked, unmapped) = resolve(&route(), &[source], &named, &f).unwrap();
        assert_eq!(names(&asked), vec!["Kim"]);
        assert_eq!(unmapped, vec!["pat"]);
        f.environment = vec![];
        let source = Source::Environment { owner: "owner".into(), repo: "app".into(), name: "production".into() };
        let (asked, unmapped) = resolve(&route(), &[source], &named, &f).unwrap();
        assert_eq!(names(&asked), vec!["Kim"], "a source naming nobody does not stop the person named");
        assert_eq!(unmapped, vec!["nobody GitHub names as the reviewers of owner/app environment production"]);
    }

    #[test]
    fn only_a_team_github_hides_is_unreadable() {
        let mut f = fake();
        f.environment = vec![Reviewer::Team("owner".into(), "broken".into())];
        let source = Source::Environment { owner: "owner".into(), repo: "app".into(), name: "production".into() };
        let err = resolve(&route(), &[source], &[], &f).unwrap_err();
        assert!(err.contains("rate limit"), "an error other than not found is not taken for a hidden team: {err}");
    }

    #[test]
    fn nobody_mapped_is_refused() {
        let mut f = fake();
        f.environment = vec![Reviewer::User("pat".into())];
        let source = Source::Environment { owner: "owner".into(), repo: "app".into(), name: "production".into() };
        let err = resolve(&route(), std::slice::from_ref(&source), &[], &f).unwrap_err();
        assert!(err.contains("pat") && err.contains("github: <login>"), "{err}");
        f.environment = vec![];
        let err = resolve(&route(), &[source], &[], &f).unwrap_err();
        assert!(err.contains("nobody GitHub names as the reviewers"), "{err}");
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Reads a public repository through `gh`: `cargo test --lib live_gh -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_gh_reads_a_public_repository() {
        let gh = GhGithub;
        println!("me: {:?}", gh.me());
        let pull = gh.pull("cli", "cli", 15471).unwrap();
        println!("pull: author {} base {} files {} requested {:?}", pull.author, pull.base, pull.files.len(), pull.requested);
        let file = gh.codeowners("cli", "cli", &pull.base).unwrap().expect("cli/cli has CODEOWNERS");
        let c = Codeowners::parse(&file);
        for f in pull.files.iter().take(5) {
            println!("{f}: {:?}", c.owners_of(f));
        }
        println!("production reviewers: {:?}", gh.environment_reviewers("cli", "cli", "production"));
        println!("team members: {:?}", gh.team_members("cli", "code-reviewers").map(|m| m.len()));
        println!("missing environment: {:?}", gh.environment_reviewers("cli", "cli", "no such env"));
    }
}
