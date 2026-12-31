use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::config::GlobalConfig;
use crate::gui::shell_env::{run_tool_sync, TOOL_GH, TOOL_JTK};
use crate::gui::truncate_str;

#[derive(Debug, Serialize, Deserialize)]
pub struct TicketInfo {
    pub source: String,
    pub key: String,
    pub title: String,
    pub r#type: String,
    pub status: String,
    pub priority: Option<String>,
    pub points: Option<String>,
    pub sprint: Option<String>,
    pub epic: Option<String>,
    pub assignee: Option<String>,
    pub description: Option<String>,
    pub url: Option<String>,
    /// `auto` when twapp linked the ticket from the session's summaries;
    /// otherwise the user or an agent linked it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_by: Option<String>,
}

impl TicketInfo {
    pub fn linked_automatically(&self) -> bool {
        self.linked_by.as_deref() == Some("auto")
    }
}

pub const TICKET_FILE: &str = ".twapp-ticket.json";

pub fn read_linked(dir: &std::path::Path) -> Option<TicketInfo> {
    serde_json::from_str(&std::fs::read_to_string(dir.join(TICKET_FILE)).ok()?).ok()
}

/// Link `ticket` to the session in `dir`: its ticket file, and the key on the
/// session file so the rail and search show it.
pub fn write_linked(dir: &std::path::Path, ticket: &TicketInfo) -> Result<(), String> {
    let json = serde_json::to_string_pretty(ticket).map_err(|e| e.to_string())?;
    let previous = read_linked(dir);
    super::fsutil::write_atomic(&dir.join(TICKET_FILE), json)
        .map_err(|e| format!("Failed to write ticket file: {}", e))?;
    super::ticket_history::record_linked(dir, ticket, previous.as_ref());
    if let Ok(mut data) = super::session::read_session(dir) {
        data.ticket_key = Some(ticket.key.clone());
        let _ = super::session::write_session(dir, &data);
    }
    Ok(())
}

/// Fields requested from `jtk issues get`. Description stays last because
/// `--fulltext` lets it span lines, so everything after its label belongs to it.
const JTK_FIELDS: &str =
    "Summary,Status,Issue Type,Priority,Assignee,Parent,Sprint,Story Points,Description";

const DESCRIPTION_LIMIT: usize = 2000;

static JIRA_BASE_URL: Mutex<Option<String>> = Mutex::new(None);

/// A ticket reference as typed by the user, classified the same way for the
/// CLI and the GUI.
#[derive(Debug, PartialEq, Eq)]
pub enum TicketRef {
    Jira(String),
    GitHub(String),
}

/// `#` (or `force_github`) means a GitHub issue; a bare number is prefixed
/// with the configured Jira project; anything else is a Jira key as typed.
pub fn classify_ticket_ref(
    input: &str,
    jira_project: Option<&str>,
    force_github: bool,
) -> TicketRef {
    let input = input.trim();
    if let Some(reference) = ref_from_url(input) {
        return reference;
    }
    if force_github || input.contains('#') {
        return TicketRef::GitHub(input.to_string());
    }
    match jira_project {
        Some(project) if !input.is_empty() && input.chars().all(|c| c.is_ascii_digit()) => {
            TicketRef::Jira(format!("{}-{}", project, input))
        }
        _ => TicketRef::Jira(input.to_string()),
    }
}

/// What a pasted link names, from one reading of it: the host (lowercase)
/// and the ticket, with whether a GitHub one is an issue or a pull request.
struct Link {
    host: String,
    ticket: TicketRef,
    github_issue: bool,
}

fn parse_link(input: &str) -> Option<Link> {
    let rest = input.strip_prefix("https://").or_else(|| input.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let path = path.split('#').next().unwrap_or(path);
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if host == "github.com" || host == "www.github.com" {
        return match segments.as_slice() {
            [owner, repo, kind @ ("issues" | "pull"), number, ..] if number.chars().all(|c| c.is_ascii_digit()) => Some(Link {
                ticket: TicketRef::GitHub(format!("{}/{}#{}", owner, repo, number)),
                github_issue: *kind == "issues",
                host,
            }),
            _ => None,
        };
    }
    let is_key = |s: &str| {
        s.split_once('-').is_some_and(|(project, number)| {
            !project.is_empty()
                && project.chars().all(|c| c.is_ascii_alphanumeric())
                && !number.is_empty()
                && number.chars().all(|c| c.is_ascii_digit())
        })
    };
    let browsed = segments
        .windows(2)
        .find(|w| w[0] == "browse" && is_key(w[1]))
        .map(|w| w[1].to_string());
    let selected = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, v)| *k == "selectedIssue" && is_key(v))
        .map(|(_, v)| v.to_string());
    browsed.or(selected).map(|key| Link { host, ticket: TicketRef::Jira(key.to_ascii_uppercase()), github_issue: false })
}

