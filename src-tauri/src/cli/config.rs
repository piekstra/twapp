use serde::Deserialize;
use std::path::{Path, PathBuf};

use super::session::AgentProvider;

#[derive(Debug, Deserialize)]
struct ConfigYaml {
    defaults: Option<ConfigDefaults>,
}

#[derive(Debug, Deserialize)]
struct ConfigDefaults {
    work_directory: Option<String>,
    jira_project: Option<String>,
    jira_issue_type: Option<String>,
    jira_base_url: Option<String>,
    github_repo: Option<String>,
    agent_provider: Option<AgentProvider>,
    agent_providers: Option<Vec<AgentProvider>>,
}

#[derive(Debug)]
pub struct GlobalConfig {
    pub work_directory: PathBuf,
    pub jira_project: Option<String>,
    /// Issue type for `twapp ticket create` when `--type` is not given.
    pub jira_issue_type: Option<String>,
    pub jira_base_url: Option<String>,
    pub github_repo: Option<String>,
    pub agent_provider: AgentProvider,
    pub agent_providers: Vec<AgentProvider>,
}

fn home_dir() -> PathBuf {
    dirs::home_dir().expect("No home directory")
}

pub fn config_dir() -> PathBuf {
    home_dir().join(".config/twapp")
}

pub fn config_file() -> PathBuf {
    config_dir().join("config.yaml")
}

/// Expand leading ~ to home directory
fn expand_path(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        home_dir().join(rest)
    } else if path == "~" {
        home_dir()
    } else {
        let p = PathBuf::from(path);
        if p.is_relative() {
            std::env::current_dir().unwrap_or_default().join(p)
        } else {
            p
        }
    }
}

pub fn get_theme_preference() -> String {
    let path = config_file();
    if !path.exists() {
        return "system".to_string();
    }
    if let Ok(content) = std::fs::read_to_string(&path) {
        if let Ok(yaml) = serde_yaml::from_str::<serde_yaml::Value>(&content) {
            if let Some(theme) = yaml.get("theme").and_then(|v| v.as_str()) {
                return theme.to_string();
            }
        }
    }
    "system".to_string()
}

/// The config for a change to be written back. A file that does not parse
/// is refused rather than treated as empty, which would replace the user's
/// whole config with the one setting being saved.
fn parse_for_update(path: &Path, content: &str) -> Result<serde_yaml::Value, String> {
    if content.trim().is_empty() {
        return Ok(serde_yaml::Value::Mapping(serde_yaml::Mapping::new()));
    }
    serde_yaml::from_str::<serde_yaml::Value>(content)
        .map_err(|e| format!("{} does not parse ({}); fix it before changing settings", path.display(), e))
}

