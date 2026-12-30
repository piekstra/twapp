//! What matters of one pull request (or merge request) for the window's
//! review view: what it is and where it stands, its description and the
//! pictures posted on it, where it is deployed, its conversation, checks and
//! commits. Files and diffs are left to the forge. Each forge has an adapter
//! that reads it with its own CLI and fills the same shape, so the view never
//! asks which forge it shows.

pub(crate) mod github;

use serde::Serialize;

/// One pull request as the review view shows it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PullView {
    pub url: String,
    /// The forge's name for it, such as `GitHub`, for "Open on GitHub".
    pub forge: String,
    /// `owner/repo`, or a GitLab project's full path.
    pub repo: String,
    pub number: u64,
    pub title: String,
    /// Markdown.
    pub body: String,
    pub state: PullState,
    pub author: String,
    pub created_at: String,
    pub updated_at: String,
    pub base: String,
    pub head: String,
    pub labels: Vec<String>,
    /// None when the forge reports no decision.
    pub review: Option<ReviewDecision>,
    /// Whether it has conflicts with its base; none while the forge is still
    /// working it out, or once it is merged or closed.
    pub conflicts: Option<bool>,
    pub additions: u64,
    pub deletions: u64,
    pub file_count: u64,
    /// The latest commit's checks.
    pub checks: Vec<Check>,
    pub commits: Vec<Commit>,
    /// How many commits there are; `commits` holds at most the last 100.
    pub commit_count: u64,
    /// Comments and reviews, oldest first.
    pub timeline: Vec<Event>,
    pub threads: Vec<Thread>,
    /// The pictures posted in the description, then in comments and reviews
    /// in time order: screenshots, diagrams and other generated images.
    /// Icons, badges and emoji are left out, and so is anything not hosted by
    /// the forge, since loading it would tell its host who looked.
    pub pictures: Vec<Picture>,
    /// Where the change runs: its own preview deployments, and, once merged,
    /// each environment in use with whether it has the change.
    pub deploys: Vec<Deploy>,
    /// What the forge holds that the view leaves out, such as "only the first
    /// 100 of 140 comments", so the view can say so instead of looking
    /// complete.
    pub truncated: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PullState {
    Open,
    Draft,
    Merged,
    Closed,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDecision {
    Approved,
    ChangesRequested,
    ReviewRequired,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    Approved,
    ChangesRequested,
    Commented,
    Dismissed,
}

/// How a check, or a deployment, went.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Success,
    Failure,
    Pending,
    /// A check that was skipped or neutral, or a deployment taken down or
    /// replaced.
    Inactive,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Check {
    pub name: String,
    pub state: Outcome,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Commit {
    pub sha: String,
    pub title: String,
    pub author: String,
    pub at: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Comment { author: String, at: String, body: String, url: String, from: Origin },
    Review { author: String, at: String, state: ReviewState, body: String, url: String, from: Origin },
}

impl Event {
    pub fn at(&self) -> &str {
        match self {
            Event::Comment { at, .. } | Event::Review { at, .. } => at,
        }
    }
}

/// Who wrote a comment or review, as far as it matters for reading it: the
/// view folds what automation wrote and what the forge hides.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Person,
    /// An app account on the forge, or a login `pull_view.automated_authors`
    /// in `config.yaml` names (a reviewer bot that signs in as a user).
    Automation,
    /// Hidden on the forge (marked outdated, resolved, off-topic or spam).
    Hidden,
}

/// A conversation on a line of the change.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Thread {
    pub path: String,
    /// The line in the new file; none when it sits on a removed line or the
    /// code under it has changed since (`outdated`).
    pub line: Option<u64>,
    /// The line it was written on, in the version it was written against.
    pub original_line: Option<u64>,
    pub resolved: bool,
    pub outdated: bool,
    /// The end of the diff it was written against: the code it is about.
    pub diff_hunk: String,
    pub comments: Vec<ThreadComment>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ThreadComment {
    pub author: String,
    pub from: Origin,
    pub at: String,
    pub body: String,
    pub url: String,
}

/// A picture posted on the pull request.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Picture {
    /// A URL the window can load without signing in to the forge (GitHub's
    /// signed URL for an uploaded image, good for a few minutes).
    pub src: String,
    /// Its alt text, which generated images use as their caption.
    pub alt: String,
    /// Who posted it; none for the description.
    pub author: Option<String>,
    pub at: String,
    /// The comment or review it is in; none for the description.
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Deploy {
    pub environment: String,
    /// The shown deployment's outcome: what runs there (the environment's
    /// active deployment, else the last that went out), or an attempt after
    /// it that is still going or failed.
    pub state: Outcome,
    /// When the shown deployment was made.
    pub at: String,
    /// Whether what runs there has the change; none when nothing went out or
    /// it could not be told.
    pub includes: Option<bool>,
    /// When what runs there went out, when that is not the shown deployment.
    pub deployed_at: Option<String>,
    /// A deployment of the pull request's own commit, rather than of an
    /// environment it is merged toward.
    pub preview: bool,
    /// The deployed site.
    pub url: Option<String>,
    /// The deployment's log.
    pub log_url: Option<String>,
}

/// The pictures in rendered HTML worth showing, as (src, alt): every `<img>`
/// whose source `hosted` accepts, less what is decoration (emoji, badges,
/// anything drawn 64 pixels or smaller), each once.
pub fn pictures_in(html: &str, hosted: impl Fn(&str) -> bool) -> Vec<(String, String)> {
    static IMG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?is)<img\b[^>]*>").unwrap());
    static ATTR: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r#"(?is)([a-z-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')"#).unwrap());
    let mut found: Vec<(String, String)> = Vec::new();
    for tag in IMG.find_iter(html) {
        let attr = |name: &str| {
            ATTR.captures_iter(tag.as_str())
                .find(|c| c[1].eq_ignore_ascii_case(name))
                .map(|c| unescape(c.get(2).or(c.get(3)).map(|m| m.as_str()).unwrap_or_default()))
        };
        let Some(src) = attr("src") else { continue };
        // A proxied image (GitHub's camo) names the original here.
        let original = attr("data-canonical-src").unwrap_or_else(|| src.clone());
        let small = |name: &str| attr(name).and_then(|v| v.trim_end_matches("px").parse::<u32>().ok()).is_some_and(|n| n <= 64);
        let decoration = attr("class").is_some_and(|c| c.split_whitespace().any(|c| c == "emoji"))
            || small("width")
            || small("height")
            || ["githubassets.com/", "shields.io/", "badge.svg", "/badge", "badgen.net/"].iter().any(|d| src.contains(d) || original.contains(d));
        if !decoration && src.starts_with("https://") && hosted(&src) && !found.iter().any(|(s, _)| *s == src) {
            found.push((src, attr("alt").unwrap_or_default()));
        }
    }
    found
}