/// A ticket reference in a pasted link: a Jira issue page (`/browse/KEY`, or
/// a board or search URL with `selectedIssue=KEY`) or a GitHub issue or pull
/// request (`github.com/owner/repo/issues/N`).
fn ref_from_url(input: &str) -> Option<TicketRef> {
    parse_link(input).map(|l| l.ticket)
}

/// The ticket a link names when the window can show it in place of the
/// browser: a GitHub issue (a pull request has its own view), or an issue on
/// the Jira site jtk reads (`jira_base`'s host), never another site's issue
/// with the same key. `jira_base` is called only for a Jira link.
pub fn preview_ref(url: &str, jira_base: impl FnOnce() -> Option<String>) -> Option<TicketRef> {
    let link = parse_link(url.trim())?;
    match link.ticket {
        TicketRef::GitHub(_) => link.github_issue.then_some(link.ticket),
        TicketRef::Jira(_) => {
            let base = jira_base()?;
            let base = parse_host(&base)?;
            (link.host == base).then_some(link.ticket)
        }
    }
}

fn parse_host(url: &str) -> Option<String> {
    let rest = url.trim().strip_prefix("https://").or_else(|| url.trim().strip_prefix("http://"))?;
    Some(rest.split(['/', '?', '#']).next().unwrap_or(rest).to_ascii_lowercase())
}

/// Fetch the ticket `url` names for the window's preview; `None` when the
/// window cannot show it (`preview_ref`). The Jira site is looked up only
/// for a Jira link.
pub fn fetch_preview(url: &str) -> Result<Option<TicketInfo>, String> {
    match preview_ref(url, jira_base_url) {
        None => Ok(None),
        Some(TicketRef::GitHub(id)) => fetch_github_issue(&id, None).map(Some),
        Some(TicketRef::Jira(key)) => fetch_jira_ticket(&key).map(Some),
    }
}

/// Fetch any ticket reference, reading the Jira project and GitHub repo
/// defaults from the global config.
pub fn fetch_ticket(input: &str, force_github: bool) -> Result<TicketInfo, String> {
    let config = GlobalConfig::load().ok();
    let jira_project = config.as_ref().and_then(|c| c.jira_project.as_deref());
    match classify_ticket_ref(input, jira_project, force_github) {
        TicketRef::GitHub(identifier) => fetch_github_issue(
            &identifier,
            config.as_ref().and_then(|c| c.github_repo.as_deref()),
        ),
        TicketRef::Jira(key) => fetch_jira_ticket(&key),
    }
}

/// Re-fetch a previously linked ticket from the source it was linked from.
pub fn refresh_ticket_info(old: &TicketInfo) -> Result<TicketInfo, String> {
    let fetched = match old.source.as_str() {
        "github" => {
            let config = GlobalConfig::load().ok();
            fetch_github_issue(&old.key, config.as_ref().and_then(|c| c.github_repo.as_deref()))
        }
        _ => fetch_jira_ticket(&old.key),
    };
    fetched.map(|ticket| TicketInfo { linked_by: old.linked_by.clone(), ..ticket })
}

/// Fetch a Jira ticket using jtk CLI and return normalized ticket info.
pub fn fetch_jira_ticket(ticket_key: &str) -> Result<TicketInfo, String> {
    let output = run_tool_sync(
        &TOOL_JTK,
        &[
            "issues",
            "get",
            ticket_key,
            "--no-color",
            "--fulltext",
            "--fields",
            JTK_FIELDS,
        ],
    )?;

    if !output.status.success() {
        return Err(format!(
            "Error fetching Jira ticket: {}",
            jtk_error(&String::from_utf8_lossy(&output.stderr))
        ));
    }

    let ticket = parse_jtk_issue(
        &String::from_utf8_lossy(&output.stdout),
        ticket_key,
        jira_base_url().as_deref(),
    );
    if ticket.title.is_empty() && ticket.status.is_empty() {
        return Err(format!(
            "Error parsing Jira response for {}: no Summary or Status in jtk output",
            ticket_key
        ));
    }
    Ok(ticket)
}