pub fn set_theme_preference(mode: &str) -> Result<(), String> {
    let path = config_file();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let mut yaml = if path.exists() {
        let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        parse_for_update(&path, &content)?
    } else {
        serde_yaml::Value::Mapping(serde_yaml::Mapping::new())
    };

    if let serde_yaml::Value::Mapping(ref mut map) = yaml {
        map.insert(
            serde_yaml::Value::String("theme".to_string()),
            serde_yaml::Value::String(mode.to_string()),
        );
    }

    super::fsutil::write_atomic(&path, serde_yaml::to_string(&yaml).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

pub fn get_font_family_preference() -> String {
    let path = config_file();
    if !path.exists() {
        return r#""SF Mono", "Fira Code", "Cascadia Code", Menlo, monospace"#.to_string();
    }
    if let Ok(content) = std::fs::read_to_string(&path) {
        if let Ok(yaml) = serde_yaml::from_str::<serde_yaml::Value>(&content) {
            if let Some(font) = yaml.get("font_family").and_then(|v| v.as_str()) {
                return font.to_string();
            }
        }
    }
    r#""SF Mono", "Fira Code", "Cascadia Code", Menlo, monospace"#.to_string()
}

/// `copy_on_select` in config.yaml: whether a selection made with the mouse in a terminal goes to
/// the clipboard when the button is released. On unless the file sets it to `false`.
pub fn get_copy_on_select_preference() -> bool {
    std::fs::read_to_string(config_file())
        .map(|content| parse_copy_on_select(&content))
        .unwrap_or(true)
}

fn parse_copy_on_select(content: &str) -> bool {
    serde_yaml::from_str::<serde_yaml::Value>(content)
        .ok()
        .and_then(|yaml| yaml.get("copy_on_select").and_then(|v| v.as_bool()))
        .unwrap_or(true)
}

pub fn get_session_color_preference() -> String {
    let path = config_file();
    if !path.exists() {
        return "random".to_string();
    }
    if let Ok(content) = std::fs::read_to_string(&path) {
        if let Ok(yaml) = serde_yaml::from_str::<serde_yaml::Value>(&content) {
            if let Some(color) = yaml.get("session_color").and_then(|v| v.as_str()) {
                return color.to_string();
            }
        }
    }
    "random".to_string()
}

/// The `summaries:` block of `config.yaml`: `(provider, model)`, each unset
/// when absent or blank.
pub fn get_summaries_settings() -> (Option<String>, Option<String>) {
    let Ok(content) = std::fs::read_to_string(config_file()) else {
        return (None, None);
    };
    let Ok(yaml) = serde_yaml::from_str::<serde_yaml::Value>(&content) else {
        return (None, None);
    };
    parse_summaries_settings(&yaml)
}

fn parse_summaries_settings(yaml: &serde_yaml::Value) -> (Option<String>, Option<String>) {
    let field = |name: &str| {
        yaml.get("summaries")
            .and_then(|block| block.get(name))
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    (field("provider"), field("model"))
}

/// `summaries.daily_limit` from `config.yaml`: the most summary and triage
/// model calls twapp makes per day.
pub fn get_summaries_daily_limit() -> Option<u32> {
    let content = std::fs::read_to_string(config_file()).ok()?;
    let yaml = serde_yaml::from_str::<serde_yaml::Value>(&content).ok()?;
    yaml.get("summaries")?
        .get("daily_limit")?
        .as_u64()
        .map(|n| n.min(u64::from(u32::MAX)) as u32)
}

/// `blockers.wake_sessions` from `config.yaml`: whether the window sends a
/// blocker's update to its idle session on its own. On unless set false.
pub fn get_wake_sessions() -> bool {
    std::fs::read_to_string(config_file())
        .ok()
        .and_then(|c| serde_yaml::from_str::<serde_yaml::Value>(&c).ok())
        .and_then(|y| y.get("blockers")?.get("wake_sessions")?.as_bool())
        .unwrap_or(true)
}

/// `pull_view.automated_authors` from `config.yaml`: logins whose comments
/// the review view folds as automation's, for reviewer bots that sign in as a
/// user (the forge marks an app's own account without it).
pub fn get_automated_authors() -> Vec<String> {
    std::fs::read_to_string(config_file())
        .ok()
        .and_then(|c| serde_yaml::from_str::<serde_yaml::Value>(&c).ok())
        .and_then(|y| y.get("pull_view")?.get("automated_authors")?.as_sequence().cloned())
        .map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// What the window does on finding that a restart stopped running agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeAfterRestart {
    /// Wake them.
    Auto,
    /// Offer to.
    Ask,
    /// Nothing; `twapp wake --last-active` still wakes them.
    Off,
}

/// `restart.wake_sessions` from `config.yaml`: `auto` (the default), `ask` or
/// `off`. A setting that cannot be read asks, since the user may have meant
/// `off`, and is logged once.
pub fn get_wake_after_restart() -> WakeAfterRestart {
    static WARNED: std::sync::Once = std::sync::Once::new();
    let set = match std::fs::read_to_string(config_file()) {
        Ok(content) => wake_after_restart_in(&content),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(WakeAfterRestart::Auto),
        Err(e) => Err(e.to_string()),
    };
    set.unwrap_or_else(|e| {
        WARNED.call_once(|| log::warn!("restart.wake_sessions in config.yaml: {}; asking before waking sessions", e));
        WakeAfterRestart::Ask
    })
}

fn wake_after_restart_in(content: &str) -> Result<WakeAfterRestart, String> {
    let yaml = serde_yaml::from_str::<serde_yaml::Value>(content).map_err(|e| e.to_string())?;
    match yaml.get("restart").and_then(|r| r.get("wake_sessions")) {
        None | Some(serde_yaml::Value::Null | serde_yaml::Value::Bool(true)) => Ok(WakeAfterRestart::Auto),
        Some(serde_yaml::Value::Bool(false)) => Ok(WakeAfterRestart::Off),
        Some(v) => match v.as_str().map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("auto") => Ok(WakeAfterRestart::Auto),
            Some("ask") => Ok(WakeAfterRestart::Ask),
            Some("off") => Ok(WakeAfterRestart::Off),
            _ => Err(format!("{:?} is not auto, ask or off", v)),
        },
    }
}

/// The share of memory, in percent, macOS must count as available before
/// the window wakes the next session a restart stopped.
pub const DEFAULT_MIN_FREE_MEMORY: u32 = 25;

/// `restart.min_free_memory` from `config.yaml`: a percentage from 0 to 100.
/// No setting is the default; one that cannot be read is too, logged once.
pub fn get_min_free_memory() -> u32 {
    static WARNED: std::sync::Once = std::sync::Once::new();
    let Ok(content) = std::fs::read_to_string(config_file()) else { return DEFAULT_MIN_FREE_MEMORY };
    min_free_memory_in(&content).unwrap_or_else(|e| {
        WARNED.call_once(|| log::warn!("restart.min_free_memory in config.yaml: {}; using {}", e, DEFAULT_MIN_FREE_MEMORY));
        DEFAULT_MIN_FREE_MEMORY
    })
}

fn min_free_memory_in(content: &str) -> Result<u32, String> {
    let yaml = serde_yaml::from_str::<serde_yaml::Value>(content).map_err(|e| e.to_string())?;
    match yaml.get("restart").and_then(|r| r.get("min_free_memory")) {
        None | Some(serde_yaml::Value::Null) => Ok(DEFAULT_MIN_FREE_MEMORY),
        Some(v) => v.as_u64().filter(|n| *n <= 100).map(|n| n as u32).ok_or_else(|| format!("{:?} is not a whole percentage from 0 to 100", v)),
    }
}

/// A whole number from `config.yaml` at `section.key`, at most `max`; no
/// setting is `default`, and one that cannot be read is too, logged once per
/// setting.
fn number_setting(section: &str, key: &str, default: u64, max: u64) -> u64 {
    static WARNED: parking_lot::Mutex<Vec<String>> = parking_lot::Mutex::new(Vec::new());
    let Ok(content) = std::fs::read_to_string(config_file()) else { return default };
    number_in(&content, section, key, default, max).unwrap_or_else(|e| {
        let name = format!("{}.{}", section, key);
        let mut warned = WARNED.lock();
        if !warned.contains(&name) {
            log::warn!("{} in config.yaml: {}; using {}", name, e, default);
            warned.push(name);
        }
        default
    })
}

fn number_in(content: &str, section: &str, key: &str, default: u64, max: u64) -> Result<u64, String> {
    let yaml = serde_yaml::from_str::<serde_yaml::Value>(content).map_err(|e| e.to_string())?;
    match yaml.get(section).and_then(|r| r.get(key)) {
        None | Some(serde_yaml::Value::Null) => Ok(default),
        Some(v) => v.as_u64().filter(|n| *n <= max).ok_or_else(|| format!("{:?} is not a whole number from 0 to {}", v, max)),
    }
}

/// `disk.warn_below` from `config.yaml`, in GB: the window warns, and tells
/// the sessions at work, below it.
pub fn get_disk_warn_below_gb() -> u64 {
    number_setting("disk", "warn_below", crate::cli::disk::DEFAULT_WARN_BELOW_GB, 100_000)
}

/// `restart.min_free_disk` from `config.yaml`, in GB: below it the window
/// wakes none of the sessions a restart stopped.
pub fn get_min_free_disk_gb() -> u64 {
    number_setting("restart", "min_free_disk", crate::cli::disk::DEFAULT_MIN_FREE_DISK_GB, 100_000)
}

/// Seconds the window waits after starting one session a restart stopped
/// before starting the next.
pub const DEFAULT_WAKE_PAUSE: u64 = 30;

/// `restart.wake_pause` from `config.yaml`, in seconds.
pub fn get_wake_pause_secs() -> u64 {
    number_setting("restart", "wake_pause", DEFAULT_WAKE_PAUSE, 3600)
}

/// `restart.max_load` from `config.yaml`: the one-minute load average above
/// which the next session waits. Unset, it is twice the number of CPUs.
pub fn get_max_load() -> u64 {
    let cpus = std::thread::available_parallelism().map(|n| n.get() as u64).unwrap_or(8);
    number_setting("restart", "max_load", 2 * cpus, 10_000)
}

/// When a Slack route's asks are posted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SlackWhen {
    /// As soon as they are raised.
    #[default]
    Always,
    /// Once the user is away from the Mac; until then only the window shows them.
    Away,
}

const AWAY_AFTER_MINUTES: u64 = 5;

/// When a route reminds the user, in the item's own thread, of a decision or
/// approval request still open: `remind:` under `slack_asks` or a route
/// (`remind: false` turns it off). On by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct SlackRemind {
    /// Minutes after the post before the first reminder (`after`, in hours).
    pub after_minutes: u64,
    /// Minutes between reminders (`every`, in hours).
    pub every_minutes: u64,
    /// How many reminders at most (`times`).
    pub times: u32,
    /// Local times between which none is posted (`quiet: 22:00-08:00`, or
    /// `quiet: false`).
    pub quiet: Option<(chrono::NaiveTime, chrono::NaiveTime)>,
}

