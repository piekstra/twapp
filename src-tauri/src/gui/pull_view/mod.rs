//! The whole of one pull request (or merge request) for the window's review
//! view: description, conversation, review threads, changed files with their
//! diffs, checks and commits. Each forge has an adapter that reads it with its
//! own CLI and fills the same shape, so the view never asks which forge it
//! shows.

mod github;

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
    /// `open`, `draft`, `merged` or `closed`.
    pub state: String,
    pub author: String,
    pub created_at: String,
    pub updated_at: String,
    pub base: String,
    pub head: String,
    pub labels: Vec<String>,
    /// `approved`, `changes_requested` or `review_required`; none when the
    /// forge reports no decision.
    pub review: Option<String>,
    /// `mergeable` or `conflicting`; none while the forge is still working it
    /// out, or once the pull request is closed.
    pub mergeable: Option<String>,
    pub additions: u64,
    pub deletions: u64,
    pub checks: Vec<Check>,
    pub commits: Vec<Commit>,
    /// How many commits there are; `commits` holds at most the last 100.
    pub commit_count: u64,
    pub files: Vec<FileChange>,
    /// How many files changed; `files` may hold fewer on a very large change.
    pub file_count: u64,
    /// Comments and reviews, oldest first.
    pub timeline: Vec<Event>,
    pub threads: Vec<Thread>,
    /// What the forge holds that the view leaves out, such as "only the first
    /// 100 comments", so the view can say so instead of looking complete.
    pub truncated: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Check {
    pub name: String,
    /// `success`, `failure`, `pending`, `skipped` or `neutral`.
    pub state: String,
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
pub struct FileChange {
    pub path: String,
    /// The path before a rename.
    pub previous_path: Option<String>,
    /// `added`, `removed`, `modified` or `renamed`.
    pub status: String,
    pub additions: u64,
    pub deletions: u64,
    /// The unified diff's hunks; none for a binary file or one the forge
    /// leaves out as too large.
    pub patch: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Comment { author: String, at: String, body: String, url: String },
    /// `state` is `approved`, `changes_requested`, `commented` or `dismissed`.
    Review { author: String, at: String, state: String, body: String, url: String },
}

/// A conversation on a line of the diff.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Thread {
    pub path: String,
    /// The line in the new file; none when it sits on a removed line or the
    /// code under it has changed since (`outdated`).
    pub line: Option<u64>,
    /// The line it was written on, in the diff it was written against.
    pub original_line: Option<u64>,
    pub resolved: bool,
    pub outdated: bool,
    /// The end of the diff it was written against, for showing the code an
    /// outdated thread is about.
    pub diff_hunk: String,
    pub comments: Vec<ThreadComment>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ThreadComment {
    pub author: String,
    pub at: String,
    pub body: String,
    pub url: String,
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

/// Read the whole pull request `url` names.
pub fn fetch(url: &str) -> Result<PullView, String> {
    match target(url).ok_or_else(|| format!("{} is not a pull request the window can show", url))? {
        Target::GitHub { owner, repo, number } => github::fetch(&owner, &repo, number),
    }
}