/// Turn a jtk failure into a message. An unknown flag means the installed jtk
/// does not speak the text output twapp reads.
pub fn jtk_error(stderr: &str) -> String {
    let stderr = stderr.trim();
    if stderr.contains("unknown flag") || stderr.contains("unknown shorthand flag") {
        format!(
            "incompatible jtk version (twapp needs jtk 1.3+ text output): {}",
            stderr
        )
    } else {
        stderr.to_string()
    }
}

fn field_value(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value == "-" {
        None
    } else {
        Some(value.to_string())
    }
}

/// Parse the `Label: value` block printed by `jtk issues get --fields`.
pub fn parse_jtk_issue(stdout: &str, key_hint: &str, base_url: Option<&str>) -> TicketInfo {
    let mut key = None;
    let mut title = None;
    let mut status = None;
    let mut issue_type = None;
    let mut priority = None;
    let mut assignee = None;
    let mut parent = None;
    let mut sprint = None;
    let mut points = None;
    let mut description: Option<String> = None;

    for line in stdout.lines() {
        if let Some(text) = description.as_mut() {
            text.push('\n');
            text.push_str(line);
            continue;
        }
        let Some((label, value)) = line.split_once(':') else {
            continue;
        };
        match label.trim() {
            "Key" => key = field_value(value),
            "Summary" => title = field_value(value),
            "Status" => status = field_value(value),
            "Type" => issue_type = field_value(value),
            "Priority" => priority = field_value(value),
            "Assignee" => assignee = field_value(value),
            "Parent" => parent = field_value(value),
            "Sprint" => sprint = field_value(value),
            "Points" => points = field_value(value),
            "Description" => description = Some(value.trim_start().to_string()),
            _ => {}
        }
    }

    let key = key.unwrap_or_else(|| key_hint.to_string());
    let epic = parent.map(|p| {
        match p.split_once(" \u{2014} ").or_else(|| p.split_once(" - ")) {
            Some((parent_key, summary)) => format!("{}: {}", parent_key.trim(), summary.trim()),
            None => p,
        }
    });
    let url = base_url
        .map(|base| base.trim_end_matches('/'))
        .filter(|base| !base.is_empty())
        .map(|base| format!("{}/browse/{}", base, key));

    TicketInfo {
        source: "jira".to_string(),
        key,
        title: title.unwrap_or_default(),
        r#type: issue_type.unwrap_or_default(),
        status: status.unwrap_or_default(),
        priority,
        points,
        sprint,
        epic,
        assignee,
        description: description
            .and_then(|d| field_value(&d))
            .map(|d| truncate_str(&d, DESCRIPTION_LIMIT)),
        url,
        linked_by: None,
    }
}

/// Read the site URL from the `url` row of `jtk config show`.
pub fn parse_jtk_config_url(stdout: &str) -> Option<String> {
    stdout.lines().find_map(|line| {
        let mut cells = line.split('|').map(str::trim);
        if cells.next()? != "url" {
            return None;
        }
        cells
            .next()
            .filter(|url| url.starts_with("http"))
            .map(|url| url.trim_end_matches('/').to_string())
    })
}

/// The Jira site used to build browse links: `jira_base_url` from the global
/// config, otherwise the site jtk is configured for.
pub fn jira_base_url() -> Option<String> {
    if let Some(url) = GlobalConfig::load().ok().and_then(|c| c.jira_base_url) {
        return Some(url.trim_end_matches('/').to_string());
    }
    if let Some(url) = JIRA_BASE_URL.lock().clone() {
        return Some(url);
    }
    let output = run_tool_sync(&TOOL_JTK, &["config", "show", "--no-color"]).ok()?;
    if !output.status.success() {
        return None;
    }
    let url = parse_jtk_config_url(&String::from_utf8_lossy(&output.stdout))?;
    *JIRA_BASE_URL.lock() = Some(url.clone());
    Some(url)
}

/// A Jira site whose bare issue keys can be linked: its address and its
/// projects' keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JiraSite {
    pub base: String,
    pub projects: Vec<String>,
}