impl Default for SlackRemind {
    fn default() -> Self {
        Self {
            after_minutes: 3 * 60,
            every_minutes: 24 * 60,
            times: 3,
            quiet: Some((chrono::NaiveTime::from_hms_opt(22, 0, 0).expect("22:00 is a time"), chrono::NaiveTime::from_hms_opt(8, 0, 0).expect("08:00 is a time"))),
        }
    }
}

impl SlackRemind {
    /// Whether `at`, a local time, falls in the quiet hours.
    pub fn quiet_at(&self, at: chrono::NaiveTime) -> bool {
        match self.quiet {
            None => false,
            Some((from, to)) if from <= to => from <= at && at < to,
            Some((from, to)) => at >= from || at < to,
        }
    }
}

/// `remind:` of a route, each setting taken from the route, else the
/// section, else the default; a value that does not parse keeps the default.
fn parse_remind(route: Option<&serde_yaml::Value>, section: Option<&serde_yaml::Value>) -> Option<SlackRemind> {
    let off = |v: Option<&serde_yaml::Value>| v.and_then(|v| v.as_bool()) == Some(false);
    if off(route) || (route.is_none() && off(section)) {
        return None;
    }
    let get = |key: &str| route.and_then(|r| r.get(key)).or_else(|| section.and_then(|s| s.get(key)));
    let hours = |key: &str| get(key).and_then(|v| v.as_f64()).filter(|h| (1.0 / 60.0..=24.0 * 30.0).contains(h)).map(|h| (h * 60.0).round() as u64);
    let default = SlackRemind::default();
    let quiet = match get("quiet") {
        None => default.quiet,
        Some(v) if v.as_bool() == Some(false) => None,
        Some(v) => v
            .as_str()
            .and_then(|q| q.split_once('-'))
            .and_then(|(a, b)| Some((chrono::NaiveTime::parse_from_str(a.trim(), "%H:%M").ok()?, chrono::NaiveTime::parse_from_str(b.trim(), "%H:%M").ok()?)))
            .or(default.quiet),
    };
    Some(SlackRemind {
        after_minutes: hours("after").unwrap_or(default.after_minutes),
        every_minutes: hours("every").unwrap_or(default.every_minutes),
        times: get("times").and_then(|v| v.as_u64()).filter(|t| (1..=20).contains(t)).map(|t| t as u32).unwrap_or(default.times),
        quiet,
    })
}

/// One route of `slack_asks.routes` in `config.yaml`: the Slack workspace
/// and channel the decisions and actions of the sessions it matches go to,
/// and the one person whose replies there answer them.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct SlackRoute {
    pub name: String,
    /// The workspace's name, as sessions are shown it. The `slck` profile is
    /// what picks the workspace.
    pub workspace: String,
    /// The `slck` profile whose bot token posts and reads.
    pub profile: String,
    /// The channel id.
    pub channel: String,
    /// The channel's name, as sessions are shown it.
    pub channel_name: Option<String>,
    /// The Slack user id, in that workspace, of the one person whose replies
    /// count.
    pub owner: String,
    /// Catches every session no other route matches.
    pub default: bool,
    /// Whether Claude Code's permission dialogs in its sessions can be
    /// answered there too; off unless the route or the section turns it on.
    pub permission_dialogs: bool,
    /// When its asks are posted.
    pub when: SlackWhen,
    /// Minutes without keyboard or mouse after which the user is away.
    pub away_after: u64,
    /// Patterns for the session's effort, repositories (`owner/repo`, or
    /// `repo` for the name alone), directory and name; `*` matches anything.
    pub efforts: Vec<String>,
    pub repos: Vec<String>,
    pub directories: Vec<String>,
    pub names: Vec<String>,
    /// People in the workspace a decision may ask (`--ask`), besides the
    /// owner, in the order `people:` lists them.
    pub people: Vec<SlackPerson>,
    /// Names under `people:` whose value is not a Slack user id, left out of
    /// `people`, so `--ask` can say why it refuses them.
    pub invalid_people: Vec<String>,
    /// When it reminds the user of an item still open; none when off.
    pub remind: Option<SlackRemind>,
    /// The channel where the owner writes requests for the sessions
    /// (`cli::slack::requests`); none when the route has none.
    pub requests: Option<SlackRequests>,
    /// A `requests:` value that names no channel id, kept so `twapp slack
    /// requests` can say why the route reads none.
    pub invalid_requests: Option<String>,
    /// Which new items go into the thread of the session's card answered
    /// shortly before, instead of the channel (`follow_ups:`).
    pub follow_ups: SlackFollowUps,
    /// A `follow_ups:` value that is none of the three, kept so `twapp slack
    /// status` can say it was ignored.
    pub invalid_follow_ups: Option<String>,
}

/// `follow_ups:` on a route, or for all of them under `slack_asks:`: where a
/// session's new item goes when its previous card on the route was answered
/// in the last hour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SlackFollowUps {
    /// Every item is a post of its own in the channel.
    #[default]
    Separate,
    /// An approval request goes into the thread of the session's approval
    /// card answered shortly before (a command asked again after a denial,
    /// or the next try after a failed run); decisions are posts of their own.
    Approvals,
    /// Every decision and approval request goes into the thread of the
    /// session's card answered shortly before.
    All,
}

impl SlackFollowUps {
    /// `separate` (or unset), `approvals` or `all`. Anything else is an
    /// error carrying the value as written, and the route takes `separate`.
    fn parse(value: Option<&serde_yaml::Value>) -> Result<Self, String> {
        let Some(value) = value else { return Ok(Self::Separate) };
        match value.as_str().map(|v| v.trim().to_lowercase()).as_deref() {
            Some("separate") => Ok(Self::Separate),
            Some("approvals") => Ok(Self::Approvals),
            Some("all") => Ok(Self::All),
            _ => Err(serde_yaml::to_string(value).map(|s| s.trim().to_string()).unwrap_or_default()),
        }
    }

    /// The value as `config.yaml` writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Separate => "separate",
            Self::Approvals => "approvals",
            Self::All => "all",
        }
    }
}

/// A route's requests channel: the owner's top-level posts there go to the
/// route's session that owns their subject, or start a new one.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct SlackRequests {
    /// The channel id.
    pub channel: String,
    /// The channel's name, as the owner is shown it.
    pub channel_name: Option<String>,
    /// The model that picks the session, for the summaries' harness; unset,
    /// `summary::route::model_for` picks it.
    pub model: Option<String>,
}