fn unescape(s: &str) -> String {
    s.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">")
}

/// The forge and its pull request a URL names.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    GitHub { owner: String, repo: String, number: u64 },
}

/// Which pull request `url` names, if it is one the view can show.
pub fn target(url: &str) -> Option<Target> {
    let (owner, repo, number) = github::parse_url(url)?;
    Some(Target::GitHub { owner, repo, number })
}

/// Read the pull request `url` names.
pub fn fetch(url: &str) -> Result<PullView, String> {
    let automated = crate::cli::config::get_automated_authors();
    match target(url).ok_or_else(|| format!("{} is not a pull request the window can show", url))? {
        Target::GitHub { owner, repo, number } => github::fetch(&owner, &repo, number, &automated),
    }
}

#[cfg(test)]
mod tests {
    use super::pictures_in;

    #[test]
    fn keeps_posted_pictures_and_leaves_decoration_out() {
        let html = r#"<p><img src="https://private-user-images.githubusercontent.com/1/a.png?jwt=x&amp;y=1" alt="Change map: routes" style="max-width: 100%;"></p>
            <img class="emoji" src="https://github.githubassets.com/images/icons/emoji/unicode/1f6d1.png" alt=":stop:" width="20" height="20">
            <picture><img src="https://github.githubassets.com/static/images/icons/high-v2-light.png" alt="High severity" width="62" height="18"></picture>
            <a href="x"><img src="https://camo.githubusercontent.com/abc" data-canonical-src="https://img.shields.io/badge/build-passing-green" alt="build"></a>
            <img src='https://user-images.githubusercontent.com/2/b.gif' alt='Before and after'>
            <img src="https://private-user-images.githubusercontent.com/1/a.png?jwt=x&amp;y=1" alt="again">
            <img src="https://tracker.example.com/pixel.png" alt="elsewhere">
            <img src="data:image/png;base64,AAAA" alt="inline">"#;
        let found = pictures_in(html, |src| src.contains(".githubusercontent.com/"));
        assert_eq!(
            found,
            vec![
                ("https://private-user-images.githubusercontent.com/1/a.png?jwt=x&y=1".to_string(), "Change map: routes".to_string()),
                ("https://user-images.githubusercontent.com/2/b.gif".to_string(), "Before and after".to_string()),
            ]
        );
    }
}