/// The Jira site `jira_base_url` names, with jtk's projects, as last looked
/// up; never waits on jtk. A missing or stale lookup starts one in the
/// background (kept a day, or ten minutes when it failed), and until it
/// ends the earlier result, or none, is returned.
pub fn jira_site() -> Option<JiraSite> {
    // When it was last looked up, whether that found a site, and the site
    // last found: a failed refresh keeps it and tries again sooner.
    static SITE: Mutex<Option<(std::time::Instant, bool, Option<JiraSite>)>> = Mutex::new(None);
    static LOOKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let now = std::time::Instant::now();
    let held = {
        let mut site = SITE.lock();
        if site.is_none() {
            // The site a window before this one found, so a restart's
            // first cards link keys as they did; it counts as old, so it
            // is looked up again at once.
            let saved = std::fs::read(jira_site_path()).ok().and_then(|b| serde_json::from_slice::<JiraSite>(&b).ok());
            let long_ago = now.checked_sub(std::time::Duration::from_secs(24 * 3600)).unwrap_or(now);
            *site = saved.map(|s| (long_ago, true, Some(s)));
        }
        site.clone()
    };
    use std::sync::atomic::Ordering;
    if look_again(held.as_ref().map(|(at, found, _)| (now - *at, *found)), LOOKING.load(Ordering::SeqCst)) && !LOOKING.swap(true, Ordering::SeqCst) {
        std::thread::spawn(|| {
            // A lookup that panics still ends: the next one may start.
            let site = std::panic::catch_unwind(look_up_jira_site).ok().flatten();
            let mut held = SITE.lock();
            if let Some(site) = site.as_ref() {
                // Not kept: a restarted window then links no keys until its
                // own lookup ends.
                let path = jira_site_path();
                let _ = path.parent().map(std::fs::create_dir_all);
                let _ = serde_json::to_vec(site).map(|b| super::fsutil::write_atomic(&path, &b));
            }
            let (found, kept) = after_lookup(held.take().and_then(|(_, _, s)| s), site);
            *held = Some((std::time::Instant::now(), found, kept));
            LOOKING.store(false, Ordering::SeqCst);
        });
    }
    held.and_then(|(_, _, site)| site)
}

/// Whether a lookup found a site, and the site to use after it: the one it
/// found, else the one found before, so one failed refresh takes no links
/// off open cards.
fn after_lookup(before: Option<JiraSite>, looked: Option<JiraSite>) -> (bool, Option<JiraSite>) {
    (looked.is_some(), looked.or(before))
}

/// Where the last Jira site found is kept across window starts.
fn jira_site_path() -> std::path::PathBuf {
    dirs::home_dir().unwrap_or_default().join(".local/state/twapp/jira-site.json")
}

/// Whether to start a lookup, given the last one's age and whether it found
/// a site, and whether one is running: a day after a site was found, ten
/// minutes after none was, and never beside one running. A lookup whose jtk
/// call hangs cannot be stopped, so none is started beside it (jtk reads no
/// stdin, so it cannot wait on a prompt); the earlier result stays in use.
fn look_again(last: Option<(std::time::Duration, bool)>, running: bool) -> bool {
    let stale = last.is_none_or(|(age, found)| age >= std::time::Duration::from_secs(if found { 24 * 3600 } else { 600 }));
    stale && !running
}

/// `jira_site`'s lookup, waiting on jtk.
pub fn look_up_jira_site() -> Option<JiraSite> {
    let base = jira_base_url()?;
    let projects: Vec<String> = jira_project_keys()?.into_iter().filter(|k| is_project_key(k)).collect();
    (!projects.is_empty()).then_some(JiraSite { base, projects })
}

fn is_project_key(key: &str) -> bool {
    key.len() >= 2 && key.starts_with(|c: char| c.is_ascii_uppercase()) && key.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// The keys of every project on the Jira site jtk reads, following its
/// pages; none when jtk fails.
fn jira_project_keys() -> Option<Vec<String>> {
    let mut keys = Vec::new();
    let mut token: Option<String> = None;
    // A site with more projects than this is cut, not read forever.
    for _ in 0..50 {
        let mut args = vec!["projects", "list", "--id", "--max", "100"];
        if let Some(t) = token.as_deref() {
            args.extend(["--next-page-token", t]);
        }
        let output = run_tool_sync(&TOOL_JTK, &args).ok()?;
        if !output.status.success() {
            return None;
        }
        keys.extend(project_keys(&String::from_utf8_lossy(&output.stdout)));
        token = next_page_token(&String::from_utf8_lossy(&output.stderr));
        if token.is_none() {
            break;
        }
    }
    Some(keys)
}

/// The keys `jtk projects list --id` prints, one a line.
fn project_keys(stdout: &str) -> impl Iterator<Item = String> + '_ {
    stdout.lines().map(str::trim).filter(|k| !k.is_empty()).map(String::from)
}