/// `requests:` is a channel id, or a mapping of `channel:` and the optional
/// `channel_name:` and `model:`. A channel id is the only check: a value
/// without one comes back as the error, as written, and the route reads no
/// channel.
fn parse_requests(value: Option<&serde_yaml::Value>) -> Result<Option<SlackRequests>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    let text = |v: Option<&serde_yaml::Value>| v.and_then(|v| v.as_str()).map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
    let (channel, channel_name, model) = match value {
        serde_yaml::Value::String(id) => (Some(id.trim().to_string()), None, None),
        serde_yaml::Value::Mapping(m) => (text(m.get("channel")), text(m.get("channel_name")), text(m.get("model"))),
        _ => (None, None, None),
    };
    let is_id = |c: &String| (c.starts_with('C') || c.starts_with('G')) && c.len() > 1 && c.chars().all(|ch| ch.is_ascii_alphanumeric());
    match channel.filter(is_id) {
        Some(channel) => Ok(Some(SlackRequests { channel, channel_name: channel_name.map(|c| c.trim_start_matches('#').to_string()), model })),
        None => Err(serde_yaml::to_string(value).map(|v| v.trim().replace('\n', " ")).unwrap_or_default()),
    }
}

/// One of a route's `people:`: a name sessions ask by, and the Slack user id
/// whose replies and clicks answer what asks them.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct SlackPerson {
    pub name: String,
    pub id: String,
    /// Their GitHub login, which maps the people GitHub names (CODEOWNERS,
    /// an environment's reviewers) to whom a decision may ask.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub github: Option<String>,
}

impl SlackRoute {
    /// One of its people, by name in any case or by the user id listed.
    pub fn person(&self, given: &str) -> Option<&SlackPerson> {
        let given = given.trim();
        self.people.iter().find(|p| p.name.eq_ignore_ascii_case(given)).or_else(|| self.people.iter().find(|p| p.id == given))
    }

    /// One of its people, by GitHub login in any case.
    pub fn by_github(&self, login: &str) -> Option<&SlackPerson> {
        self.people.iter().find(|p| p.github.as_deref().is_some_and(|g| g.eq_ignore_ascii_case(login.trim())))
    }

    /// "Workspace #channel".
    pub fn label(&self) -> String {
        format!("{} #{}", self.workspace, self.channel_name.as_deref().unwrap_or(&self.channel))
    }

    /// The settings a post was made under: one changed means another route.
    pub fn settings(&self) -> String {
        format!("{} {} {}", self.profile, self.channel, self.owner)
    }
}

/// A Slack user id: `U` or `W`, then capitals and digits.
fn is_slack_user(text: &str) -> bool {
    text.len() >= 3 && (text.starts_with('U') || text.starts_with('W')) && text.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// A GitHub login: letters, digits and single hyphens inside, at most 39.
pub fn is_github_login(text: &str) -> bool {
    (1..=39).contains(&text.len())
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !text.starts_with('-')
        && !text.ends_with('-')
        && !text.contains("--")
}

/// The routes of `slack_asks:` in `config.yaml`, in order. None when the
/// section is missing or turned off with `enabled: false`.
pub fn get_slack_routes() -> Vec<SlackRoute> {
    let Ok(content) = std::fs::read_to_string(config_file()) else {
        return Vec::new();
    };
    serde_yaml::from_str::<serde_yaml::Value>(&content).map(|y| parse_slack_routes(&y)).unwrap_or_default()
}

/// Routes missing a name, profile, channel or owner, turned off with
/// `enabled: false`, or named twice are left out; so is every default after
/// the first.
pub(crate) fn parse_slack_routes(yaml: &serde_yaml::Value) -> Vec<SlackRoute> {
    let Some(section) = yaml.get("slack_asks") else {
        return Vec::new();
    };
    if section.get("enabled").and_then(|v| v.as_bool()) == Some(false) {
        return Vec::new();
    }
    let Some(list) = section.get("routes").and_then(|v| v.as_sequence()) else {
        return Vec::new();
    };
    let mut routes: Vec<SlackRoute> = Vec::new();
    for entry in list {
        if entry.get("enabled").and_then(|v| v.as_bool()) == Some(false) {
            continue;
        }
        let field = |name: &str| {
            entry
                .get(name)
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let patterns = |name: &str| -> Vec<String> {
            match entry.get(name) {
                Some(serde_yaml::Value::String(one)) => vec![one.trim().to_string()],
                Some(serde_yaml::Value::Sequence(list)) => list.iter().filter_map(|v| v.as_str()).map(|v| v.trim().to_string()).collect(),
                _ => Vec::new(),
            }
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect()
        };
        let (Some(name), Some(profile), Some(channel), Some(owner)) = (field("name"), field("profile"), field("channel"), field("owner")) else {
            continue;
        };
        if routes.iter().any(|r| r.name == name) {
            continue;
        }
        let default = entry.get("default").and_then(|v| v.as_bool()) == Some(true) && !routes.iter().any(|r| r.default);
        // Each `people:` name with its Slack id and GitHub login: the value
        // is the id, or a mapping of `slack:` and `github:`.
        let text = |v: Option<&serde_yaml::Value>| v.and_then(|v| v.as_str()).map(|t| t.trim().to_string());
        let listed: Vec<(String, Option<String>, Option<String>)> = entry
            .get("people")
            .and_then(|v| v.as_mapping())
            .into_iter()
            .flatten()
            .filter_map(|(name, value)| {
                let name = name.as_str()?.trim().to_string();
                Some(match value.as_mapping() {
                    Some(m) => (name, text(m.get("slack")), text(m.get("github")).filter(|g| is_github_login(g))),
                    None => (name, text(Some(value)), None),
                })
            })
            .filter(|(name, _, _)| !name.is_empty())
            .collect();
        routes.push(SlackRoute {
            workspace: field("workspace").unwrap_or_else(|| name.clone()),
            name,
            profile,
            channel,
            channel_name: field("channel_name").map(|c| c.trim_start_matches('#').to_string()),
            owner,
            default,
            permission_dialogs: entry.get("permission_dialogs").or(section.get("permission_dialogs")).and_then(|v| v.as_bool()) == Some(true),
            // Anything but `away` posts at once: an ask nobody sees is worse
            // than one seen twice.
            when: match entry.get("when").or(section.get("when")).and_then(|v| v.as_str()).map(str::trim) {
                Some("away") => SlackWhen::Away,
                _ => SlackWhen::Always,
            },
            away_after: entry
                .get("away_after")
                .or(section.get("away_after"))
                .and_then(|v| v.as_u64())
                .filter(|m| (1..=24 * 60).contains(m))
                .unwrap_or(AWAY_AFTER_MINUTES),
            efforts: patterns("efforts"),
            repos: patterns("repos"),
            directories: patterns("directories").into_iter().map(|d| expand_path(&d).to_string_lossy().to_string()).collect(),
            names: patterns("names"),
            people: listed
                .iter()
                .filter(|(_, id, _)| id.as_deref().is_some_and(is_slack_user))
                .map(|(name, id, github)| SlackPerson { name: name.clone(), id: id.clone().unwrap_or_default(), github: github.clone() })
                .collect(),
            invalid_people: listed.iter().filter(|(_, id, _)| !id.as_deref().is_some_and(is_slack_user)).map(|(name, _, _)| name.clone()).collect(),
            remind: parse_remind(entry.get("remind"), section.get("remind")),
            requests: parse_requests(entry.get("requests")).ok().flatten(),
            invalid_requests: parse_requests(entry.get("requests")).err(),
            follow_ups: SlackFollowUps::parse(entry.get("follow_ups").or(section.get("follow_ups"))).unwrap_or_default(),
            invalid_follow_ups: SlackFollowUps::parse(entry.get("follow_ups").or(section.get("follow_ups"))).err(),
        });
    }
    routes
}

/// A chat channel the user shares with other people's agents, from the
/// `relays:` list in `config.yaml`. One session, the relay, reads and posts
/// in it for every session; see the twapp skill.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Relay {
    pub name: String,
    /// The chat service, such as `slack`.
    pub service: String,
    /// The workspace the channel belongs to (a Slack team id or domain),
    /// since a channel id is unique only within its workspace.
    pub workspace: String,
    pub channel: String,
    /// The identity the relay posts as, such as the user's bot.
    pub post_as: Option<String>,
    /// How to read and post in this channel with the user's own tools.
    pub instructions: Option<String>,
}

/// The `relays:` list of `config.yaml`. Entries missing a name, workspace or
/// channel are left out.
pub fn get_relays() -> Vec<Relay> {
    let Ok(content) = std::fs::read_to_string(config_file()) else {
        return Vec::new();
    };
    let Ok(yaml) = serde_yaml::from_str::<serde_yaml::Value>(&content) else {
        return Vec::new();
    };
    parse_relays(&yaml)
}

fn parse_relays(yaml: &serde_yaml::Value) -> Vec<Relay> {
    let Some(list) = yaml.get("relays").and_then(|v| v.as_sequence()) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|entry| {
            let field = |name: &str| {
                entry
                    .get(name)
                    .and_then(|value| value.as_str())
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
            };
            Some(Relay {
                name: field("name")?,
                service: field("service").unwrap_or_else(|| "slack".to_string()),
                workspace: field("workspace")?,
                channel: field("channel")?,
                post_as: field("post_as"),
                instructions: field("instructions"),
            })
        })
        .collect()
}

pub fn get_agent_provider_preference() -> AgentProvider {
    let path = config_file();
    if !path.exists() {
        return AgentProvider::Claude;
    }
    if let Ok(content) = std::fs::read_to_string(&path) {
        if let Ok(yaml) = serde_yaml::from_str::<serde_yaml::Value>(&content) {
            if let Some(provider) = yaml.get("agent_provider").and_then(|v| v.as_str()) {
                return AgentProvider::parse(provider).unwrap_or(AgentProvider::Claude);
            }
        }
    }
    AgentProvider::Claude
}

pub fn get_configured_agent_providers() -> Vec<AgentProvider> {
    GlobalConfig::load()
        .map(|config| config.agent_providers)
        .unwrap_or_else(|_| vec![AgentProvider::Claude])
}

/// Find `provider`'s command, re-reading PATH from an interactive shell before
/// concluding it is absent.
///
/// twapp does not run the harness itself: it writes the command into a
/// terminal whose shell resolves it. That shell reads startup files the PATH
/// twapp starts with may not reflect, so a first miss means "ask the shell
/// again", not "not installed".
pub fn locate_agent_provider_binary(provider: AgentProvider) -> Option<PathBuf> {
    if let Some(found) = find_agent_provider_binary(provider) {
        return Some(found);
    }
    crate::gui::shell_env::refresh_path().ok()?;
    find_agent_provider_binary(provider)
}

pub fn find_agent_provider_binary(provider: AgentProvider) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        for binary in provider.binaries() {
            let candidate = directory.join(binary);
            if candidate
                .metadata()
                .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
            {
                return Some(candidate);
            }
        }
    }
    None
}

fn normalize_agent_providers(
    configured: Option<Vec<AgentProvider>>,
    fallback: AgentProvider,
) -> Vec<AgentProvider> {
    let mut providers = Vec::new();
    for provider in configured.unwrap_or_else(|| vec![fallback]) {
        if !providers.contains(&provider) {
            providers.push(provider);
        }
    }
    if providers.is_empty() {
        providers.push(fallback);
    }
    providers
}