/// The next page's token from jtk's "More results available (next: N)".
fn next_page_token(stderr: &str) -> Option<String> {
    let rest = stderr.split("(next: ").nth(1)?;
    let token = rest.split(')').next()?.trim();
    (!token.is_empty()).then(|| token.to_string())
}

/// Create a Jira ticket and return its key.
pub fn create_jira_ticket(
    project: &str,
    summary: &str,
    issue_type: &str,
) -> Result<String, String> {
    let output = run_tool_sync(
        &TOOL_JTK,
        &[
            "issues",
            "create",
            "--project",
            project,
            "--summary",
            summary,
            "--type",
            issue_type,
            "--id",
        ],
    )?;
    if !output.status.success() {
        return Err(format!(
            "Error creating ticket: {}",
            jtk_error(&String::from_utf8_lossy(&output.stderr))
        ));
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "Error: Could not parse created ticket key from jtk output".to_string())
}

/// Fetch a GitHub issue using gh CLI and return normalized ticket info.
/// identifier can be: #123, owner/repo#123, or just 123
pub fn fetch_github_issue(identifier: &str, default_repo: Option<&str>) -> Result<TicketInfo, String> {
    let (repo, number) = if identifier.contains('#') {
        let parts: Vec<&str> = identifier.splitn(2, '#').collect();
        let repo = if parts[0].is_empty() {
            default_repo
        } else {
            Some(parts[0])
        };
        (repo, parts[1])
    } else {
        (default_repo, identifier)
    };

    let repo = repo.ok_or_else(|| {
        "Error: No GitHub repo specified. Use owner/repo#123 or set github_repo in config."
            .to_string()
    })?;

    let output = run_tool_sync(
        &TOOL_GH,
        &[
            "issue",
            "view",
            number,
            "--repo",
            repo,
            "--json",
            "title,body,state,labels,milestone,assignees,number,url",
        ],
    )?;

    if !output.status.success() {
        return Err(format!(
            "Error fetching GitHub issue: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }

    let data: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("Error parsing GitHub response: {}", e))?;

    let issue_number = data
        .get("number")
        .and_then(|n| n.as_u64())
        .map(|n| n.to_string())
        .unwrap_or_else(|| number.to_string());

    let labels: Vec<String> = data
        .get("labels")
        .and_then(|l| l.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|l| l.get("name").and_then(|n| n.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default();

    let assignee = data
        .get("assignees")
        .and_then(|a| a.as_array())
        .and_then(|arr| arr.first())
        .and_then(|a| a.get("login"))
        .and_then(|l| l.as_str())
        .map(String::from);

    let body = data
        .get("body")
        .and_then(|b| b.as_str())
        .unwrap_or("")
        .to_string();

    Ok(TicketInfo {
        source: "github".to_string(),
        key: format!("{}#{}", repo, issue_number),
        title: data
            .get("title")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .to_string(),
        r#type: "Issue".to_string(),
        status: data
            .get("state")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string(),
        priority: if labels.is_empty() {
            None
        } else {
            Some(labels.join(", "))
        },
        points: None,
        sprint: data
            .get("milestone")
            .and_then(|m| m.get("title"))
            .and_then(|t| t.as_str())
            .map(String::from),
        epic: None,
        assignee,
        description: if body.is_empty() {
            None
        } else {
            Some(truncate_str(&body, 2000))
        },
        url: data
            .get("url")
            .and_then(|u| u.as_str())
            .map(String::from),
        linked_by: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_jira_site_is_looked_up_again_after_a_day_or_ten_minutes_after_a_failure() {
        use std::time::Duration;
        let m = |minutes: u64| Duration::from_secs(minutes * 60);
        assert!(look_again(None, false), "never looked up");
        assert!(!look_again(Some((m(60), true)), false));
        assert!(look_again(Some((m(24 * 60), true)), false));
        assert!(!look_again(Some((m(5), false)), false));
        assert!(look_again(Some((m(10), false)), false));
        assert!(!look_again(None, true), "one is running");
    }

    #[test]
    fn a_failed_refresh_keeps_the_site_found_before() {
        let site = |base: &str| Some(JiraSite { base: base.into(), projects: vec!["OPS".into()] });
        assert_eq!(after_lookup(site("https://old"), None), (false, site("https://old")));
        assert_eq!(after_lookup(site("https://old"), site("https://new")), (true, site("https://new")));
        assert_eq!(after_lookup(None, None), (false, None));
    }

    #[test]
    fn a_page_of_jtk_projects_is_read_with_the_next_page_token() {
        let stdout = include_str!("../../tests/fixtures/jtk/projects_list_id_page.txt");
        let stderr = include_str!("../../tests/fixtures/jtk/projects_list_id_page.stderr.txt");
        assert_eq!(project_keys(stdout).collect::<Vec<_>>(), vec!["APP", "OPS", "WEB"]);
        assert_eq!(next_page_token(stderr).as_deref(), Some("3"));
        assert_eq!(next_page_token(""), None);
        assert!(is_project_key("OPS") && is_project_key("A1_B") && !is_project_key("ops") && !is_project_key("O"));
    }

    const ISSUE_FULL: &str = include_str!("../../tests/fixtures/jtk/issue_get_full.txt");
    const ISSUE_SPARSE: &str = include_str!("../../tests/fixtures/jtk/issue_get_sparse.txt");
    const CONFIG_SHOW: &str = include_str!("../../tests/fixtures/jtk/config_show.txt");

    #[test]
    fn parses_every_jtk_field() {
        let ticket = parse_jtk_issue(ISSUE_FULL, "ABC-123", Some("https://example.atlassian.net"));
        assert_eq!(ticket.source, "jira");
        assert_eq!(ticket.key, "ABC-123");
        assert_eq!(ticket.title, "Add retry: backoff to the export job");
        assert_eq!(ticket.status, "In Progress");
        assert_eq!(ticket.r#type, "Story");
        assert_eq!(ticket.priority.as_deref(), Some("High"));
        assert_eq!(ticket.assignee.as_deref(), Some("Pat Example"));
        assert_eq!(ticket.epic.as_deref(), Some("ABC-100: Parent epic"));
        assert_eq!(ticket.sprint.as_deref(), Some("ABC Sprint 12"));
        assert_eq!(ticket.points.as_deref(), Some("3"));
        assert_eq!(
            ticket.url.as_deref(),
            Some("https://example.atlassian.net/browse/ABC-123")
        );
    }

    #[test]
    fn description_keeps_every_line_after_its_label() {
        let ticket = parse_jtk_issue(ISSUE_FULL, "ABC-123", None);
        let description = ticket.description.unwrap();
        assert!(description.starts_with("The export job gives up after one failure.\nNote: "));
        assert!(description.ends_with("- Status: should not be read as a field."));
        assert_eq!(ticket.status, "In Progress");
    }

    #[test]
    fn dash_placeholders_become_none() {
        let ticket = parse_jtk_issue(ISSUE_SPARSE, "ABC-124", None);
        assert_eq!(ticket.title, "Tidy the settings page");
        assert_eq!(ticket.priority, None);
        assert_eq!(ticket.assignee, None);
        assert_eq!(ticket.epic, None);
        assert_eq!(ticket.sprint, None);
        assert_eq!(ticket.points, None);
        assert_eq!(ticket.description, None);
        assert_eq!(ticket.url, None);
    }

    #[test]
    fn parent_accepts_a_plain_hyphen_separator() {
        let ticket = parse_jtk_issue("Key: ABC-1\nParent: ABC-2 - Epic title\n", "ABC-1", None);
        assert_eq!(ticket.epic.as_deref(), Some("ABC-2: Epic title"));
    }

    #[test]
    fn missing_key_falls_back_to_the_requested_key() {
        let ticket = parse_jtk_issue("Summary: Something\n", "ABC-9", Some("https://example.atlassian.net/"));
        assert_eq!(ticket.key, "ABC-9");
        assert_eq!(
            ticket.url.as_deref(),
            Some("https://example.atlassian.net/browse/ABC-9")
        );
    }

    #[test]
    fn reads_site_url_from_jtk_config_show() {
        assert_eq!(
            parse_jtk_config_url(CONFIG_SHOW).as_deref(),
            Some("https://example.atlassian.net")
        );
        assert_eq!(parse_jtk_config_url("url |  | -\n"), None);
    }

    #[test]
    fn classifies_ticket_refs_like_the_cli() {
        assert_eq!(
            classify_ticket_ref("123", Some("ABC"), false),
            TicketRef::Jira("ABC-123".to_string())
        );
        assert_eq!(
            classify_ticket_ref(" ABC-7 ", Some("ABC"), false),
            TicketRef::Jira("ABC-7".to_string())
        );
        assert_eq!(
            classify_ticket_ref("123", None, false),
            TicketRef::Jira("123".to_string())
        );
        assert_eq!(
            classify_ticket_ref("owner/repo#12", Some("ABC"), false),
            TicketRef::GitHub("owner/repo#12".to_string())
        );
        assert_eq!(
            classify_ticket_ref("12", Some("ABC"), true),
            TicketRef::GitHub("12".to_string())
        );
    }

    #[test]
    fn a_pasted_link_is_read_as_its_ticket() {
        let jira = |key: &str| TicketRef::Jira(key.to_string());
        assert_eq!(classify_ticket_ref("https://example.atlassian.net/browse/ABC-7754", None, false), jira("ABC-7754"));
        assert_eq!(classify_ticket_ref(" https://example.atlassian.net/browse/abc-12?focusedCommentId=1 ", None, false), jira("ABC-12"));
        assert_eq!(
            classify_ticket_ref("https://example.atlassian.net/jira/software/c/projects/ABC/boards/23?selectedIssue=ABC-9", None, false),
            jira("ABC-9")
        );
        assert_eq!(
            classify_ticket_ref("https://github.com/owner/repo/issues/12#issuecomment-3", Some("ABC"), false),
            TicketRef::GitHub("owner/repo#12".to_string())
        );
        assert_eq!(
            classify_ticket_ref("https://github.com/owner/repo/pull/40/files", None, false),
            TicketRef::GitHub("owner/repo#40".to_string())
        );
        assert_eq!(
            classify_ticket_ref("https://example.com/page", None, false),
            jira("https://example.com/page"),
            "a link with no ticket in it goes through unchanged"
        );
    }

    #[test]
    fn unknown_flag_errors_name_the_jtk_version() {
        assert!(jtk_error("unknown shorthand flag: 'o' in -o\n").starts_with("incompatible jtk version"));
        assert_eq!(jtk_error("issue does not exist\n"), "issue does not exist");
    }

    #[test]
    fn a_preview_is_of_a_github_issue_or_the_configured_jira_sites_issue() {
        let base = || Some("https://example.atlassian.net".to_string());
        assert_eq!(preview_ref("https://github.com/o/r/issues/12#issuecomment-1", base), Some(TicketRef::GitHub("o/r#12".into())));
        assert_eq!(preview_ref("https://www.github.com/o/r/issues/12", base), Some(TicketRef::GitHub("o/r#12".into())));
        assert_eq!(preview_ref("https://github.com/o/r/pull/12", base), None, "a pull request has its own view");
        assert_eq!(preview_ref("https://github.com/o/issues/pull/5", base), None, "a pull request in a repository named issues");
        assert_eq!(preview_ref("https://example.atlassian.net/browse/abc-7?x=1", base), Some(TicketRef::Jira("ABC-7".into())));
        assert_eq!(preview_ref("https://EXAMPLE.atlassian.net/jira/software/c/projects/ABC/boards/1?selectedIssue=ABC-9", base), Some(TicketRef::Jira("ABC-9".into())));
        assert_eq!(preview_ref("https://other.atlassian.net/browse/ABC-7", base), None, "another site's issue goes to the browser");
        assert_eq!(preview_ref("https://example.atlassian.net/browse/ABC-7", || None), None, "no known site, no preview");
        assert_eq!(preview_ref("https://example.com/page", base), None);
        assert_eq!(preview_ref("https://github.com/o/r/issues/1", || panic!("the Jira site is looked up only for a Jira link")), Some(TicketRef::GitHub("o/r#1".into())));
    }
}