pub fn set_agent_provider_preference(provider: AgentProvider) -> Result<(), String> {
    let path = config_file();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let mut yaml = if path.exists() {
        let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        parse_for_update(&path, &content)?
    } else {
        serde_yaml::Value::Mapping(serde_yaml::Mapping::new())
    };

    if let serde_yaml::Value::Mapping(ref mut map) = yaml {
        map.insert(
            serde_yaml::Value::String("agent_provider".to_string()),
            serde_yaml::Value::String(provider.to_string()),
        );
    }

    super::fsutil::write_atomic(&path, serde_yaml::to_string(&yaml).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

pub fn set_session_color_preference(mode: &str) -> Result<(), String> {
    let path = config_file();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let mut yaml = if path.exists() {
        let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        parse_for_update(&path, &content)?
    } else {
        serde_yaml::Value::Mapping(serde_yaml::Mapping::new())
    };

    if let serde_yaml::Value::Mapping(ref mut map) = yaml {
        map.insert(
            serde_yaml::Value::String("session_color".to_string()),
            serde_yaml::Value::String(mode.to_string()),
        );
    }

    super::fsutil::write_atomic(&path, serde_yaml::to_string(&yaml).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

pub fn save_global_config(
    work_directory: Option<String>,
    jira_project: Option<String>,
    github_repo: Option<String>,
    agent_provider: Option<String>,
    agent_providers: Option<Vec<String>>,
) -> Result<(), String> {
    let path = config_file();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let mut yaml = if path.exists() {
        let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        parse_for_update(&path, &content)?
    } else {
        serde_yaml::Value::Mapping(serde_yaml::Mapping::new())
    };

    if let serde_yaml::Value::Mapping(ref mut map) = yaml {
        let defaults = map
            .entry(serde_yaml::Value::String("defaults".to_string()))
            .or_insert(serde_yaml::Value::Mapping(serde_yaml::Mapping::new()));
        if let serde_yaml::Value::Mapping(ref mut dmap) = defaults {
            if let Some(wd) = work_directory {
                dmap.insert(
                    serde_yaml::Value::String("work_directory".to_string()),
                    serde_yaml::Value::String(wd),
                );
            }
            if let Some(jp) = jira_project {
                dmap.insert(
                    serde_yaml::Value::String("jira_project".to_string()),
                    if jp.is_empty() { serde_yaml::Value::Null } else { serde_yaml::Value::String(jp) },
                );
            }
            if let Some(gr) = github_repo {
                dmap.insert(
                    serde_yaml::Value::String("github_repo".to_string()),
                    if gr.is_empty() { serde_yaml::Value::Null } else { serde_yaml::Value::String(gr) },
                );
            }
            if let Some(provider) = agent_provider {
                dmap.insert(
                    serde_yaml::Value::String("agent_provider".to_string()),
                    serde_yaml::Value::String(provider),
                );
            }
            if let Some(providers) = agent_providers {
                let parsed = providers
                    .iter()
                    .map(|provider| {
                        AgentProvider::parse(provider)
                            .ok_or_else(|| format!("Unknown agent harness: {}", provider))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                if parsed.is_empty() {
                    return Err("Configure at least one agent harness".to_string());
                }
                dmap.insert(
                    serde_yaml::Value::String("agent_providers".to_string()),
                    serde_yaml::to_value(parsed).map_err(|e| e.to_string())?,
                );
            }
        }
    }

    super::fsutil::write_atomic(&path, serde_yaml::to_string(&yaml).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

impl GlobalConfig {
    pub fn load() -> Result<Self, String> {
        let path = config_file();

        if !path.exists() {
            return Ok(Self {
                work_directory: home_dir().join("Dev"),
                jira_project: None,
                jira_issue_type: None,
                jira_base_url: None,
                github_repo: None,
                agent_provider: AgentProvider::Claude,
                agent_providers: vec![AgentProvider::Claude],
            });
        }

        let content = std::fs::read_to_string(&path)
            .map_err(|e| format!("Failed to read {}: {}", path.display(), e))?;
        let yaml: ConfigYaml = serde_yaml::from_str(&content)
            .map_err(|e| format!("Failed to parse {}: {}", path.display(), e))?;

        let defaults = yaml.defaults.unwrap_or(ConfigDefaults {
            work_directory: None,
            jira_project: None,
            jira_issue_type: None,
            jira_base_url: None,
            github_repo: None,
            agent_provider: None,
            agent_providers: None,
        });

        let work_directory = defaults
            .work_directory
            .map(|p| expand_path(&p))
            .unwrap_or_else(|| home_dir().join("Dev"));

        let agent_provider = defaults.agent_provider.unwrap_or(AgentProvider::Claude);
        let agent_providers = normalize_agent_providers(defaults.agent_providers, agent_provider);

        Ok(Self {
            work_directory,
            jira_project: defaults.jira_project,
            jira_issue_type: defaults.jira_issue_type,
            jira_base_url: defaults
                .jira_base_url
                .map(|url| url.trim().to_string())
                .filter(|url| !url.is_empty()),
            github_repo: defaults.github_repo,
            agent_provider,
            agent_providers,
        })
    }
}

#[cfg(test)]
mod agent_provider_tests {
    use super::*;

    #[test]
    fn waking_after_a_restart_is_automatic_unless_set() {
        for (yaml, expected) in [
            ("theme: dark", Some(WakeAfterRestart::Auto)),
            ("", Some(WakeAfterRestart::Auto)),
            ("restart:\n  wake_sessions: auto", Some(WakeAfterRestart::Auto)),
            ("restart:\n  wake_sessions: ask", Some(WakeAfterRestart::Ask)),
            ("restart:\n  wake_sessions: Off", Some(WakeAfterRestart::Off)),
            ("restart:\n  wake_sessions: false", Some(WakeAfterRestart::Off)),
            ("restart:\n  wake_sessions: sometimes", None),
            ("restart: [", None),
        ] {
            assert_eq!(wake_after_restart_in(yaml).ok(), expected, "{}", yaml);
        }
    }

    #[test]
    fn disk_and_pacing_settings_are_whole_numbers() {
        for (yaml, expected) in [
            ("restart:\n  min_free_disk: 60", Some(60)),
            ("restart:\n  min_free_disk: 0", Some(0)),
            ("restart:\n  wake_pause: 10", Some(7)),
            ("", Some(7)),
            ("restart:\n  min_free_disk: -1", None),
            ("restart:\n  min_free_disk: 40GB", None),
            ("restart:\n  min_free_disk: 100001", None),
            ("restart: [", None),
        ] {
            assert_eq!(number_in(yaml, "restart", "min_free_disk", 7, 100_000).ok(), expected, "{}", yaml);
        }
        assert_eq!(number_in("disk:\n  warn_below: 120", "disk", "warn_below", 80, 100_000), Ok(120));
    }

    #[test]
    fn the_memory_a_wake_waits_for_is_a_percentage() {
        for (yaml, expected) in [
            ("restart:\n  min_free_memory: 40", Some(40)),
            ("restart:\n  min_free_memory: 0", Some(0)),
            ("restart:\n  wake_sessions: auto", Some(DEFAULT_MIN_FREE_MEMORY)),
            ("", Some(DEFAULT_MIN_FREE_MEMORY)),
            ("restart:\n  min_free_memory: 101", None),
            ("restart:\n  min_free_memory: 25%", None),
            ("restart:\n  min_free_memory: 0.25", None),
            ("restart: [", None),
        ] {
            assert_eq!(min_free_memory_in(yaml).ok(), expected, "{}", yaml);
        }
    }

    #[test]
    fn configured_harnesses_are_deduplicated_without_reordering() {
        let providers = normalize_agent_providers(
            Some(vec![
                AgentProvider::Codex,
                AgentProvider::Claude,
                AgentProvider::Codex,
            ]),
            AgentProvider::Claude,
        );

        assert_eq!(
            providers,
            vec![AgentProvider::Codex, AgentProvider::Claude]
        );
    }

    #[test]
    fn empty_harness_config_falls_back_to_legacy_provider() {
        assert_eq!(
            normalize_agent_providers(Some(Vec::new()), AgentProvider::Codex),
            vec![AgentProvider::Codex]
        );
    }
}

#[cfg(test)]
mod copy_on_select_tests {
    use super::parse_copy_on_select;

    #[test]
    fn on_unless_the_config_turns_it_off() {
        assert!(parse_copy_on_select(""));
        assert!(parse_copy_on_select("theme: dark\n"));
        assert!(parse_copy_on_select("copy_on_select: true\n"));
        assert!(!parse_copy_on_select("copy_on_select: false\n"));
    }

    #[test]
    fn a_value_that_is_not_a_boolean_or_a_broken_file_keeps_it_on() {
        assert!(parse_copy_on_select("copy_on_select: sometimes\n"));
        assert!(parse_copy_on_select("theme: [broken"));
    }
}

#[cfg(test)]
mod summaries_settings_tests {
    use super::parse_summaries_settings;

    #[test]
    fn reads_provider_and_model_from_the_summaries_block() {
        let yaml = serde_yaml::from_str("summaries:\n  provider: codex\n  model: fast\n").unwrap();
        assert_eq!(
            parse_summaries_settings(&yaml),
            (Some("codex".to_string()), Some("fast".to_string()))
        );
    }

    #[test]
    fn a_missing_or_blank_block_leaves_both_unset() {
        let yaml = serde_yaml::from_str("theme: dark\n").unwrap();
        assert_eq!(parse_summaries_settings(&yaml), (None, None));
        let yaml = serde_yaml::from_str("summaries:\n  provider: \"  \"\n").unwrap();
        assert_eq!(parse_summaries_settings(&yaml), (None, None));
    }
}

#[cfg(test)]
mod update_tests {
    use super::*;

    #[test]
    fn a_config_that_does_not_parse_is_not_replaced() {
        let path = Path::new("/tmp/config.yaml");
        assert!(parse_for_update(path, "work_directory: ~/Dev\ntheme: [broken").is_err());
        assert!(parse_for_update(path, "   \n").unwrap().is_mapping());
        assert!(parse_for_update(path, "theme: dark\n").unwrap().is_mapping());
    }
}

#[cfg(test)]
mod slack_routes_tests {
    use super::parse_slack_routes;

    fn parse(text: &str) -> Vec<super::SlackRoute> {
        parse_slack_routes(&serde_yaml::from_str(text).unwrap())
    }

    #[test]
    fn reads_each_route_with_its_patterns() {
        let routes = parse(
            "slack_asks:\n  routes:\n    - name: studio\n      workspace: Studio\n      profile: studio\n      channel: C0123\n      channel_name: '#decisions'\n      owner: U0456\n      repos: [owner/app, tool-cli]\n      efforts: Studio*\n      directories: ['~/Dev/studio*']\n    - name: personal\n      default: true\n      profile: me\n      channel: C0789\n      owner: U0999\n",
        );
        assert_eq!(routes.len(), 2);
        assert_eq!(routes[0].label(), "Studio #decisions");
        assert_eq!(routes[0].repos, vec!["owner/app", "tool-cli"]);
        assert_eq!(routes[0].efforts, vec!["Studio*"]);
        assert!(routes[0].directories[0].ends_with("/Dev/studio*") && !routes[0].directories[0].starts_with('~'));
        assert!(!routes[0].default && routes[1].default);
        assert_eq!(routes[1].label(), "personal #C0789");
    }

    #[test]
    fn permission_dialogs_are_off_until_the_section_or_the_route_turns_them_on() {
        let of = |section: &str, route: &str| parse(&format!("slack_asks:\n{}  routes:\n    - name: a\n      profile: p\n      channel: C1\n      owner: U1\n{}", section, route))[0].permission_dialogs;
        assert!(!of("", ""));
        assert!(of("  permission_dialogs: true\n", ""));
        assert!(!of("  permission_dialogs: true\n", "      permission_dialogs: false\n"));
        assert!(of("", "      permission_dialogs: true\n"));
    }

    #[test]
    fn asks_are_posted_at_once_unless_the_section_or_the_route_says_away() {
        use super::SlackWhen::{Always, Away};
        let of = |section: &str, route: &str| {
            let route = parse(&format!("slack_asks:\n{}  routes:\n    - name: a\n      profile: p\n      channel: C1\n      owner: U1\n{}", section, route)).remove(0);
            (route.when, route.away_after)
        };
        assert_eq!(of("", ""), (Always, 5));
        assert_eq!(of("  when: away\n", ""), (Away, 5));
        assert_eq!(of("  when: away\n  away_after: 10\n", ""), (Away, 10));
        assert_eq!(of("  when: away\n", "      when: always\n"), (Always, 5));
        assert_eq!(of("", "      when: away\n      away_after: 2\n"), (Away, 2));
        for wrong in ["  when: sometimes\n", "  when: true\n"] {
            assert_eq!(of(wrong, "").0, Always, "{}", wrong);
        }
        assert_eq!(of("  away_after: 0\n", "").1, 5);
        assert_eq!(of("  away_after: soon\n", "").1, 5);
    }

    #[test]
    fn a_route_reminds_after_three_hours_daily_three_times_outside_the_night_unless_told_otherwise() {
        let of = |section: &str, route: &str| parse(&format!("slack_asks:\n{}  routes:\n    - name: a\n      profile: p\n      channel: C1\n      owner: U1\n{}", section, route)).remove(0).remind;
        let t = |h, m| chrono::NaiveTime::from_hms_opt(h, m, 0).unwrap();
        let default = of("", "").unwrap();
        assert_eq!((default.after_minutes, default.every_minutes, default.times, default.quiet), (180, 1440, 3, Some((t(22, 0), t(8, 0)))));
        assert!(default.quiet_at(t(23, 30)) && default.quiet_at(t(7, 59)) && !default.quiet_at(t(8, 0)) && !default.quiet_at(t(21, 59)));
        assert_eq!(of("  remind: false\n", ""), None);
        assert_eq!(of("", "      remind: false\n"), None);
        assert!(of("  remind: false\n", "      remind:\n        after: 1\n").is_some(), "a route's own settings turn it on");
        let set = of("  remind:\n    after: 0.5\n    times: 5\n", "      remind:\n        every: 6\n        quiet: 13:00-14:00\n").unwrap();
        assert_eq!((set.after_minutes, set.every_minutes, set.times, set.quiet), (30, 360, 5, Some((t(13, 0), t(14, 0)))));
        assert!(set.quiet_at(t(13, 30)) && !set.quiet_at(t(14, 0)));
        assert_eq!(of("", "      remind:\n        quiet: false\n").unwrap().quiet, None);
        let wrong = of("", "      remind:\n        after: soon\n        times: 0\n        quiet: late\n").unwrap();
        assert_eq!(wrong, default, "what does not parse keeps the default");
    }

    #[test]
    fn follow_ups_are_separate_posts_unless_a_route_or_the_section_says_otherwise() {
        use super::SlackFollowUps::*;
        let of = |section: &str, route: &str| parse(&format!("slack_asks:\n{}  routes:\n    - name: a\n      profile: p\n      channel: C1\n      owner: U1\n{}", section, route)).remove(0).follow_ups;
        assert_eq!(of("", ""), Separate);
        assert_eq!(of("", "      follow_ups: approvals\n"), Approvals);
        assert_eq!(of("  follow_ups: all\n", ""), All);
        assert_eq!(of("  follow_ups: all\n", "      follow_ups: separate\n"), Separate);
        assert_eq!(of("", "      follow_ups: threads\n"), Separate, "anything else is the default");
        let invalid = |route: &str| parse(&format!("slack_asks:\n  routes:\n    - name: a\n      profile: p\n      channel: C1\n      owner: U1\n{}", route)).remove(0).invalid_follow_ups;
        assert_eq!(invalid("      follow_ups: approval\n").as_deref(), Some("approval"));
        assert_eq!(invalid("      follow_ups: true\n").as_deref(), Some("true"));
        assert_eq!(invalid("      follow_ups: all\n"), None);
        assert_eq!(invalid(""), None);
        let shown = serde_json::to_value(parse("slack_asks:\n  routes:\n    - name: a\n      profile: p\n      channel: C1\n      owner: U1\n      follow_ups: approval\n").remove(0)).unwrap();
        assert_eq!(shown["follow_ups"], "separate", "the JSON of `twapp slack status` carries it");
        assert_eq!(shown["invalid_follow_ups"], "approval");
    }

    #[test]
    fn a_route_takes_a_requests_channel_by_id_or_with_its_name_and_model() {
        let of = |route: &str| parse(&format!("slack_asks:\n  routes:\n    - name: a\n      profile: p\n      channel: C1\n      owner: U1\n{}", route)).remove(0).requests;
        assert_eq!(of(""), None);
        assert_eq!(of("      requests: C0REQ00001\n"), Some(super::SlackRequests { channel: "C0REQ00001".into(), channel_name: None, model: None }));
        assert_eq!(
            of("      requests:\n        channel: ' G0REQ00001 '\n        channel_name: '#work-requests'\n        model: opus\n"),
            Some(super::SlackRequests { channel: "G0REQ00001".into(), channel_name: Some("work-requests".into()), model: Some("opus".into()) })
        );
        assert_eq!(of("      requests: work-requests\n"), None, "a name is no channel id");
        assert_eq!(of("      requests:\n        channel_name: work-requests\n"), None);
        assert_eq!(of("      requests: true\n"), None);
        let invalid = |route: &str| parse(&format!("slack_asks:\n  routes:\n    - name: a\n      profile: p\n      channel: C1\n      owner: U1\n{}", route)).remove(0).invalid_requests;
        assert_eq!(invalid("      requests: work-requests\n").as_deref(), Some("work-requests"), "kept as written, to say why");
        assert_eq!(invalid("      requests:\n        channel_name: work-requests\n").as_deref(), Some("channel_name: work-requests"));
        assert_eq!(invalid("      requests: C0REQ00001\n"), None);
        assert_eq!(invalid(""), None);
    }

    #[test]
    fn a_route_lists_the_people_an_item_may_ask_by_name() {
        let route = parse("slack_asks:\n  routes:\n    - name: a\n      profile: p\n      channel: C1\n      owner: U1\n      people:\n        Dana: U0DANA0001\n        Sam Lee: ' W0SAM00001 '\n        nobody: someone\n        empty: ''\n").remove(0);
        assert_eq!(
            route.people,
            vec![super::SlackPerson { name: "Dana".into(), id: "U0DANA0001".into(), github: None }, super::SlackPerson { name: "Sam Lee".into(), id: "W0SAM00001".into(), github: None }],
            "an entry whose value is not a Slack user id is left out"
        );
        assert_eq!(route.person("dana").map(|p| p.id.as_str()), Some("U0DANA0001"), "a name in any case");
        assert_eq!(route.person("W0SAM00001").map(|p| p.name.as_str()), Some("Sam Lee"), "or the id listed");
        assert_eq!(route.person("U0OTHER001"), None, "an id not listed is nobody");
        assert_eq!(route.person("nobody"), None);
        assert_eq!(route.invalid_people, vec!["nobody", "empty"], "kept by name, so --ask can say why");
        assert!(parse("slack_asks:\n  routes:\n    - name: a\n      profile: p\n      channel: C1\n      owner: U1\n")[0].people.is_empty());
    }

    #[test]
    fn a_person_may_name_their_github_login() {
        let route = parse("slack_asks:\n  routes:\n    - name: a\n      profile: p\n      channel: C1\n      owner: U1\n      people:\n        Dana: { slack: U0DANA0001, github: ' Dana-GH ' }\n        Sam: U0SAM00001\n        Lee: { github: lee }\n        Kim: { slack: U0KIM00001, github: 'not a login' }\n").remove(0);
        assert_eq!(
            route.people,
            vec![
                super::SlackPerson { name: "Dana".into(), id: "U0DANA0001".into(), github: Some("Dana-GH".into()) },
                super::SlackPerson { name: "Sam".into(), id: "U0SAM00001".into(), github: None },
                super::SlackPerson { name: "Kim".into(), id: "U0KIM00001".into(), github: None },
            ],
            "the short form stays valid, and a login GitHub could not hold is dropped"
        );
        assert_eq!(route.invalid_people, vec!["Lee"], "without a Slack id nobody can be asked");
        assert_eq!(route.by_github("dana-gh").map(|p| p.name.as_str()), Some("Dana"), "GitHub logins ignore case");
        assert_eq!(route.by_github("sam"), None);
    }

    #[test]
    fn leaves_out_routes_that_are_off_incomplete_or_repeated() {
        let route = "      profile: p\n      channel: C1\n      owner: U1\n";
        let text = format!(
            "slack_asks:\n  routes:\n    - name: a\n      default: true\n{r}    - name: a\n{r}    - name: b\n      default: true\n{r}    - name: c\n      enabled: false\n{r}    - name: d\n      profile: p\n      channel: C1\n",
            r = route
        );
        let routes = parse(&text);
        assert_eq!(routes.iter().map(|r| (r.name.as_str(), r.default)).collect::<Vec<_>>(), vec![("a", true), ("b", false)]);
        assert!(parse(&format!("slack_asks:\n  enabled: false\n  routes:\n    - name: a\n{}", route)).is_empty());
        assert!(parse("theme: dark\n").is_empty());
    }
}

#[cfg(test)]
mod relays_tests {
    use super::parse_relays;

    #[test]
    fn reads_each_relay_and_defaults_the_service_to_slack() {
        let yaml = serde_yaml::from_str(
            "relays:\n  - name: agents\n    workspace: T0123\n    channel: C0456\n    post_as: my-bot\n  - name: other\n    service: slack\n    workspace: example.slack.com\n    channel: C0789\n    instructions: post with the bot token\n",
        )
        .unwrap();
        let relays = parse_relays(&yaml);
        assert_eq!(relays.len(), 2);
        assert_eq!(relays[0].service, "slack");
        assert_eq!(relays[0].post_as.as_deref(), Some("my-bot"));
        assert_eq!(relays[1].workspace, "example.slack.com");
        assert_eq!(relays[1].instructions.as_deref(), Some("post with the bot token"));
    }

    #[test]
    fn an_entry_without_a_workspace_or_channel_is_left_out() {
        let yaml = serde_yaml::from_str(
            "relays:\n  - name: agents\n    channel: C0456\n  - name: other\n    workspace: T0123\n",
        )
        .unwrap();
        assert!(parse_relays(&yaml).is_empty());
        assert!(parse_relays(&serde_yaml::from_str("theme: dark\n").unwrap()).is_empty());
    }
}

/// Appearance options scoped to twapp's agent terminals.
#[derive(Default, Clone, Copy)]
pub struct TerminalOptions {
    pub native_footer: bool,
    pub codex_inline: bool,
}

pub fn terminal_options() -> TerminalOptions {
    let yaml = std::fs::read_to_string(config_file())
        .ok()
        .and_then(|s| serde_yaml::from_str::<serde_yaml::Value>(&s).ok())
        .unwrap_or_default();
    TerminalOptions {
        native_footer: yaml["native_footer"].as_bool().unwrap_or(false),
        codex_inline: yaml["codex_inline"].as_bool().unwrap_or(false),
    }
}
