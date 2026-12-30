pub mod app_bundle;
pub mod archive;
pub mod approvals;
pub mod asks;
pub mod blockers;
pub mod who;
pub mod yaks;
pub mod config;
pub mod disk;
pub mod fsutil;
pub mod group;
pub mod footer;
pub mod fork;
pub mod harness;
pub mod hub_link;
pub mod last_active;
pub mod models;
pub mod migration;
pub mod notes;
pub mod on_github;
pub mod owed;
pub mod permissions;
pub mod presence;
mod progress;
pub mod pulls;
pub mod quick;
pub mod relay;
pub mod remote_control;
pub mod reviewers;
pub mod reports;
pub mod retired;
pub mod session;
pub mod session_attribution;
pub mod slack;
pub mod theme;
pub mod ticket;
pub mod ticket_history;
pub mod transcript;
pub mod watch;

use clap::Subcommand;
use session::{
    build_antigravity_run_command, build_claude_run_command, build_codex_run_command,
    shell_escape_single, AgentProvider,
};

/// The help after `suspend`, `close` and `archive`: what each leaves behind.
const STOPPING: &str = "Three ways to stop a session:\n  twapp suspend   Stops its agent. It stays in the window with its asks and blockers; opening it or twapp wake resumes it.\n  twapp close     Stops it and removes it from the window. Its files stay; twapp resume or twapp wake brings it back.\n  twapp archive   Closes it and keeps a copy of its conversation in the session directory.\n\nTo free memory, suspend.";

#[derive(Subcommand, Debug)]
pub enum RemoteControlCommand {
    /// List the running Claude sessions that have or had Remote Control on. Run it before a login change to see which will lose it
    List {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Turn Remote Control back on in the sessions that lost it to a login change
    #[command(after_help = "It types /remote-control and Enter in each session, one at a time, and waits for Claude Code to report it connected. A session is skipped, with the reason, unless a login change ended its Remote Control, its turn has ended, no dialog is open and nothing is typed at its prompt. One whose agent was restarted since the login change is restored only when named with --dir. If /remote-control opens a dialog, the run stops there for the user to answer it. The sessions get new links, which belong to the account signed in now; the old links stay dead.\n\nExit code 0 when every session listed was restored (or would be) or none lost it, 2 when some were skipped, 1 when one did not confirm or the window did not answer.\n\nExamples:\n  twapp remote-control restore --dry-run\n  twapp remote-control restore --dir ~/work/ABC-12 --dir ~/work/ABC-13")]
    Restore {
        /// Session directory, repeatable (default: every session that lost it)
        #[arg(long, value_name = "DIR", num_args = 1..)]
        dir: Vec<String>,
        /// Say what would happen and type nothing
        #[arg(long)]
        dry_run: bool,
        /// Seconds to wait for each session to report itself connected
        #[arg(long, default_value_t = 45, value_name = "SECONDS")]
        timeout: u64,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Start a new work session
    #[command(after_help = "Examples:\n  twapp work ABC-1234                                    Start fresh session\n  twapp work ABC-1234 --background                       Start it without switching to it\n  twapp work --name \"research\"                           Start session without a ticket\n  twapp work --name research --model sonnet              Pin the session to a specific model\n  twapp work ABC-5678 -s abc123 --claude-cwd /old/dir    Fork existing session to new ticket")]
    Work {
        /// Ticket ID (e.g. ABC-1234, 1234, owner/repo#123)
        ticket: Option<String>,
        /// Custom session name (required if no ticket)
        #[arg(long, short = 'n')]
        name: Option<String>,
        /// Override the selected harness startup command
        #[arg(long)]
        run: Option<String>,
        /// Model name passed through to the provider CLI (Claude: `--model`,
        /// Codex: `-c model='<name>'`, Antigravity: `--model`). Use up to 256
        /// bytes without control characters. The provider checks availability.
        #[arg(long)]
        model: Option<String>,
        /// Harness to use for this session. When omitted, interactive launches
        /// ask if more than one harness is configured.
        #[arg(long)]
        provider: Option<AgentProvider>,
        /// Force GitHub issue lookup
        #[arg(long, short = 'g')]
        github: bool,
        /// Fork from an existing Claude session (carries context, gets new ID)
        #[arg(long, short = 's')]
        session_id: Option<String>,
        /// Directory where the original session was started
        #[arg(long)]
        claude_cwd: Option<String>,
        /// Use Chrome instead of Claude desktop
        #[arg(long)]
        chrome: bool,
        /// Start the session without switching the window to it or bringing
        /// the window forward
        #[arg(long)]
        background: bool,
        /// Start a quick task: a session for one small piece of work, which
        /// leaves the window once its agent runs `twapp done`
        #[arg(long)]
        quick: bool,
        /// The agent's first message: what to do, who asked, links. Claude
        /// and Codex start on it; another harness gets it typed to send.
        #[arg(long, allow_hyphen_values = true)]
        brief: Option<String>,
        /// Do not list the new session under the session running this
        /// command: its work is not part of that session's
        #[arg(long)]
        separate: bool,
        /// Name the larger effort the new session and the one running this
        /// command both serve, in at most 40 characters; an effort that
        /// session is already in is kept. With --separate, or outside a
        /// session, it names the new session's own effort
        #[arg(long)]
        effort: Option<String>,
        /// Start one of this session's open follow-ups: its title names the
        /// session, its context is the brief, and its size decides the rest
        /// (quick: a quick task; effort: its own effort, separate, told it
        /// may start sessions; regular or none: a session listed under this
        /// one). The follow-up is marked done.
        #[arg(long, value_name = "ID", conflicts_with_all = ["ticket", "name", "quick", "brief", "session_id", "run"])]
        followup: Option<String>,
    },
    /// Resume session in current directory
    #[command(after_help = "Examples:\n  twapp resume              Continue where you left off\n  twapp resume --fork       New session with context from current one\n  twapp resume --fork --provider codex  Copy into another harness")]
    Resume {
        /// Fork into a new session (keeps context, new session ID)
        #[arg(long)]
        fork: bool,
        /// Fork into this harness, leaving the original session available
        #[arg(long, requires = "fork")]
        provider: Option<AgentProvider>,
    },
    /// Show the sessions open in the twapp window and what each is doing
    Status {
        /// Print the window's session list as JSON
        #[arg(long)]
        json: bool,
    },

    /// List all sessions
    Sessions {
        /// Directory to scan (default: configured work_directory)
        path: Option<String>,
    },
    /// Link or create tickets
    Ticket {
        #[command(subcommand)]
        command: TicketCommands,
    },
    /// Manage session notes
    Note {
        #[command(subcommand)]
        command: NoteCommands,
    },
    /// A decision only the user can make, which the session's work waits on
    Decision {
        #[command(subcommand)]
        command: asks::AskCommands,
    },
    /// The user's approval of one exact command, which twapp then runs
    Approval {
        #[command(subcommand)]
        command: approvals::ApprovalCommands,
    },
    /// Claude Code's PermissionRequest hook: asks about a dialog in Slack
    #[command(hide = true)]
    PermissionHook,
    #[command(hide = true)]
    PromptFooter,
    /// Something only the user can do: run a command, approve, delete a secret
    Action {
        #[command(subcommand)]
        command: asks::AskCommands,
    },
    /// Work noticed outside the session's scope, for later or another session
    Followup {
        #[command(subcommand)]
        command: asks::AskCommands,
    },
    /// Track what the session waits on outside itself (a vendor ticket, an
    /// email, a review), with an optional command that shows its state
    #[command(after_help = "Examples:\n  twapp blocker add \"Vendor reply on case 4411\" --party Vendor --kind ticket --ref 4411 \\\n      --check \"vendor-cli cases view 4411 --field status\"\n  twapp blocker add \"Vendor reply on case 4411\" --party Vendor --kind ticket --watch vendor-case:4411\n  twapp blocker list\n  twapp blocker check\n  twapp blocker resolve 3f2a\n\nA check command prints the blocker's state, and only that: the window flags the\nblocker when the output changes, so timestamps or counters in it read as updates.\nThe window runs a check on its own only after you approve that command there.\n\n--watch follows an item through a source (twapp watch sources) instead: one poll\nserves every blocker watching it, and the update carries what changed.")]
    Blocker {
        #[command(subcommand)]
        command: BlockerCommands,
    },
    /// Pull requests the session works on, found in its transcript
    Pr {
        #[command(subcommand)]
        command: PrCommands,
    },
    /// Which sessions work on a pull request, a ticket or a repository, and how to message them. For a pull request or a ticket this includes closed sessions that worked on it
    Who {
        /// Pull request URLs, ticket keys (ABC-123) or repositories (owner/repo)
        #[arg(required = true)]
        refs: Vec<String>,
        /// For a repository, include merged and closed pull requests
        #[arg(long)]
        all: bool,
        /// Print JSON
        #[arg(long)]
        json: bool,
        /// The session asking (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Free disk space, the thresholds the window warns and holds waking at, and what the disk guard last freed
    #[command(after_help = "Exit code 1 when free space is under the warning threshold (disk.warn_below in config.yaml), or with --need when writing that much would leave it under.\n\nExamples:\n  twapp disk\n  twapp disk --need 50     # before a render or build that writes about 50 GB")]
    Disk {
        /// GB the work about to start will write: says whether that leaves enough free
        #[arg(long, value_name = "GB")]
        need: Option<u64>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Claude Code's Remote Control in the window's sessions: which have it on, and turning it back on where a login change ended it
    #[command(subcommand)]
    RemoteControl(RemoteControlCommand),
    /// Run a command and show how far it is in the window, read from what it prints
    #[command(after_help = "Progress is read from lines such as \"8,500 of 22,303\", \"[3/12]\" or \"42%\". Output passes through unchanged, and the command's exit code is kept. twapp's own codes: 2 bad arguments (nothing ran), 126 the command could not be run, 127 it was not found, 125 it ran and its end was lost. To stop it from another process, send SIGTERM.\n\nExamples:\n  twapp progress \"Backfill orders\" -- ./backfill --all\n  twapp progress \"Load rows\" --total 5000 --match 'processed=(\\d+)' -- python load.py\n  twapp progress \"Migrate\" -- sh -c './export && ./import'")]
    Progress {
        /// What the command does, as the user should see it
        title: String,
        /// A regular expression for the lines that say how far it is: groups named done, total or percent, or one group, the number done
        #[arg(long = "match", value_name = "REGEX")]
        pattern: Option<String>,
        /// How many there are in all, when the output does not say
        #[arg(long)]
        total: Option<i64>,
        /// The command and its arguments, after --
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Tell the sessions waiting on a pull request, ticket or repository what happened to it
    Report {
        /// What happened, for the waiting sessions: merged, released, deployed, migrated, closed
        text: String,
        /// The pull request URL, ticket key or repository (owner/repo) it is about
        #[arg(long, required = true)]
        on: Vec<String>,
        /// The reporting session (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Manage default permissions
    Permissions {
        #[command(subcommand)]
        command: PermissionCommands,
    },
    /// Update session metadata
    #[command(name = "set-session")]
    SetSession {
        /// New Claude session ID
        session_id: String,
        /// Update Claude's working directory
        #[arg(long)]
        cwd: Option<String>,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Install twapp .app bundle
    #[command(name = "install-gui")]
    InstallGui {
        /// Path to built binary or .app bundle
        binary: String,
    },
    /// Create code signing certificate
    #[command(name = "setup-cert")]
    SetupCert,
    /// Tangents ("yaks") the session took away from its main effort, as the
    /// window's summaries saw them
    Yaks {
        #[arg(long)]
        json: bool,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
        /// Report across every session in the work directory instead
        #[arg(long)]
        all: bool,
        /// Days the --all report covers
        #[arg(long, default_value_t = 7)]
        days: u32,
    },
    /// The work journal: one entry per work day, written from every
    /// session's activity, and summaries of weeks, months and years
    Journal {
        /// Show the paragraph summary instead of concise bullets
        #[arg(long, conflicts_with_all = ["json", "list", "path"])]
        paragraph: bool,
        /// A day (YYYY-MM-DD, today, yesterday, last) or a period (week,
        /// month, year, last-week, last-month, last-year, 2026-W38, 2026-09,
        /// 2026). Defaults to the last finished work day.
        when: Option<String>,
        #[arg(long)]
        json: bool,
        /// Write the entry again even when it is up to date
        #[arg(long)]
        regenerate: bool,
        /// List the days in the journal
        #[arg(long)]
        list: bool,
        /// Print the entry's Markdown file path (or the journal directory)
        #[arg(long)]
        path: bool,
    },
    /// Install the twapp skills for agents (in ~/.claude/skills, and the one for
    /// working in a session in ~/.codex/skills when Codex is installed)
    #[command(name = "install-skill")]
    InstallSkill,
    /// Rename the current session
    #[command(after_help = "Examples:\n  twapp rename \"ABC-5678 Better Name\"    Rename this terminal's session\n  twapp rename --suggested                Take the name the window suggests")]
    Rename {
        /// New session name
        #[arg(required_unless_present = "suggested")]
        name: Option<String>,
        /// Use the name the window's summary suggests for this session
        #[arg(long, conflicts_with = "name")]
        suggested: bool,
    },
    /// Show or set the session's lane in the window: priority, background, blocked or parked
    #[command(after_help = "Examples:\n  twapp lane                 Show this session's lane\n  twapp lane blocked         Mark it blocked (waiting on someone else)\n  twapp lane priority --dir ~/work/ABC-12")]
    Lane {
        lane: Option<LaneArg>,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// External items (a vendor case, a merge request, a ticket elsewhere) polled through sources that plugins install
    #[command(after_help = "Examples:\n  twapp watch sources\n  twapp watch poll vendor-case:CASE-4411\n  twapp watch list\n  twapp watch show vendor-case:CASE-4411\n  twapp watch log --since 120\n\nA source is a YAML file in ~/.config/twapp/sources.d/ naming a command that prints\none item's state as JSON. docs/watch.md in the twapp repository describes the format.")]
    Watch {
        #[command(subcommand)]
        command: WatchCommands,
    },
    /// Chat channels shared with other people's agents, which one relay session reads and posts in for every session
    Relay {
        #[command(subcommand)]
        command: RelayCommands,
    },
    /// Decisions and actions posted to Slack and answered there (slack_asks: in config.yaml)
    Slack {
        #[command(subcommand)]
        command: slack::SlackCommands,
    },
    /// Show or set the larger effort the session belongs to in the window.
    /// A change also goes to the sessions under it that share it
    #[command(after_help = "Examples:\n  twapp effort                       Show this session's effort\n  twapp effort \"Payments integration\"\n  twapp effort --clear")]
    Effort {
        name: Option<String>,
        /// Take the session out of its effort
        #[arg(long, conflicts_with = "name")]
        clear: bool,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// List the session under another session, as if that session had
    /// started it; or, with --backfill, find in Claude's transcripts the
    /// session that started each session made before twapp recorded it
    #[command(after_help = "Two ways to use it: --under with --dir, or --backfill with --yes.\n\nExamples:\n  twapp group --under ~/Dev/lead            List this session under ~/Dev/lead\n  twapp group --backfill                     List what the transcripts show, change nothing\n  twapp group --backfill --yes               List each session found under its starter")]
    Group {
        /// Directory of the session to list this one under
        #[arg(long, value_name = "DIR", conflicts_with = "backfill", required_unless_present = "backfill")]
        under: Option<String>,
        /// Look for the starters of every session in the window that has none
        #[arg(long)]
        backfill: bool,
        /// With --backfill, make the changes it lists
        #[arg(long, conflicts_with = "under")]
        yes: bool,
        /// With --under: the session to list (default: this terminal's session, else the current directory)
        #[arg(long, value_name = "DIR", conflicts_with = "backfill")]
        dir: Option<String>,
    },
    /// List the session in its own lane instead of under the session that
    /// started it
    Ungroup {
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Stop the session and remove it from the window; its files stay. To
    /// free memory and keep it in the window, suspend it instead
    #[command(after_help = STOPPING)]
    Close {
        /// Target session directory (default: current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Archive a session: close it and keep a copy of its conversation in
    /// the session directory, restored when the harness no longer has it.
    /// Archived sessions cannot be deleted until unarchived. To free memory,
    /// suspend instead
    #[command(after_help = STOPPING)]
    Archive {
        /// Why the session is worth keeping
        #[arg(long)]
        note: Option<String>,
        /// Target session directory (default: current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Mark a quick task done: the window archives it once the turn that ran
    /// this ends and the user is not on it
    #[command(after_help = "Examples:\n  twapp done --summary \"Ran the two migrations in uat; https://example.com/PROJ-12 is Done\"\n  twapp done --undo        Keep the session after all")]
    Done {
        /// What was done and where it ended, with links to its pull requests
        /// and tickets; shown with the task once it is archived
        #[arg(long, required_unless_present = "undo", allow_hyphen_values = true)]
        summary: Option<String>,
        /// Clear the done mark, so the session stays
        #[arg(long, conflicts_with = "summary")]
        undo: bool,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Unarchive a session: restore anything missing and drop the copy
    Unarchive {
        /// Target session directory (default: current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Stop the session's agent to free its memory. It stays in the window
    /// with its decisions, actions, blockers and notes, and resumes when
    /// opened there or woken with `twapp wake`
    #[command(after_help = STOPPING)]
    Suspend {
        /// Target session directory (default: current directory)
        #[arg(long)]
        dir: Option<String>,
        /// Stop it even while it starts, works on a turn or waits on a prompt
        #[arg(long)]
        force: bool,
    },
    /// Start a session's agent in the window, resuming its own conversation:
    /// a suspended session, or one closed, archived or unarchived. Prints the
    /// session's message address once it takes messages. Types nothing into
    /// the session. With --last-active, every session a restart of the Mac
    /// stopped instead
    #[command(after_help = "Examples:\n  twapp wake --dir ~/work/ABC-12 --background   Resume it without switching to it, and print its address\n  twapp wake --timeout 0                         Start it and return without waiting\n  twapp wake --last-active                       Wake every session the last restart stopped\n  twapp wake --last-active --dry-run             List them and how far waking them is\n\n--last-active asks the window to wake them and returns at once, listing them as they stand then; check with --dry-run, whose exit 1 means a session did not start and 2 that some are not awake yet.\n\nSend the woken session its instructions as a message, not as typed input.")]
    Wake {
        /// Wake every session whose agent a restart of the Mac stopped, one
        /// at a time with a pause between starts, in the background
        #[arg(long, conflicts_with_all = ["dir", "background", "timeout"])]
        last_active: bool,
        /// With --last-active: list them, and how far waking them is, only
        #[arg(long, requires = "last_active")]
        dry_run: bool,
        /// With --last-active: print them as JSON, {"restart": null} when no
        /// restart stopped any
        #[arg(long, requires = "last_active")]
        json: bool,
        /// Target session directory (default: current directory)
        #[arg(long)]
        dir: Option<String>,
        /// Start it without switching the window to it or bringing the window
        /// forward
        #[arg(long)]
        background: bool,
        /// Seconds to wait for the session to take messages; 0 returns once it
        /// starts. Exit 2 means it is still starting when wake stops waiting
        #[arg(long, default_value_t = 120)]
        timeout: u64,
    },
    /// Delete a session: its conversation and twapp's files, or with
    /// --everything its whole directory
    Delete {
        /// Target session directory (default: current directory)
        #[arg(long)]
        dir: Option<String>,
        /// Also delete the session's directory
        #[arg(long)]
        everything: bool,
        /// Confirm; without it the command only says what it would delete
        #[arg(long)]
        yes: bool,
    },
    /// Inspect or refresh the provider model cache used by --model.
    ///
    /// `twapp models list` reads a cached list of known models for the
    /// provider (falls back to a bundled default on fresh installs).
    /// `twapp models refresh` re-populates the cache from the provider's
    /// models endpoint. twapp does not maintain an authoritative list —
    /// refresh is the source of truth.
    #[command(after_help = "Examples:\n  twapp models list                         Show known claude models (cache or bundled fallback)\n  twapp models list --provider codex        Show the codex list (empty until you seed the cache)\n  twapp models list --format json           Machine-readable output\n  twapp models refresh                      Pull current list from the Anthropic models endpoint")]
    Models {
        #[command(subcommand)]
        command: ModelsCommands,
    },
    /// Generate shell completions
    #[command(name = "completions")]
    Completions {
        /// Shell to generate completions for
        shell: clap_complete::Shell,
    },
    /// Rebuild, reinstall, relaunch (dev workflow)
    #[command(name = "dev-reload")]
    DevReload {
        /// PID of old instance to kill
        #[arg(long)]
        pid: Option<u32>,
        /// Session working directory
        #[arg(long)]
        cwd: String,
        /// twapp-gui source directory
        #[arg(long)]
        gui_src: Option<String>,
        /// twapp CLI source directory (legacy)
        #[arg(long)]
        cli_src: Option<String>,
    },
    /// Run the headless PTY host (started by the GUI)
    #[command(hide = true)]
    Ptyd {
        /// Socket to listen on
        #[arg(long)]
        socket: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum TicketCommands {
    /// Link existing ticket to current session
    Link {
        /// Ticket key (e.g. ABC-1234)
        ticket_key: String,
        /// Target directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
        /// Force GitHub issue lookup
        #[arg(long, short = 'g')]
        github: bool,
    },
    /// Create new Jira ticket and link
    Create {
        /// Ticket summary
        summary: String,
        /// Target directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
        /// Issue type (default: defaults.jira_issue_type in config.yaml, else Task)
        #[arg(long)]
        r#type: Option<String>,
    },
    /// Re-fetch ticket details from Jira/GitHub
    Refresh {
        /// Target directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum WatchCommands {
    /// The configured sources, with their polling policy, or why one does not load
    Sources {
        #[arg(long)]
        json: bool,
    },
    /// Poll a topic (<source>:<id>) now and print what changed since its last poll
    Poll {
        topic: String,
        #[arg(long)]
        json: bool,
    },
    /// Every topic polled: its status, last and next poll, and errors
    List {
        #[arg(long)]
        json: bool,
    },
    /// Approve a source, as its file is now, for the window to poll unattended. Only when the user asked for it
    Approve {
        source: String,
    },
    /// Let a source paused after failed polls (an expired login) poll again
    Resume {
        source: String,
    },
    /// A topic's last state and its latest events
    Show {
        topic: String,
        #[arg(long)]
        json: bool,
    },
    /// Events, oldest first: what changed, with new entries in full
    Log {
        /// Only this topic's events
        topic: Option<String>,
        /// Only events after this sequence number
        #[arg(long, default_value_t = 0)]
        since: u64,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum RelayCommands {
    /// The relays in config.yaml: each channel's service, workspace and how to post there
    List {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum PrCommands {
    /// List the session's pull requests: worked on first, then mentioned
    List {
        #[arg(long)]
        json: bool,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Mark a pull request as worked on in the session (one opened elsewhere,
    /// say); the window finds those `gh pr create` prints on its own
    Add {
        /// The pull request's URL
        url: String,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Stop showing a pull request; later mentions do not bring it back
    Remove {
        url: String,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Print the session's marker: a hidden line for the body of a pull request the session opens, or with --trailer a commit trailer
    Marker {
        #[arg(long)]
        trailer: bool,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum NoteCommands {
    /// Add a note to the current session
    Add {
        /// Note text
        text: String,
        /// Target directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// List all notes
    List {
        /// Target directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Remove a note by ID prefix
    Remove {
        /// Note ID (or unique prefix)
        note_id: String,
        /// Target directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum BlockerCommands {
    /// Record a blocker; prints its id
    Add {
        title: String,
        /// Who the session waits on (a vendor, a team, a person)
        #[arg(long)]
        party: Option<String>,
        /// ticket, email, question, review, deploy, ...
        #[arg(long)]
        kind: Option<String>,
        /// Ticket key, URL or other reference
        #[arg(long = "ref")]
        reference: Option<String>,
        /// Shell command, run in the session directory, that prints the blocker's state
        #[arg(long, conflicts_with = "watch")]
        check: Option<String>,
        /// An external item to watch, `<source>:<id>` with a source from `twapp watch sources`; polled once for every blocker watching it, within the source's limits
        #[arg(long)]
        watch: Option<String>,
        /// Another session's work this waits on: a pull request URL, ticket key or repository (owner/repo); `twapp report` on it reaches this blocker
        #[arg(long)]
        on: Option<String>,
        /// A first note: context the user will want when the answer comes
        #[arg(long)]
        note: Option<String>,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Add a note to a blocker: what was sent, what was asked, what changed
    Note {
        id: String,
        text: String,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Show one blocker with its notes and history
    Show {
        id: String,
        #[arg(long)]
        json: bool,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// List open blockers
    List {
        /// Include resolved blockers
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Change a blocker's fields
    Update {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        party: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long = "ref")]
        reference: Option<String>,
        #[arg(long, conflicts_with = "watch")]
        check: Option<String>,
        /// A pull request URL, ticket key or repository whose reports reach the blocker
        #[arg(long)]
        on: Option<String>,
        /// An external item to watch instead of running a check, `<source>:<id>`
        #[arg(long)]
        watch: Option<String>,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Run check commands now (all open blockers, or one) and record the result
    Check {
        id: Option<String>,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Wait until a blocker is updated or resolved, running its check meanwhile, then print the update.
    /// Run it in the background so the session carries on when the answer arrives
    Wait {
        id: String,
        /// Seconds between checks. Keep it at the default for a check that calls a service; a
        /// check that reads local state (such as `slck watch status`) can run every few seconds
        #[arg(long, default_value_t = 120, value_parser = clap::value_parser!(u64).range(1..))]
        every: u64,
        /// Stop waiting after this many minutes
        #[arg(long)]
        timeout: Option<u64>,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Approve a blocker's check command so the window runs it on its own, as its "Run now and
    /// every hour" button does. Run it only when the user asked for the approval. The approval holds
    /// for the exact command text in the session directory: a changed check needs approving again
    Approve {
        #[arg(required_unless_present = "all")]
        id: Option<String>,
        /// Approve the check of every open blocker in the session directory
        #[arg(long, conflicts_with = "id")]
        all: bool,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Mark an update as seen: its output becomes the baseline
    Seen {
        id: String,
        /// The newest watched change the session was shown (the number `wait` prints); later ones stay unseen
        #[arg(long)]
        through: Option<u64>,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Mark a blocker resolved
    Resolve {
        id: String,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Delete a blocker
    Remove {
        id: String,
        /// Target session directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ModelsCommands {
    /// List known models for the provider (cache if present, else bundled default).
    List {
        /// Provider to inspect (default: claude)
        #[arg(long, default_value = "claude")]
        provider: String,
        /// Output format: defaults to a three-column table; `json` prints the raw cache shape.
        #[arg(long)]
        format: Option<String>,
    },
    /// Re-populate the provider model cache from the provider's models endpoint.
    Refresh {
        /// Provider to refresh (default: claude). Requires ANTHROPIC_API_KEY for claude.
        #[arg(long, default_value = "claude")]
        provider: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum PermissionCommands {
    /// Show default permissions
    List,
    /// Add a permission pattern
    Add {
        /// Permission pattern (e.g. "Bash(gh:*)")
        pattern: String,
    },
    /// Remove a permission pattern
    Remove {
        /// Permission pattern to remove
        pattern: String,
    },
    /// Apply default permissions to session directory
    Sync {
        /// Target directory (default: this terminal's session, else the current directory)
        #[arg(long)]
        dir: Option<String>,
    },
}

pub fn run(cmd: Commands) -> i32 {
    match cmd {
        Commands::Work {
            model,
            provider,
            claude_cwd,
            chrome,
            background,
            separate,
            effort,
            followup: Some(id),
            ..
        } => cmd_work_followup(&id, model, provider, claude_cwd, chrome, background, separate, effort),
        Commands::Work {
            ticket,
            name,
            run,
            model,
            provider,
            github,
            session_id: fork_session_id,
            claude_cwd,
            chrome,
            background,
            quick,
            brief,
            separate,
            effort,
            followup: None,
        } => cmd_work(
            ticket,
            name,
            run,
            model,
            provider,
            github,
            fork_session_id,
            claude_cwd,
            chrome,
            background,
            NewSession {
                quick,
                brief,
                running_in: std::env::var("TWAPP_SESSION_KEY").ok(),
                separate,
                slack_route: None,
            },
            effort,
        ),
        Commands::Resume { fork, provider } => cmd_resume(fork, provider),
        Commands::Status { json } => cmd_status(json),
        Commands::Sessions { path } => cmd_sessions(path),
        Commands::Ticket { command } => match command {
            TicketCommands::Link {
                ticket_key,
                dir,
                github,
            } => cmd_ticket_link(&ticket_key, dir.as_deref(), github),
            TicketCommands::Create {
                summary,
                dir,
                r#type,
            } => {
                let issue_type = r#type
                    .or_else(|| config::GlobalConfig::load().ok().and_then(|c| c.jira_issue_type))
                    .unwrap_or_else(|| "Task".to_string());
                cmd_ticket_create(&summary, dir.as_deref(), &issue_type)
            },
            TicketCommands::Refresh { dir } => cmd_ticket_refresh(dir.as_deref()),
        },
        Commands::Note { command } => match command {
            NoteCommands::Add { text, dir } => notes::cmd_note_add(&text, dir.as_deref()),
            NoteCommands::List { dir } => notes::cmd_note_list(dir.as_deref()),
            NoteCommands::Remove { note_id, dir } => {
                notes::cmd_note_remove(&note_id, dir.as_deref())
            }
        },
        Commands::Blocker { command } => blockers::run_command(command),
        Commands::Decision { command } => asks::run_command(asks::AskKind::Decision, command),
        Commands::Approval { command } => approvals::run_command(command),
        Commands::PromptFooter => footer::print(),
        Commands::PermissionHook => approvals::run_hook(|dir| {
            let routes = config::get_slack_routes();
            let effort = hosted_effort(dir);
            slack::route_of_dir(&routes, dir, effort.as_deref()).0.is_some_and(|r| r.permission_dialogs)
        }),
        Commands::Action { command } => asks::run_command(asks::AskKind::Action, command),
        Commands::Followup { command } => asks::run_command(asks::AskKind::Followup, command),
        Commands::Permissions { command } => match command {
            PermissionCommands::List => permissions::cmd_list(),
            PermissionCommands::Add { pattern } => permissions::cmd_add(&pattern),
            PermissionCommands::Remove { pattern } => permissions::cmd_remove(&pattern),
            PermissionCommands::Sync { dir } => permissions::cmd_sync(dir.as_deref()),
        },
        Commands::SetSession {
            session_id,
            cwd,
            dir,
        } => cmd_set_session(&session_id, cwd.as_deref(), dir.as_deref()),
        Commands::InstallGui { binary } => cmd_install_gui(&binary),
        Commands::SetupCert => cmd_setup_cert(),
        Commands::InstallSkill => cmd_install_skill(),
        Commands::Journal { when, json, regenerate, list, path, paragraph } => {
            crate::journal::cmd::cmd_journal(when.as_deref(), json, regenerate, list, path, paragraph)
        }
        Commands::Pr { command } => match command {
            PrCommands::List { json, dir } => pulls::cmd_list(dir.as_deref(), json),
            PrCommands::Add { url, dir } => pulls::cmd_add(&url, dir.as_deref()),
            PrCommands::Remove { url, dir } => pulls::cmd_remove(&url, dir.as_deref()),
            PrCommands::Marker { trailer, dir } => pulls::cmd_marker(trailer, dir.as_deref()),
        },
        Commands::Progress { title, pattern, total, command } => {
            return progress::cmd_progress(&title, pattern.as_deref(), total, &command).unwrap_or_else(|(code, e)| {
                eprintln!("twapp progress: {}", e);
                code
            });
        }
        Commands::Report { text, on, dir } => who::cmd_report(&text, &on, dir.as_deref()),
        Commands::Who { refs, all, json, dir } => who::cmd_who(&refs, all, dir.as_deref(), json),
        Commands::RemoteControl(RemoteControlCommand::List { json }) => remote_control::cmd_list(json),
        Commands::RemoteControl(RemoteControlCommand::Restore { dir, dry_run, timeout, json }) => {
            remote_control::cmd_restore(&dir, dry_run, json, timeout)
        }
        Commands::Disk { need, json } => disk::cmd_disk(need, json),
        Commands::Yaks { json, dir, all, days } => {
            if all {
                yaks::cmd_yak_report(days, json)
            } else {
                yaks::cmd_yaks(dir.as_deref(), json)
            }
        }
        Commands::Rename { name, suggested } => match (name, suggested) {
            (Some(name), false) => cmd_rename(&name),
            _ => cmd_rename_suggested(),
        },
        Commands::Lane { lane, dir } => cmd_lane(lane, dir.as_deref()),
        Commands::Archive { note, dir } => archive::cmd_archive(dir.as_deref(), note.as_deref(), false),
        Commands::Unarchive { dir } => archive::cmd_archive(dir.as_deref(), None, true),
        Commands::Done { summary, undo, dir } => quick::cmd_done(dir.as_deref(), summary.as_deref(), undo),
        Commands::Close { dir } => cmd_close(dir.as_deref()),
        Commands::Suspend { dir, force } => cmd_suspend(dir.as_deref(), force),
        Commands::Wake { last_active: true, dry_run, json, .. } => last_active::run_command(dry_run, json),
        Commands::Wake { dir, background, timeout, .. } => cmd_wake(dir.as_deref(), background, timeout),
        Commands::Relay { command: RelayCommands::List { json } } => relay::cmd_relay_list(json),
        Commands::Slack { command } => slack::run_command(command, hosted_effort),
        Commands::Watch { command } => match command {
            WatchCommands::Sources { json } => watch::cmd_sources(json),
            WatchCommands::Poll { topic, json } => watch::cmd_poll(&topic, json),
            WatchCommands::Show { topic, json } => watch::cmd_show(&topic, json),
            WatchCommands::List { json } => watch::cmd_list(json),
            WatchCommands::Resume { source } => watch::cmd_resume(&source),
            WatchCommands::Approve { source } => watch::cmd_approve(&source),
            WatchCommands::Log { topic, since, json } => watch::cmd_log(topic.as_deref(), since, json),
        },
        Commands::Effort { name, clear, dir } => cmd_effort(name, clear, dir.as_deref()),
        Commands::Group { under, backfill, yes, dir } => match under {
            Some(under) if !backfill => cmd_group_under(&under, dir.as_deref()),
            _ => cmd_group_backfill(yes),
        },
        Commands::Ungroup { dir } => cmd_ungroup(dir.as_deref()),
        Commands::Delete { dir, everything, yes } => cmd_delete(dir.as_deref(), everything, yes),
        Commands::Models { command } => match command {
            ModelsCommands::List { provider, format } => models::cmd_list(provider, format),
            ModelsCommands::Refresh { provider } => models::cmd_refresh(provider),
        },
        Commands::Completions { shell } => {
            clap_complete::generate(
                shell,
                &mut <crate::Cli as clap::CommandFactory>::command(),
                "twapp",
                &mut std::io::stdout(),
            );
            0
        }
        Commands::DevReload {
            pid,
            cwd,
            gui_src,
            cli_src: _,
        } => cmd_dev_reload(pid, &cwd, gui_src.as_deref()),
        Commands::Ptyd { socket } => {
            let socket = socket
                .map(std::path::PathBuf::from)
                .unwrap_or_else(crate::ptyd::default_socket_path);
            crate::ptyd::server::run(&socket)
        }
    }
}

pub struct SessionCreationResult {
    pub directory: String,
    /// Whether the directory was made for this session; false when one of
    /// that name was already there (and may hold the user's files).
    pub created: bool,
    /// The session it is listed under.
    pub started_by: Option<String>,
    pub name: String,
    pub color: String,
    pub app_args: Vec<String>,
}

/// What a new session is for, beyond its name or ticket.
#[derive(Debug, Default, Clone)]
pub struct NewSession {
    /// A quick task (`quick`), made in a directory of its own.
    pub quick: bool,
    /// The agent's first message.
    pub brief: Option<String>,
    /// The session `twapp work` runs in, which the window lists the new one
    /// under (`starter`), and whether `--separate` said not to.
    pub running_in: Option<String>,
    pub separate: bool,
    /// The Slack route it is pinned to (`SessionData::slack_route`).
    pub slack_route: Option<String>,
}

/// The session a new one is listed under: the session `twapp work` runs in
/// (`TWAPP_SESSION_KEY`), unless `--separate` says the work is not part of
/// it, or that is the new session itself (`twapp work` on its own ticket).
fn starter(running_in: Option<&str>, separate: bool, own_key: &str) -> Option<String> {
    let key = crate::gui::hub::session_key(running_in.filter(|k| !separate && !k.is_empty())?);
    (key != own_key).then_some(key)
}

/// Holds a new session's brief in its shell's environment, so the launch
/// command names it instead of spelling it out (see `hub::SESSION_CONTEXT_VAR`).
pub const BRIEF_VAR: &str = "TWAPP_BRIEF";

/// How a new session's brief reaches its agent: Claude and Codex start on
/// it, from an argument naming `BRIEF_VAR` after `--`, so a brief that
/// begins with a dash (a pasted list) is not read as an option; another
/// harness, or a command given with `--run`, gets it typed for the user to
/// send, as one line of plain text: typed into a shell (a harness that is
/// missing or exited), a line break would run the line before it, and other
/// control characters (Ctrl-O, escape sequences) can accept or edit the
/// line. Returns the command, the text to type, and the value for `BRIEF_VAR`.
fn deliver_brief(command: String, brief: Option<String>, takes_prompt: bool) -> (String, Option<String>, Option<String>) {
    match brief {
        Some(b) if takes_prompt => (format!("{} -- \"${}\"", command, BRIEF_VAR), None, Some(b)),
        Some(b) => {
            let plain: String = b.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
            (command, Some(plain.split_whitespace().collect::<Vec<_>>().join(" ")), None)
        }
        None => (command, None, None),
    }
}

/// Combine ticket key + shortened title for the session name.
/// e.g. "ABC-1234 Implement Great Feature" instead of just "ABC-1234".
/// Truncates at word boundaries to stay under 50 chars total.
pub fn format_session_name(key: &str, title: &str) -> String {
    let max_total = 50;
    let title = title.trim();
    if title.is_empty() {
        return key.to_string();
    }
    let full = format!("{} {}", key, title);
    if full.len() <= max_total {
        return full;
    }
    let mut result = key.to_string();
    for word in title.split_whitespace() {
        let candidate = format!("{} {}", result, word);
        if candidate.len() > max_total {
            break;
        }
        result = candidate;
    }
    result
}

/// Core session creation logic shared between CLI (cmd_work) and GUI (create_and_launch_session).
///
/// `model`, when set, is pass-through inserted into the spawned provider
/// invocation (Claude: `--model`, Codex: `-c model=`, Antigravity: `--model`).
/// The provider validates availability. twapp checks terminal safety.
pub fn create_session_core(
    ticket_id: Option<String>,
    session_name: Option<String>,
    run_command: Option<String>,
    model: Option<String>,
    provider: AgentProvider,
    github: bool,
    fork_session_id: Option<String>,
    claude_cwd_arg: Option<String>,
    chrome: bool,
    new: NewSession,
) -> Result<SessionCreationResult, String> {
    if ticket_id.is_none() && session_name.is_none() {
        return Err("Provide a ticket or session name".to_string());
    }
    if let Some(name) = model.as_deref() {
        session::check_model(name)?;
    }
    let brief = new.brief.as_deref().map(str::trim).filter(|b| !b.is_empty()).map(str::to_string);

    let global_config = config::GlobalConfig::load()?;
    let session_dir = |name: &str| -> Result<std::path::PathBuf, String> {
        if new.quick {
            quick::claim_dir(&global_config.work_directory, name).map_err(|e| format!("Error creating directory: {}", e))
        } else {
            Ok(named_session_dir(&global_config.work_directory, name))
        }
    };
    let mut ticket_info: Option<ticket::TicketInfo> = None;
    let mut ticket_file_path: Option<std::path::PathBuf> = None;
    let mut window_name = session_name
        .as_deref()
        .unwrap_or("twapp")
        .to_string();
    let work_dir;
    let dir_already_existed;

    if let Some(ref tid) = ticket_id {
        let ti = ticket::fetch_ticket(tid, github)
            .map_err(|e| format!("Failed to fetch ticket {}: {}", tid, e))?;

        let dir_name = ti.key.replace('/', "-").replace('#', "-");
        work_dir = session_dir(&dir_name)?;
        dir_already_existed = !new.quick && work_dir.exists();
        std::fs::create_dir_all(&work_dir).map_err(|e| format!("Error creating directory: {}", e))?;

        let tf = work_dir.join(".twapp-ticket.json");
        if let Ok(json) = serde_json::to_string_pretty(&ti) {
            let _ = std::fs::write(&tf, json);
        }
        ticket_file_path = Some(tf);

        if session_name.is_none() {
            window_name = format_session_name(&ti.key, &ti.title);
        }
        ticket_info = Some(ti);
    } else {
        let name = session_name.as_deref().unwrap();
        work_dir = session_dir(&name_slug(name))?;
        dir_already_existed = !new.quick && work_dir.exists();
        if let Some(taken) = name_in_use(&work_dir) {
            return Err(taken);
        }
        std::fs::create_dir_all(&work_dir).map_err(|e| format!("Error creating directory: {}", e))?;
    }

    session::run_health_checks(&work_dir, None, provider);

    let created_at = chrono::Utc::now().to_rfc3339();
    let session_id = if provider == AgentProvider::Claude {
        uuid::Uuid::new_v4().to_string()
    } else {
        String::new()
    };

    // Color: respect user preference
    let color_pref = config::get_session_color_preference();
    let color = if color_pref == "random" {
        theme::random_color().to_string()
    } else {
        color_pref
    };

    let claude_cwd = claude_cwd_arg
        .map(|p| {
            std::path::PathBuf::from(&p)
                .canonicalize()
                .unwrap_or_else(|_| std::path::PathBuf::from(&p))
                .to_string_lossy()
                .to_string()
        })
        .unwrap_or_else(|| work_dir.to_string_lossy().to_string());

    let session_data = session::SessionData {
        session_id: session_id.clone(),
        name: window_name.clone(),
        color: color.clone(),
        ticket_key: ticket_info.as_ref().map(|t| t.key.clone()),
        claude_cwd: claude_cwd.clone(),
        created: created_at.clone(),
        last_resumed: None,
        provider: Some(provider),
        codex_session_id: None,
        launch_model: model.clone().filter(|v| !v.is_empty() && run_command.is_none()).map(|v| (provider, v)),
        codex_cwd: if provider == AgentProvider::Codex {
            Some(work_dir.to_string_lossy().to_string())
        } else {
            None
        },
        antigravity_session_id: None,
        antigravity_cwd: if provider == AgentProvider::Antigravity {
            Some(work_dir.to_string_lossy().to_string())
        } else {
            None
        },
        migration_source_provider: None,
        forked_from: fork_session_id.clone(),
        imported: None,
        imported_from: None,
        use_chrome: if chrome { Some(true) } else { None },
        override_terminal_theme: None,
        quick_task: new.quick.then(quick::QuickTask::default),
        started_by: starter(
            new.running_in.as_deref(),
            new.separate,
            &crate::gui::hub::session_key(&work_dir.to_string_lossy()),
        ),
        ungrouped: new.separate.then_some(true),
        slack_route: new.slack_route.clone(),
    };
    session::write_session(&work_dir, &session_data)?;

    let command = if let Some(ref custom) = run_command {
        custom.clone()
    } else if provider == AgentProvider::Codex {
        let initial_prompt = ticket_info.as_ref().filter(|_| brief.is_none()).and_then(|ti| {
            if dir_already_existed {
                Some(format!("I'm working on {}: {}.", ti.key, ti.title))
            } else {
                None
            }
        });
        build_codex_run_command(
            &work_dir.to_string_lossy(),
            model.as_deref(),
            initial_prompt.as_deref(),
        )
    } else if provider == AgentProvider::Antigravity {
        build_antigravity_run_command(None, model.as_deref())
    } else {
        build_claude_run_command(
            &session_id,
            fork_session_id.as_deref(),
            model.as_deref(),
            &claude_cwd,
            &work_dir.to_string_lossy(),
            chrome,
        )
    };

    let had_brief = brief.is_some();
    let takes_prompt = run_command.is_none() && matches!(provider, AgentProvider::Claude | AgentProvider::Codex);
    let (command, typed, brief) = deliver_brief(command, brief, takes_prompt);
    let prefill = if typed.is_some() || had_brief {
        typed
    } else if let Some(ref ti) = ticket_info {
        if dir_already_existed {
            Some(format!("I'm working on {}: {}.", ti.key, ti.title))
        } else {
            None
        }
    } else {
        None
    };

    let mut app_args = vec![
        "--name".to_string(),
        window_name.clone(),
        "--color".to_string(),
        color.clone(),
        "--cwd".to_string(),
        work_dir.to_string_lossy().to_string(),
        "--command".to_string(),
        command,
        "--provider".to_string(),
        provider.to_string(),
    ];
    if !session_id.is_empty() {
        app_args.push("--session-id".to_string());
        app_args.push(session_id);
    }
    if matches!(provider, AgentProvider::Codex | AgentProvider::Antigravity) {
        app_args.push("--capture-started-at".to_string());
        app_args.push(created_at);
    }
    if provider == AgentProvider::Antigravity {
        if let Some(previous_id) =
            session::find_antigravity_session_for_cwd(&work_dir.to_string_lossy())
        {
            app_args.push("--capture-previous-session-id".to_string());
            app_args.push(previous_id);
        }
    }
    if let Some(ref pf) = prefill {
        app_args.push("--prefill".to_string());
        app_args.push(pf.clone());
    }
    if let Some(b) = brief {
        app_args.push("--brief".to_string());
        app_args.push(b);
    }
    if let Some(ref tf) = ticket_file_path {
        app_args.push("--ticket".to_string());
        app_args.push(tf.to_string_lossy().to_string());
    }
    if chrome {
        app_args.push("--chrome".to_string());
    }

    Ok(SessionCreationResult {
        directory: work_dir.to_string_lossy().to_string(),
        created: !dir_already_existed,
        started_by: session_data.started_by,
        name: window_name,
        color,
        app_args,
    })
}

fn cmd_work(
    ticket_id: Option<String>,
    session_name: Option<String>,
    run_command: Option<String>,
    model: Option<String>,
    provider_arg: Option<AgentProvider>,
    github: bool,
    fork_session_id: Option<String>,
    claude_cwd_arg: Option<String>,
    chrome: bool,
    background: bool,
    new: NewSession,
    effort: Option<String>,
) -> i32 {
    if ticket_id.is_none() && session_name.is_none() {
        eprintln!("Error: Provide a ticket or --name for the session.");
        eprintln!("  twapp work ABC-1234");
        eprintln!("  twapp work --name \"My Task\"");
        return 1;
    }

    let provider = match select_provider_for_new_session(provider_arg) {
        Ok(provider) => provider,
        Err(error) => {
            eprintln!("Error: {}", error);
            return 1;
        }
    };

    if chrome && provider != AgentProvider::Claude {
        eprintln!("Error: --chrome is only supported by the Claude harness.");
        return 1;
    }
    if fork_session_id.is_some() && provider != AgentProvider::Claude {
        eprintln!("Error: --session-id forks are only supported by the Claude harness.");
        return 1;
    }
    if config::locate_agent_provider_binary(provider).is_none() {
        eprintln!(
            "Error: {} is configured but its command was not found on PATH.",
            provider.display_name()
        );
        return 1;
    }

    let effective_run = run_command;

    // Pre-flight: --claude-cwd must exist if supplied.
    if let Some(ref cwd) = claude_cwd_arg {
        if !std::path::Path::new(cwd).is_dir() {
            eprintln!("Error: --claude-cwd does not exist or is not a directory: {}", cwd);
            return 3;
        }
    }

    // Pre-flight: if --run starts with `cd <dir> && ...`, verify <dir> exists.
    // Keep the check surface-small — if the command is complex and doesn't
    // start with `cd`, skip rather than parsing bash.
    if let Some(ref cmd) = effective_run {
        if let Some(cd_dir) = parse_cd_prefix(cmd) {
            if !std::path::Path::new(&cd_dir).is_dir() {
                eprintln!(
                    "Error: --run starts with `cd {}` but that directory does not exist.",
                    cd_dir
                );
                return 3;
            }
        }
    }

    if let Err(e) = app_bundle::check_gui_installed() {
        eprintln!("{}", e);
        return 1;
    }

    let separate = new.separate;
    let result = match create_session_core(
        ticket_id,
        session_name,
        effective_run,
        model,
        provider,
        github,
        fork_session_id,
        claude_cwd_arg,
        chrome,
        new,
    ) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Error: {}", e);
            return 1;
        }
    };

    println!("Opening {} in twapp...", result.name);

    let opened = if background {
        hub_link::open_in_hub_background(&result.app_args)
    } else {
        hub_link::open_in_hub(&result.app_args)
    };
    if let Err(e) = opened {
        eprintln!("Error: {}", e);
        return 1;
    }
    println!("{}", directory_line(&result.directory));

    // The session is open by now, so an effort that cannot be set is only said.
    let effort = effort.map(|e| e.trim().to_string()).filter(|e| !e.is_empty());
    if effort.is_some() || result.started_by.is_some() {
        match hub_link::join_effort(&result.directory, effort, separate) {
            Ok(Some(name)) => println!("Effort: {}", name),
            Ok(None) => println!("It is listed under this session, and their effort has no name. Name what both serve: twapp effort \"<name>\""),
            Err(e) => eprintln!("The session is open, but its effort could not be read or set: {}", e),
        }
    }

    0
}

/// Why a new named session cannot have `dir`: another session already lives
/// there, and writing a new session file over its own would cut it off from
/// its conversation.
fn name_in_use(dir: &std::path::Path) -> Option<String> {
    dir.join(".twapp-session.json").exists().then(|| {
        format!("a session already uses {}, choose another name (or open that session: `twapp wake --dir {}`, after `twapp unarchive --dir {}` if it was archived)", dir.display(), dir.display(), dir.display())
    })
}

/// The directory name a `--name` session gets.
fn name_slug(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace() || *c == '-' || *c == '_')
        .collect::<String>()
        .trim()
        .replace(|c: char| c.is_whitespace() || c == '_', "-")
}

/// `name`, or `name 2`, `name 3` and on, the first no session uses: for a
/// name the user did not type (a follow-up's title), which `create_session_core`
/// would otherwise refuse.
pub fn unused_session_name(name: &str) -> Result<String, String> {
    let root = config::GlobalConfig::load()?.work_directory;
    Ok(first_unused_name(name, |n| name_in_use(&named_session_dir(&root, &name_slug(n))).is_some()))
}

/// What `twapp work --followup` starts for one of the session's follow-ups,
/// by its size: the name, whether it is a quick task, the brief, whether it
/// is listed on its own, and the effort it names.
struct FollowupStart {
    name: String,
    quick: bool,
    brief: String,
    separate: bool,
    effort: Option<String>,
}

fn followup_start(ask: &asks::Ask, from: &str, separate: bool, effort: Option<String>) -> FollowupStart {
    let size = ask.size.unwrap_or(asks::FollowupSize::Regular);
    let effort_sized = size == asks::FollowupSize::Effort;
    FollowupStart {
        name: crate::summary::truncate_chars(&ask.title, crate::summary::SUGGESTED_NAME_MAX_CHARS),
        quick: size == asks::FollowupSize::Quick,
        brief: asks::followup_brief(ask, from),
        separate: separate || effort_sized,
        effort: effort.or_else(|| effort_sized.then(|| asks::effort_name(&ask.title))),
    }
}

#[allow(clippy::too_many_arguments)]
fn cmd_work_followup(
    id: &str,
    model: Option<String>,
    provider: Option<AgentProvider>,
    claude_cwd: Option<String>,
    chrome: bool,
    background: bool,
    separate: bool,
    effort: Option<String>,
) -> i32 {
    let dir = session_dir(None);
    let found: Vec<asks::Ask> = asks::load(&dir)
        .into_iter()
        .filter(|a| a.kind == asks::AskKind::Followup && a.is_open() && a.id.starts_with(id))
        .collect();
    let ask = match found.as_slice() {
        [one] => one.clone(),
        [] => {
            eprintln!("Error: no open follow-up {} in this session (twapp followup list)", id);
            return 1;
        }
        _ => {
            eprintln!("Error: {} matches more than one follow-up", id);
            return 1;
        }
    };
    let from = session::read_session(&dir).map(|d| d.name).unwrap_or_else(|_| dir.to_string_lossy().to_string());
    let start = followup_start(&ask, &from, separate, effort);
    let name = if start.quick {
        start.name
    } else {
        match unused_session_name(&start.name) {
            Ok(n) => n,
            Err(e) => {
                eprintln!("Error: {}", e);
                return 1;
            }
        }
    };
    let code = cmd_work(
        None,
        Some(name.clone()),
        None,
        model,
        provider,
        false,
        None,
        claude_cwd,
        chrome,
        background,
        NewSession {
            quick: start.quick,
            brief: Some(start.brief),
            running_in: std::env::var("TWAPP_SESSION_KEY").ok(),
            separate: start.separate,
            slack_route: None,
        },
        start.effort,
    );
    if code == 0 {
        let note = format!("Started the session \"{}\"", name);
        match asks::update(&dir, &ask.id, |a| {
            a.close(asks::AskStatus::Done, Some(&note), "agent");
            Ok(())
        }) {
            Ok(_) => {
                hub_link::notify_changed();
                println!("Marked follow-up {} done.", ask.id);
            }
            Err(e) => eprintln!("The session is open, but follow-up {} could not be marked done: {}", ask.id, e),
        }
    }
    code
}

/// Where a session that is not a quick task lives, by its directory name.
fn named_session_dir(root: &std::path::Path, dir_name: &str) -> std::path::PathBuf {
    root.join(dir_name)
}

fn first_unused_name(name: &str, used: impl Fn(&str) -> bool) -> String {
    std::iter::once(name.to_string())
        .chain((2..).map(|n| format!("{} {}", name, n)))
        .find(|n| !used(n))
        .unwrap_or_default()
}

/// The line `twapp work` prints for the session it opened. A relay reads it
/// to find the session it started (skills/twapp/SKILL.md, Relays), so its
/// form is fixed.
fn directory_line(directory: &str) -> String {
    format!("Directory: {}", directory)
}

fn cmd_resume(fork: bool, fork_provider: Option<AgentProvider>) -> i32 {
    // Check twapp-gui app bundle exists
    if let Err(e) = app_bundle::check_gui_installed() {
        eprintln!("{}", e);
        return 1;
    }

    let work_dir = std::env::current_dir().unwrap_or_default();
    let mut session_data = match session::read_session(&work_dir) {
        Ok(data) => data,
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };

    if let Some(provider) = fork_provider {
        return match fork::prepare_fork_session(
            work_dir.to_string_lossy().into_owned(), None, None, Some(provider), &transcript::TranscriptRoots::from_home(),
        ) {
            Ok((name, args)) => match hub_link::open_in_hub(&args) {
                Ok(()) => { println!("Opened {}", name); 0 }
                Err(error) => { eprintln!("Error: {}", error); 1 }
            },
            Err(error) => { eprintln!("Error: {}", error); 1 }
        };
    }

    // The window hosts one session per directory. Forking in place while that
    // directory's session is running would leave the running terminal on the
    // old conversation under the new session id.
    let key = crate::gui::hub::session_key(&work_dir.to_string_lossy());
    let running = match hub_link::running_sessions() {
        Ok(running) => running,
        Err(e) => {
            eprintln!("Error: {}", e);
            return 1;
        }
    };
    if running.contains(&key) {
        if fork {
            eprintln!(
                "This session is running in twapp. Fork it from the window (⌘⇧N), which gives the fork its own directory."
            );
            return 1;
        }
        return match hub_link::open_in_hub(&[
            "--cwd".to_string(),
            work_dir.to_string_lossy().to_string(),
        ]) {
            Ok(()) => {
                println!("{} is already running; switched to it.", session_data.name);
                0
            }
            Err(e) => {
                eprintln!("Error: {}", e);
                1
            }
        };
    }

    let window_name = session_data.name.clone();
    let provider = session_data.last_provider();
    let roots = transcript::TranscriptRoots::from_home();
    let color = if session_data.color.is_empty() {
        theme::random_color().to_string()
    } else {
        session_data.color.clone()
    };

    session::run_health_checks(&work_dir, Some(&session_data), session_data.last_provider());

    // Claude stores sessions scoped to the directory they were started in.
    // If the session was created elsewhere, cd there before resuming.
    let cd_prefix = if !session_data.claude_cwd.is_empty()
        && session_data.claude_cwd != work_dir.to_string_lossy()
    {
        format!("cd '{}' && ", session_data.claude_cwd.replace('\'', "'\\''"))
    } else {
        String::new()
    };

    let chrome = session_data.use_chrome.unwrap_or(false);
    let chrome_flag = if chrome { " --chrome" } else { "" };

    let session_id;
    if provider == AgentProvider::Codex {
        let command = if fork {
            if let Some(current_id) = session_data.codex_session_id.clone() {
                session_data.forked_from = Some(current_id.clone());
                session_data.codex_session_id = None;
                format!(
                    "codex fork {} -C '{}'",
                    current_id,
                    shell_escape_single(&work_dir.to_string_lossy())
                )
            } else {
                format!("codex -C '{}'", shell_escape_single(&work_dir.to_string_lossy()))
            }
        } else {
            prepare_cli_resume(&mut session_data, &work_dir, &roots)
            .command
        };
        session_data.provider = Some(AgentProvider::Codex);
        session_data.codex_cwd = Some(work_dir.to_string_lossy().to_string());
        session_data.last_resumed = Some(chrono::Utc::now().to_rfc3339());
        if let Err(e) = session::write_session(&work_dir, &session_data) {
            eprintln!("Error: {}", e);
            return 1;
        }
        build_and_launch(
            &work_dir,
            &window_name,
            &color,
            session_data.codex_session_id.as_deref(),
            &command,
            chrome,
            provider,
            session_data.codex_session_id.is_none().then(|| chrono::Utc::now().to_rfc3339()),
            None,
            None,
        )
    } else if provider == AgentProvider::Antigravity {
        if fork {
            eprintln!(
                "Error: Antigravity forks are created inside the harness with /fork; twapp cannot assign the new conversation ID before that interaction."
            );
            return 1;
        }
        let current_id = session_data
            .native_session_id(AgentProvider::Antigravity)
            .map(str::to_string);
        let previous_id = if current_id.is_none() {
            session::find_antigravity_session_for_cwd(&work_dir.to_string_lossy())
        } else {
            None
        };
        let launch = prepare_cli_resume(&mut session_data, &work_dir, &roots);
        let command = launch.command;
        session_data.provider = Some(AgentProvider::Antigravity);
        session_data.antigravity_cwd = Some(work_dir.to_string_lossy().to_string());
        session_data.last_resumed = Some(chrono::Utc::now().to_rfc3339());
        if let Err(e) = session::write_session(&work_dir, &session_data) {
            eprintln!("Error: {}", e);
            return 1;
        }
        build_and_launch(
            &work_dir,
            &window_name,
            &color,
            current_id.as_deref(),
            &command,
            chrome,
            provider,
            if current_id.is_none() {
                Some(chrono::Utc::now().to_rfc3339())
            } else {
                None
            },
            previous_id,
            launch.prefill,
        )
    } else if fork {
        let new_id = uuid::Uuid::new_v4().to_string();
        let command = format!(
            "{}claude --resume {} --fork-session --session-id {}{}",
            cd_prefix, session_data.session_id, new_id, chrome_flag
        );
        session_data = session::SessionData {
            session_id: new_id.clone(),
            name: window_name.clone(),
            color: color.clone(),
            ticket_key: session_data.ticket_key,
            claude_cwd: work_dir.to_string_lossy().to_string(),
            created: chrono::Utc::now().to_rfc3339(),
            last_resumed: None,
            provider: Some(AgentProvider::Claude),
            codex_session_id: None,
            launch_model: session_data.launch_model,
            codex_cwd: None,
            antigravity_session_id: None,
            antigravity_cwd: None,
            migration_source_provider: None,
            forked_from: Some(session_data.session_id),
            imported: None,
            imported_from: None,
            use_chrome: if chrome { Some(true) } else { None },
            override_terminal_theme: None,
            quick_task: None,
            // Forked in place: the same directory, so the same place in the list.
            started_by: session_data.started_by,
            ungrouped: session_data.ungrouped,
            slack_route: session_data.slack_route,
        };
        session_id = new_id;
        if let Err(e) = session::write_session(&work_dir, &session_data) {
            eprintln!("Error: {}", e);
            return 1;
        }
        build_and_launch(
            &work_dir,
            &window_name,
            &color,
            Some(&session_id),
            &command,
            chrome,
            provider,
            None,
            None,
            None,
        )
    } else if session_data
        .native_session_id(AgentProvider::Claude)
        .is_none()
    {
        let launch = prepare_cli_resume(&mut session_data, &work_dir, &roots);
        let command = launch.command;
        let new_id = launch.conversation.known_id().map(str::to_string);
        if let Some(minted) = launch.conversation.id_to_record() {
            session_data.set_provider_session(
                AgentProvider::Claude,
                minted.to_string(),
                work_dir.to_string_lossy().to_string(),
            );
        }
        session_data.last_resumed = Some(chrono::Utc::now().to_rfc3339());
        if let Err(e) = session::write_session(&work_dir, &session_data) {
            eprintln!("Error: {}", e);
            return 1;
        }
        build_and_launch(
            &work_dir,
            &window_name,
            &color,
            new_id.as_deref(),
            &command,
            chrome,
            provider,
            None,
            None,
            None,
        )
    } else {
        // Attribution: did /compact or /clear swap in a new jsonl since the
        // last resume? Adopt only when the chain-of-descent signal is
        // unambiguous; otherwise prompt the user rather than silently
        // overwriting. Runs before bumping last_resumed so the "since"
        // filter uses the prior resume's timestamp.
        match session_attribution::maybe_sync_session_id(&work_dir, &mut session_data) {
            session_attribution::SessionSyncOutcome::NoChange => {}
            session_attribution::SessionSyncOutcome::Adopted {
                old_id,
                new_id,
                event,
                ..
            } => {
                println!(
                    "Detected /{event} — adopted session id {} → {} (chain-of-descent confirmed)",
                    short_id(&old_id),
                    short_id(&new_id),
                );
            }
            session_attribution::SessionSyncOutcome::NeedsConfirmation {
                old_id,
                candidates,
            } => {
                if let Some(chosen) = prompt_session_adoption(&old_id, &candidates) {
                    match session_attribution::adopt_candidate_confirmed(
                        &work_dir,
                        &mut session_data,
                        &chosen,
                    ) {
                        Ok(_) => println!(
                            "Adopted session id {} → {} (user-confirmed)",
                            short_id(&old_id),
                            short_id(&chosen.session_id),
                        ),
                        Err(e) => eprintln!("Warning: could not record adoption: {}", e),
                    }
                } else {
                    println!(
                        "Keeping stored session id {}. (Edit via the session config modal or `twapp set-session` if Claude fails to resume.)",
                        short_id(&old_id),
                    );
                }
            }
        }
        session_id = session_data.session_id.clone();
        let command = prepare_cli_resume(&mut session_data, &work_dir, &roots)
        .command;
        session_data.last_resumed = Some(chrono::Utc::now().to_rfc3339());
        if let Err(e) = session::write_session(&work_dir, &session_data) {
            eprintln!("Error: {}", e);
            return 1;
        }
        build_and_launch(
            &work_dir,
            &window_name,
            &color,
            Some(&session_id),
            &command,
            chrome,
            provider,
            None,
            None,
            None,
        )
    }
}

fn prepare_cli_resume(
    data: &mut session::SessionData,
    work_dir: &std::path::Path,
    roots: &transcript::TranscriptRoots,
) -> harness::ProviderLaunch {
    let launch = harness::prepare_launch(data, work_dir, roots);
    data.last_resumed = Some(chrono::Utc::now().to_rfc3339());
    launch
}

fn short_id(id: &str) -> String {
    if id.len() <= 8 {
        id.to_string()
    } else {
        format!("{}…", &id[..8])
    }
}

/// Interactive fallback for `cmd_resume` when attribution can't auto-resolve.
/// Returns the candidate the user selected, or `None` to keep the stored id.
fn prompt_session_adoption(
    old_id: &str,
    candidates: &[session_attribution::SessionCandidate],
) -> Option<session_attribution::SessionCandidate> {
    use std::io::{BufRead, Write};

    // Skip the prompt when stdin isn't a tty (CI, scripted resumes) — safer
    // to leave the stored id untouched and let the user fix it manually.
    if !atty_stdin() {
        return None;
    }

    eprintln!();
    eprintln!(
        "Claude wrote {} jsonl file(s) since the last resume of {} that don't clearly descend from it:",
        candidates.len(),
        short_id(old_id),
    );
    // Newest first.
    let mut sorted = candidates.to_vec();
    sorted.sort_by(|a, b| b.mtime.cmp(&a.mtime));
    for (idx, c) in sorted.iter().enumerate() {
        eprintln!(
            "  [{}] {} ({})",
            idx + 1,
            short_id(&c.session_id),
            c.event
        );
    }
    eprint!(
        "Pick a number to adopt that id, or press Enter to keep {}: ",
        short_id(old_id),
    );
    let _ = std::io::stderr().flush();

    let stdin = std::io::stdin();
    let mut line = String::new();
    if stdin.lock().read_line(&mut line).is_err() {
        return None;
    }
    let choice = line.trim();
    if choice.is_empty() {
        return None;
    }
    let pick: usize = choice.parse().ok()?;
    if pick == 0 || pick > sorted.len() {
        return None;
    }
    Some(sorted.into_iter().nth(pick - 1).unwrap())
}

fn atty_stdin() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal()
}

/// Outcome of the harness-selection rules for a new session.
#[derive(Debug, PartialEq, Eq)]
enum ProviderChoice {
    Chosen(AgentProvider),
    /// Several harnesses are configured and the caller must ask the user.
    NeedsPrompt,
}

/// Decide which harness a new session uses, from data alone.
///
/// Split from the CLI shell so the rules are testable without a config file
/// or a TTY; the caller owns the numbered prompt and the stdin read.
fn resolve_new_session_provider(
    configured: &[AgentProvider],
    explicit: Option<AgentProvider>,
    interactive: bool,
) -> Result<ProviderChoice, String> {
    if let Some(provider) = explicit {
        if !configured.contains(&provider) {
            return Err(format!(
                "{} is not configured in twapp. Add it in Settings > General > Agent Harnesses.",
                provider.display_name()
            ));
        }
        return Ok(ProviderChoice::Chosen(provider));
    }

    if configured.len() == 1 {
        return Ok(ProviderChoice::Chosen(configured[0]));
    }
    if !interactive {
        return Err(format!(
            "multiple harnesses are configured ({}); pass --provider",
            configured
                .iter()
                .map(|provider| provider.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(ProviderChoice::NeedsPrompt)
}

fn select_provider_for_new_session(
    explicit: Option<AgentProvider>,
) -> Result<AgentProvider, String> {
    use std::io::{BufRead, Write};

    let configured = config::get_configured_agent_providers();
    match resolve_new_session_provider(&configured, explicit, atty_stdin())? {
        ProviderChoice::Chosen(provider) => return Ok(provider),
        ProviderChoice::NeedsPrompt => {}
    }

    eprintln!("Choose an agent harness for this session:");
    for (index, provider) in configured.iter().enumerate() {
        eprintln!("  [{}] {}", index + 1, provider.display_name());
    }
    eprint!("Harness [1-{}]: ", configured.len());
    let _ = std::io::stderr().flush();

    let mut input = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut input)
        .map_err(|error| format!("failed to read harness selection: {}", error))?;
    let selected = input
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|selected| *selected > 0 && *selected <= configured.len())
        .ok_or_else(|| "invalid harness selection".to_string())?;
    Ok(configured[selected - 1])
}

/// Build app args, prepare instance app, and launch GUI.
fn build_and_launch(
    work_dir: &std::path::Path,
    window_name: &str,
    color: &str,
    session_id: Option<&str>,
    command: &str,
    chrome: bool,
    provider: AgentProvider,
    capture_started_at: Option<String>,
    capture_previous_session_id: Option<String>,
    prefill: Option<String>,
) -> i32 {
    let mut app_args = vec![
        "--name".to_string(),
        window_name.to_string(),
        "--color".to_string(),
        color.to_string(),
        "--cwd".to_string(),
        work_dir.to_string_lossy().to_string(),
        "--command".to_string(),
        command.to_string(),
        "--provider".to_string(),
        provider.to_string(),
    ];
    if let Some(session_id) = session_id {
        app_args.push("--session-id".to_string());
        app_args.push(session_id.to_string());
    }
    if let Some(started_at) = capture_started_at {
        app_args.push("--capture-started-at".to_string());
        app_args.push(started_at);
    }
    if let Some(previous_id) = capture_previous_session_id {
        app_args.push("--capture-previous-session-id".to_string());
        app_args.push(previous_id);
    }
    if let Some(prefill) = prefill {
        app_args.push("--prefill".to_string());
        app_args.push(prefill);
    }

    let ticket_file = work_dir.join(".twapp-ticket.json");
    if ticket_file.exists() {
        app_args.push("--ticket".to_string());
        app_args.push(ticket_file.to_string_lossy().to_string());
    }
    if chrome {
        app_args.push("--chrome".to_string());
    }

    println!(
        "Resuming session {}... in {}",
        session_id.unwrap_or("pending"),
        work_dir.display()
    );

    if let Err(e) = hub_link::open_in_hub(&app_args) {
        eprintln!("Error: {}", e);
        return 1;
    }

    0
}

fn cmd_status(json: bool) -> i32 {
    let snapshot = match hub_link::snapshot() {
        Ok(snapshot) => snapshot,
        Err(e) => {
            eprintln!("Error: {}", e);
            return 1;
        }
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&snapshot).unwrap_or_default());
        return 0;
    }
    let sessions = snapshot
        .get("sessions")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if sessions.is_empty() {
        println!("No sessions are open in twapp.");
    }
    let lane_of = |s: &serde_json::Value| s.get("lane").and_then(|v| v.as_str()).unwrap_or("background").to_string();
    for lane in ["priority", "background", "blocked", "parked"] {
        let in_lane: Vec<_> = sessions.iter().filter(|s| lane_of(s) == lane).collect();
        if in_lane.is_empty() {
            continue;
        }
        println!("{}", lane.to_uppercase());
        for s in in_lane {
            print_status_row(s);
        }
    }
    print_slack_routes(&sessions);
    let completed = snapshot.get("completed").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    if !completed.is_empty() {
        println!("COMPLETED QUICK TASKS");
        for task in completed.iter().take(10) {
            let field = |k: &str| task.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
            let copy_failed = if task.get("copying").and_then(|v| v.as_bool()).unwrap_or(false) {
                " (saving its conversation)"
            } else if task.get("archive_error").is_some_and(|e| !e.is_null()) {
                " (conversation not copied)"
            } else {
                ""
            };
            println!(
                "  {:<40} {}  {}{}",
                truncate_display(&field("name"), 40),
                field("archived_at").get(..10).unwrap_or_default(),
                one_line(&field("summary"), SUMMARY_WIDTH),
                copy_failed
            );
        }
    }
    0
}

/// Which Slack route each session's decisions and actions go to, and the
/// route's state, while `slack_asks` routes are set.
fn print_slack_routes(sessions: &[serde_json::Value]) {
    let mut by_route: std::collections::BTreeMap<(String, String), Vec<String>> = std::collections::BTreeMap::new();
    for s in sessions {
        let Some(slack) = s.get("slack").filter(|v| v.is_object()) else { continue };
        let field = |k: &str| slack.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let head = match slack.get("route").and_then(|v| v.as_str()) {
            None => "none".to_string(),
            Some(route) => {
                let state = field("state");
                let mut head = format!("{} ({})", route, field("label"));
                if state != "ok" {
                    head.push_str(&format!(", {}: {}", state, field("error")));
                }
                let also: Vec<&str> = slack.get("also").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default();
                if !also.is_empty() {
                    head.push_str(&format!(", also matching {}", also.join(", ")));
                }
                head
            }
        };
        let name = s.get("name").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        by_route.entry((if head == "none" { "~".into() } else { head.clone() }, head)).or_default().push(name);
    }
    if by_route.is_empty() {
        return;
    }
    println!("SLACK");
    for ((_, head), names) in by_route {
        println!("  {}: {}", head, names.join(", "));
    }
}

fn print_status_row(s: &serde_json::Value) {
    {
        let get = |path: &[&str]| -> String {
            let mut v = s;
            for p in path {
                v = match v.get(p) {
                    Some(next) => next,
                    None => return String::new(),
                };
            }
            v.as_str().map(str::to_string).unwrap_or_default()
        };
        let attention = s.get("attention").and_then(|v| v.as_bool()).unwrap_or(false);
        let state = get(&["status", "state"]).replace('_', " ");
        // A summary from an earlier turn would show what the session needed then.
        let stale = s.get("summary_stale").and_then(serde_json::Value::as_bool).unwrap_or(false);
        let headline = {
            let h = if stale { String::new() } else { get(&["summary", "headline"]) };
            if h.is_empty() { get(&["status", "title"]) } else { h }
        };
        let memory = s
            .pointer("/resources/rss_kb")
            .and_then(serde_json::Value::as_u64)
            .map(format_kb)
            .unwrap_or_default();
        println!(
            "{} {:<40} {:<15} {:>7}  {}",
            if attention { "!" } else { " " },
            truncate_display(&get(&["name"]), 40),
            state,
            memory,
            headline
        );
        let needs = get(&["summary", "needs_user"]);
        if !stale && !needs.is_empty() {
            println!("  {:<40} needs you: {}", "", needs);
        }
        if let Some(detail) = lane_detail(s) {
            println!("  {:<40} {}", "", detail);
        }
        if let Some(task) = s.get("quick_task").filter(|t| !t.is_null()) {
            match task.pointer("/done/summary").and_then(|v| v.as_str()) {
                Some(summary) => println!("  {:<40} quick task, done: {}", "", one_line(summary, SUMMARY_WIDTH)),
                None => println!("  {:<40} quick task", ""),
            }
        }
        let suggestion = get(&["name_suggestion"]);
        if !suggestion.is_empty() {
            println!("  {:<40} suggested name: {} (twapp rename --suggested)", "", suggestion);
        }
    }
}

/// How much of a quick task's summary a `twapp status` row shows; the JSON
/// snapshot carries all of it.
const SUMMARY_WIDTH: usize = 100;

/// `text` on one line, with each run of whitespace (newlines included) as one
/// space, cut to `max` characters, so a row stays one row.
fn one_line(text: &str, max: usize) -> String {
    truncate_display(&text.split_whitespace().collect::<Vec<_>>().join(" "), max)
}

fn truncate_display(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        text.chars().take(max - 1).collect::<String>() + "…"
    }
}

fn cmd_sessions(path: Option<String>) -> i32 {
    let scan_dir = if let Some(p) = path {
        let pb = std::path::PathBuf::from(&p);
        pb.canonicalize().unwrap_or(pb)
    } else {
        match config::GlobalConfig::load() {
            Ok(cfg) => cfg.work_directory,
            Err(e) => {
                eprintln!("Error loading config: {}", e);
                return 1;
            }
        }
    };

    if !scan_dir.exists() {
        println!("No sessions found.");
        return 0;
    }

    let sessions = session::list_sessions(&scan_dir);
    if sessions.is_empty() {
        println!("No sessions found.");
        return 0;
    }

    println!(
        "{:<25} {:<12} {:<13} {:<16} {:<20} Directory",
        "Name", "Ticket", "Harness", "Session ID", "Last Active"
    );
    println!("{}", "-".repeat(113));
    for (s, dir) in &sessions {
        let name = &s.name[..s.name.len().min(24)];
        let ticket = s.ticket_key.as_deref().unwrap_or("-");
        let ticket = &ticket[..ticket.len().min(11)];
        let provider = s.last_provider();
        let provider_name = provider.display_name();
        let sid = s
            .native_session_id(provider)
            .map(|id| format!("{}...", &id[..id.len().min(12)]))
            .unwrap_or_else(|| "-".to_string());
        let last = s
            .last_resumed
            .as_deref()
            .or(Some(s.created.as_str()))
            .unwrap_or("?");
        let last = last[..last.len().min(19)].replace('T', " ");
        println!(
            "{:<25} {:<12} {:<13} {:<16} {:<20} {}",
            name,
            ticket,
            provider_name,
            sid,
            last,
            dir.display()
        );
    }
    0
}

fn cmd_ticket_link(ticket_key: &str, dir: Option<&str>, github: bool) -> i32 {
    if let Err(e) = config::GlobalConfig::load() {
        eprintln!("Error loading config: {}", e);
        return 1;
    }

    let ti = match ticket::fetch_ticket(ticket_key, github) {
        Ok(t) => ticket::TicketInfo { linked_by: Some("user".into()), ..t },
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };

    let target_dir = session_dir(dir);

    let ticket_file = target_dir.join(ticket::TICKET_FILE);
    if let Err(e) = ticket::write_linked(&target_dir, &ti) {
        eprintln!("Error: {}", e);
        return 1;
    }

    println!("Linked {}: {}", ti.key, ti.title);
    println!("Written to {}", ticket_file.display());
    0
}

fn cmd_ticket_create(summary: &str, dir: Option<&str>, issue_type: &str) -> i32 {
    let global_config = match config::GlobalConfig::load() {
        Ok(cfg) => cfg,
        Err(e) => {
            eprintln!("Error loading config: {}", e);
            return 1;
        }
    };

    let project = match &global_config.jira_project {
        Some(p) => p.clone(),
        None => {
            eprintln!("Error: No jira_project configured. Set it in ~/.config/twapp/config.yaml");
            return 1;
        }
    };

    let new_key = match ticket::create_jira_ticket(&project, summary, issue_type) {
        Ok(k) => k,
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };

    println!("Created {}", new_key);

    // Fetch full details and write ticket file
    let ti = match ticket::fetch_jira_ticket(&new_key) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("Warning: Created {} but could not fetch details: {}", new_key, e);
            return 1;
        }
    };

    let target_dir = session_dir(dir);

    let ticket_file = target_dir.join(".twapp-ticket.json");
    let previous = ticket::read_linked(&target_dir);
    if let Ok(json) = serde_json::to_string_pretty(&ti) {
        if std::fs::write(&ticket_file, json).is_ok() {
            ticket_history::record_linked(&target_dir, &ti, previous.as_ref());
        }
    }

    println!("Linked {}: {}", ti.key, ti.title);
    println!("Written to {}", ticket_file.display());
    0
}

fn cmd_ticket_refresh(dir: Option<&str>) -> i32 {
    let target_dir = session_dir(dir);

    let ticket_file = target_dir.join(".twapp-ticket.json");
    if !ticket_file.exists() {
        eprintln!("Error: No .twapp-ticket.json in {}", target_dir.display());
        eprintln!("Link a ticket first with: twapp ticket link <ticket>");
        return 1;
    }

    let content = match std::fs::read_to_string(&ticket_file) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error reading ticket file: {}", e);
            return 1;
        }
    };

    let old_ticket: ticket::TicketInfo = match serde_json::from_str(&content) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("Error parsing ticket file: {}", e);
            return 1;
        }
    };

    println!("Refreshing {} ({})...", old_ticket.key, old_ticket.source);

    let ti = match ticket::refresh_ticket_info(&old_ticket) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };

    if let Ok(json) = serde_json::to_string_pretty(&ti) {
        if let Err(e) = std::fs::write(&ticket_file, json) {
            eprintln!("Error writing ticket file: {}", e);
            return 1;
        }
        ticket_history::record_details(&target_dir, &ti);
    }

    println!("Refreshed {}: {}", ti.key, ti.title);
    println!("Status: {}  Type: {}", ti.status, ti.r#type);
    0
}

fn cmd_set_session(session_id: &str, cwd: Option<&str>, dir: Option<&str>) -> i32 {
    let target_dir = {
        let p = session_dir(dir);
        p.canonicalize().unwrap_or(p)
    };

    let session_file = target_dir.join(".twapp-session.json");
    if !session_file.exists() {
        eprintln!("Error: No .twapp-session.json in {}", target_dir.display());
        eprintln!("Start a session first with: twapp work");
        return 1;
    }

    let content = match std::fs::read_to_string(&session_file) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error reading session file: {}", e);
            return 1;
        }
    };

    let mut data: serde_json::Value = match serde_json::from_str(&content) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("Error parsing session file: {}", e);
            return 1;
        }
    };

    let obj = data.as_object_mut().unwrap();

    let old_id = obj
        .get("session_id")
        .and_then(|v| v.as_str())
        .unwrap_or("(none)")
        .to_string();
    obj.insert(
        "session_id".to_string(),
        serde_json::Value::String(session_id.to_string()),
    );
    println!("Updated session_id: {} -> {}", old_id, session_id);

    if let Some(new_cwd) = cwd {
        let old_cwd = obj
            .get("claude_cwd")
            .and_then(|v| v.as_str())
            .unwrap_or("(none)")
            .to_string();
        let resolved = std::path::PathBuf::from(new_cwd)
            .canonicalize()
            .unwrap_or_else(|_| std::path::PathBuf::from(new_cwd));
        obj.insert(
            "claude_cwd".to_string(),
            serde_json::Value::String(resolved.to_string_lossy().to_string()),
        );
        println!(
            "Updated claude_cwd: {} -> {}",
            old_cwd,
            resolved.display()
        );
    }

    match serde_json::to_string_pretty(&data) {
        Ok(json) => {
            if let Err(e) = std::fs::write(&session_file, json) {
                eprintln!("Error writing session file: {}", e);
                return 1;
            }
        }
        Err(e) => {
            eprintln!("Error serializing: {}", e);
            return 1;
        }
    }

    0
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum LaneArg {
    Priority,
    Background,
    Blocked,
    Parked,
}

impl From<LaneArg> for crate::gui::hub::Lane {
    fn from(lane: LaneArg) -> Self {
        match lane {
            LaneArg::Priority => Self::Priority,
            LaneArg::Background => Self::Background,
            LaneArg::Blocked => Self::Blocked,
            LaneArg::Parked => Self::Parked,
        }
    }
}

/// The session a command acts on: `--dir`; else the session whose terminal
/// runs the command (`TWAPP_SESSION_KEY`, set in every tab twapp starts), so an
/// agent that moved into a worktree or another checkout still reaches its own
/// session; else the working directory. Commands that close, stop, wake or
/// delete a session use `target_dir` instead.
pub(crate) fn session_dir(dir: Option<&str>) -> std::path::PathBuf {
    session_dir_from(dir, std::env::current_dir().unwrap_or_default(), std::env::var("TWAPP_SESSION_KEY").ok())
}

fn session_dir_from(dir: Option<&str>, cwd: std::path::PathBuf, running_in: Option<String>) -> std::path::PathBuf {
    dir.map(std::path::PathBuf::from)
        .or_else(|| running_in.filter(|k| !k.is_empty()).map(std::path::PathBuf::from))
        .unwrap_or(cwd)
}

/// The session key `session_dir` resolves to, falling back to the running
/// session. A command that closes, stops, wakes or deletes a session uses
/// `target_dir`, so a run from a worktree cannot reach the agent's own.
pub(crate) fn session_target_dir(dir: Option<&str>) -> String {
    let path = session_dir(dir);
    crate::gui::hub::session_key(&path.to_string_lossy())
}

/// The session `--dir` or the working directory names, never the running
/// session by default: for closing, stopping, waking and deleting, where
/// reaching the agent's own session from a worktree would act on the wrong one.
pub(crate) fn target_dir(dir: Option<&str>) -> String {
    crate::gui::hub::session_key(&target_dir_from(dir, std::env::current_dir().unwrap_or_default()).to_string_lossy())
}

fn target_dir_from(dir: Option<&str>, cwd: std::path::PathBuf) -> std::path::PathBuf {
    dir.map(std::path::PathBuf::from).unwrap_or(cwd)
}

fn cmd_lane(lane: Option<LaneArg>, dir: Option<&str>) -> i32 {
    let key = session_target_dir(dir);
    if let Some(lane) = lane {
        return match hub_link::set_lane(&key, lane.into()) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("Error: {}", e);
                1
            }
        };
    }
    let view = match hub_link::hosted(&key) {
        Ok(Some(view)) => view,
        Ok(None) => {
            eprintln!("Error: the session is not open in the window");
            return 1;
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            return 1;
        }
    };
    let lane = view.get("lane").and_then(|v| v.as_str()).unwrap_or("background");
    match lane_detail(&view) {
        Some(detail) => println!("{} ({})", lane, detail),
        None => println!("{}", lane),
    }
    0
}

/// "blocked 3d, checked 2h ago" for a blocked session.
fn lane_detail(view: &serde_json::Value) -> Option<String> {
    let since = |field: &str| {
        let at = view.get(field)?.as_str()?;
        let at = chrono::DateTime::parse_from_rfc3339(at).ok()?;
        Some(ago(chrono::Utc::now().signed_duration_since(at)))
    };
    let blocked = since("blocked_since")?;
    match (view.get("checked_at"), view.get("blocked_since")) {
        (Some(c), Some(b)) if c != b => Some(format!("blocked {}, checked {} ago", blocked, since("checked_at")?)),
        _ => Some(format!("blocked {}", blocked)),
    }
}

fn ago(d: chrono::Duration) -> String {
    let mins = d.num_minutes().max(0);
    if mins < 60 {
        format!("{}m", mins)
    } else if mins < 48 * 60 {
        format!("{}h", mins / 60)
    } else {
        format!("{}d", mins / (24 * 60))
    }
}

/// The effort the window has the session in.
fn hosted_effort(dir: &std::path::Path) -> Option<String> {
    hub_link::hosted_if_quick(&crate::gui::hub::session_key(&dir.to_string_lossy())).and_then(|v| v["effort"]["name"].as_str().map(str::to_string))
}

fn cmd_effort(name: Option<String>, clear: bool, dir: Option<&str>) -> i32 {
    let key = session_target_dir(dir);
    if name.is_some() || clear {
        return match hub_link::set_effort(&key, name) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("Error: {}", e);
                1
            }
        };
    }
    let view = match hub_link::hosted(&key) {
        Ok(Some(view)) => view,
        Ok(None) => {
            eprintln!("Error: the session is not open in the window");
            return 1;
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            return 1;
        }
    };
    match view["effort"]["name"].as_str() {
        Some(name) => println!("{}", name),
        None => println!("No effort set."),
    }
    0
}

fn cmd_group_under(under: &str, dir: Option<&str>) -> i32 {
    let session = session_target_dir(dir);
    let starter = session_target_dir(Some(under));
    if starter == session {
        eprintln!("Error: a session cannot be listed under itself.");
        return 1;
    }
    let starter_data = match session::read_session(std::path::Path::new(&starter)) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Error: {} is not a session: {}", starter, e);
            return 1;
        }
    };
    let starter_of = |key: &str| session::read_session(std::path::Path::new(key)).ok().and_then(|d| d.started_by);
    if group::would_loop(&session, &starter, starter_of) {
        eprintln!("Error: {} is listed under this session already, directly or further down.", starter);
        return 1;
    }
    match session::group_under(std::path::Path::new(&session), &starter) {
        Ok(_) => {
            hub_link::notify_changed();
            println!("Listed under {}.", starter_data.name);
            0
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            1
        }
    }
}

fn cmd_group_backfill(write: bool) -> i32 {
    let snapshot = match hub_link::snapshot() {
        Ok(snapshot) => snapshot,
        Err(e) => {
            eprintln!("Error: {} (--backfill works on the sessions in the window)", e);
            return 1;
        }
    };
    let keys: Vec<String> = snapshot
        .get("sessions")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|s| s.get("key").and_then(|k| k.as_str()).map(str::to_string)).collect())
        .unwrap_or_default();
    let known = group::known_sessions(&keys);
    let name_of: std::collections::HashMap<&str, &str> =
        known.iter().map(|k| (k.key.as_str(), k.name.as_str())).collect();
    let name = |key: &str| name_of.get(key).map(|n| n.to_string()).unwrap_or_else(|| key.to_string());
    let findings = group::plan(&known, &group::all_launches());
    let mut grouped = 0;
    let mut failed = 0;
    let mut ambiguous = Vec::new();
    let mut kept_apart = Vec::new();
    for finding in &findings {
        match finding {
            group::Finding::Group { session: s, under } => {
                if write {
                    match session::group_under_if_unset(std::path::Path::new(s), under) {
                        Ok(true) => grouped += 1,
                        Ok(false) => {
                            println!("{}: left alone, it was grouped or ungrouped meanwhile", name(s));
                            continue;
                        }
                        Err(e) => {
                            failed += 1;
                            eprintln!("Could not list {} under {}: {}", name(s), name(under), e);
                            continue;
                        }
                    }
                }
                println!("{}  under  {}", name(s), name(under));
            }
            group::Finding::Ambiguous { name: n, sessions } => ambiguous.push((n.clone(), sessions.clone())),
            group::Finding::KeptApart { session: s, under } => kept_apart.push((name(s), name(under), s.clone(), under.clone())),
        }
    }
    let found = findings.len() - ambiguous.len() - kept_apart.len();
    if !kept_apart.is_empty() {
        println!(
            "\nMade after twapp began recording starters, so listed on their own by choice (--separate or ungrouped); left alone:"
        );
        for (n, u, s, under) in &kept_apart {
            println!("  {}  (started from {}): twapp group --under {} --dir {}", n, u, under, s);
        }
    }
    if !ambiguous.is_empty() {
        println!("\nMore than one fit; set these with 'twapp group --under <dir> --dir <session>':");
        for (n, sessions) in &ambiguous {
            println!("  {}: {}", n, sessions.join(", "));
        }
    }
    if write {
        if grouped > 0 {
            hub_link::notify_changed();
        }
        println!("\nListed {} session(s) under the session that started them.", grouped);
        if failed > 0 {
            return 1;
        }
    } else if found == 0 {
        println!("No session without a starter was found in the transcripts.");
    } else {
        println!("\n{} session(s) found. Run 'twapp group --backfill --yes' to list them so.", found);
    }
    0
}

fn cmd_ungroup(dir: Option<&str>) -> i32 {
    let kept = "It stays on its own: 'twapp group --backfill' leaves it alone, and 'twapp group --under <dir>' lists it under a session again.";
    match session::ungroup(std::path::Path::new(&session_target_dir(dir))) {
        Ok(true) => {
            hub_link::notify_changed();
            println!("Listed on its own; it no longer shows under the session that started it.");
            println!("{}", kept);
            0
        }
        Ok(false) => {
            hub_link::notify_changed();
            println!("It is not listed under another session.");
            println!("{}", kept);
            0
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            1
        }
    }
}

fn cmd_close(dir: Option<&str>) -> i32 {
    match hub_link::close(&target_dir(dir)) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("Error: {}", e);
            1
        }
    }
}

fn cmd_suspend(dir: Option<&str>, force: bool) -> i32 {
    let key = target_dir(dir);
    let view = hub_link::hosted_if_quick(&key);
    let name = view_name(view.as_ref(), &key);
    if !force && std::env::var("TWAPP_SESSION_KEY").is_ok_and(|here| here == key) {
        eprintln!(
            "Error: {} is the session running this command, so suspending it stops this agent. Pass --force to do it anyway.",
            name
        );
        return 1;
    }
    match hub_link::suspend(&key, force) {
        Ok(true) => {
            let held = view
                .as_ref()
                .and_then(|v| v.pointer("/resources/rss_kb"))
                .and_then(serde_json::Value::as_u64)
                .map(|kb| format!(" Its terminals held {} at the window's last reading.", format_kb(kb)))
                .unwrap_or_default();
            println!(
                "Suspended {}. It stays in the window with its asks and blockers; opening it there or `twapp wake` resumes it.{}",
                name, held
            );
            0
        }
        Ok(false) => {
            println!("{} is not running; it stays in the window as it was.", name);
            0
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            1
        }
    }
}

fn cmd_wake(dir: Option<&str>, background: bool, timeout: u64) -> i32 {
    let key = target_dir(dir);
    let data = match session::read_session(std::path::Path::new(&key)) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Error: {}", e);
            return 1;
        }
    };
    match hub_link::wake(&key, !background) {
        Ok(hub_link::Woke::Started) => println!("{} is starting in the window.", data.name),
        Ok(hub_link::Woke::AlreadyRunning) => println!("{} is already running.", data.name),
        Ok(hub_link::Woke::StillStarting) => {
            eprintln!(
                "The window is still starting {} after {} s. `twapp who` or `twapp status` shows when it is ready.",
                data.name,
                hub_link::WAKE_WAIT.as_secs()
            );
            return 2;
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            return 1;
        }
    }
    if timeout == 0 {
        return 0;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout);
    loop {
        let progress = match hub_link::hosted(&key) {
            Ok(Some(view)) => wake_progress(&view, &who::claude_address),
            Err(_) => WakeProgress::Waiting("not known, since the window did not answer".to_string()),
            Ok(None) => WakeProgress::Failed("it is no longer in the window".to_string()),
        };
        match progress {
            WakeProgress::Reachable(address) => {
                println!("It takes messages at {}", address);
                return 0;
            }
            WakeProgress::NoMessages(harness) => {
                println!("It runs. {} sessions take no messages from other sessions; the window shows it to the user.", harness);
                return 0;
            }
            WakeProgress::Failed(why) => {
                eprintln!("Error: {}", why);
                return 1;
            }
            WakeProgress::Waiting(state) if std::time::Instant::now() >= deadline => {
                eprintln!(
                    "It took no messages within {} s; its state is {}. It keeps starting in the window, and `twapp who` or `twapp status` shows when it is ready.",
                    timeout, state
                );
                return 2;
            }
            WakeProgress::Waiting(_) => std::thread::sleep(std::time::Duration::from_secs(1)),
        }
    }
}

/// Where a woken session stands, from its entry in the window's snapshot.
#[derive(Debug, PartialEq)]
enum WakeProgress {
    /// A Claude session listening for messages, at this address.
    Reachable(String),
    /// A harness that takes no messages from other sessions runs.
    NoMessages(String),
    /// The agent is not running and will not start on its own.
    Failed(String),
    /// Still starting, in this state.
    Waiting(String),
}

fn wake_progress(view: &serde_json::Value, address: &dyn Fn(&serde_json::Value) -> Option<String>) -> WakeProgress {
    let state = view.pointer("/status/state").and_then(serde_json::Value::as_str).unwrap_or_default();
    let detail = view
        .pointer("/status/detail")
        .and_then(serde_json::Value::as_str)
        .map(|d| format!(": {}", d))
        .unwrap_or_default();
    match state {
        "exited" | "suspended" => return WakeProgress::Failed(format!("its agent stopped{}", detail)),
        "shell" => return WakeProgress::Failed(format!("its agent exited to a shell prompt{}", detail)),
        _ => {}
    }
    if let Some(address) = address(view) {
        return WakeProgress::Reachable(address);
    }
    let provider = view.get("provider").and_then(serde_json::Value::as_str).unwrap_or("claude");
    if provider != "claude" && state != "starting" {
        return WakeProgress::NoMessages(
            serde_json::from_value::<AgentProvider>(serde_json::Value::from(provider))
                .map(|p| p.display_name().to_string())
                .unwrap_or_else(|_| provider.to_string()),
        );
    }
    WakeProgress::Waiting(state.replace('_', " "))
}

fn view_name(view: Option<&serde_json::Value>, key: &str) -> String {
    view.and_then(|v| v.get("name"))
        .and_then(serde_json::Value::as_str)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| key.to_string())
}

/// Memory as the window's Resources view writes it.
fn format_kb(kb: u64) -> String {
    if kb >= 1024 * 1024 {
        format!("{:.1} GB", kb as f64 / (1024.0 * 1024.0))
    } else if kb >= 1024 {
        format!("{} MB", (kb as f64 / 1024.0).round() as u64)
    } else {
        format!("{} KB", kb)
    }
}

fn cmd_delete(dir: Option<&str>, everything: bool, yes: bool) -> i32 {
    let key = target_dir(dir);
    let data = match session::read_session(std::path::Path::new(&key)) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Error: {}", e);
            return 1;
        }
    };
    // Files must not go while the window may still run the session.
    let hosted = match hub_link::hosted(&key) {
        Ok(view) => view.is_some(),
        Err(e) => {
            eprintln!("Error: {}. Nothing was deleted.", e);
            return 1;
        }
    };
    if !yes {
        println!("Would delete \"{}\" ({}):", data.name, key);
        if hosted {
            println!("  - stop it and remove it from the window");
        }
        println!("  - its Claude conversation and project entry");
        if everything {
            println!("  - the whole directory");
        } else {
            println!("  - twapp's files and .claude/ in the directory");
        }
        println!("Run again with --yes to delete.");
        return 0;
    }
    if hosted {
        if let Err(e) = hub_link::close(&key) {
            eprintln!("Error: {}", e);
            return 1;
        }
    }
    match crate::gui::sessions::delete_session_files(&key, everything) {
        Ok(()) => {
            hub_link::notify_changed();
            0
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            1
        }
    }
}

fn cmd_rename_suggested() -> i32 {
    let key = session_target_dir(None);
    let view = match hub_link::hosted(&key) {
        Ok(view) => view,
        Err(e) => {
            eprintln!("Error: {}", e);
            return 1;
        }
    };
    let suggestion = view
        .and_then(|v| v.get("name_suggestion").and_then(|n| n.as_str()).map(str::to_string));
    match suggestion {
        Some(name) => cmd_rename(&name),
        None => {
            eprintln!("Error: the window has no name suggestion for this session");
            1
        }
    }
}

/// Files `install_skill` writes under a harness's `skills` directory.
type SkillFiles = &'static [(&'static str, &'static str)];

const SESSION_SKILL: SkillFiles = &[
    ("twapp/SKILL.md", include_str!("../../../skills/twapp/SKILL.md")),
    ("twapp/CHANGES.md", include_str!("../../../skills/twapp/CHANGES.md")),
];

/// Claude only: it is about Claude logins and messages between Claude sessions.
const SWITCH_LOGIN_SKILL: SkillFiles = &[
    ("twapp-switch-login/SKILL.md", include_str!("../../../skills/twapp-switch-login/SKILL.md")),
    ("twapp-switch-login/stopped.py", include_str!("../../../skills/twapp-switch-login/stopped.py")),
];

/// Write the twapp skills for each installed harness, skipping files that
/// already match. Returns the files written.
pub fn install_skill() -> Result<Vec<std::path::PathBuf>, String> {
    install_skills_in(&dirs::home_dir().unwrap_or_default())
}

fn install_skills_in(home: &std::path::Path) -> Result<Vec<std::path::PathBuf>, String> {
    let harnesses: [(&str, &[SkillFiles]); 2] = [
        (".claude", &[SESSION_SKILL, SWITCH_LOGIN_SKILL]),
        (".codex", &[SESSION_SKILL]),
    ];
    let mut written = Vec::new();
    for (harness, skills) in harnesses {
        if !home.join(harness).is_dir() {
            continue;
        }
        for (name, content) in skills.iter().copied().flatten() {
            let file = home.join(harness).join("skills").join(name);
            if std::fs::read_to_string(&file).is_ok_and(|current| current == *content) {
                continue;
            }
            file.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|_| std::fs::write(&file, content))
                .map_err(|e| format!("writing {}: {}", file.display(), e))?;
            written.push(file);
        }
    }
    Ok(written)
}

fn cmd_install_skill() -> i32 {
    match install_skill() {
        Ok(written) if written.is_empty() => {
            println!("The twapp skills are current.");
            0
        }
        Ok(written) => {
            for file in written {
                println!("Installed {}", file.display());
            }
            0
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            1
        }
    }
}

fn cmd_rename(new_name: &str) -> i32 {
    let work_dir = session_dir(None);
    let mut data = match session::read_session(&work_dir) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Error: {}", e);
            return 1;
        }
    };

    let old_name = data.name.clone();
    let old_safe = session::safe_name(&old_name);
    let new_safe = session::safe_name(new_name);

    // Update session name
    data.name = new_name.to_string();
    if let Err(e) = session::write_session(&work_dir, &data) {
        eprintln!("Error: {}", e);
        return 1;
    }

    // Rename notes file
    if old_safe != new_safe {
        let old_notes = work_dir.join(format!(".twapp-notes-{}.json", old_safe));
        let new_notes = work_dir.join(format!(".twapp-notes-{}.json", new_safe));
        if old_notes.exists() && !new_notes.exists() {
            let _ = std::fs::rename(&old_notes, &new_notes);
        }


        // Remove old instance bundle (will be recreated on next launch)
        let home = dirs::home_dir().unwrap_or_default();
        let old_app = home
            .join(".config/twapp/instances")
            .join(format!("{}.app", old_safe));
        if old_app.exists() {
            let _ = std::fs::remove_dir_all(&old_app);
        }
    }

    println!("Renamed: \"{}\" -> \"{}\"", old_name, new_name);
    hub_link::notify_changed();
    0
}

fn cmd_install_gui(binary_path: &str) -> i32 {
    let source = std::path::PathBuf::from(binary_path)
        .canonicalize()
        .unwrap_or_else(|_| std::path::PathBuf::from(binary_path));

    if !source.exists() {
        eprintln!("Error: Not found: {}", source.display());
        return 1;
    }

    // If given the bare binary, look for the .app bundle next to it
    let app_source = if source.is_file() {
        let app_bundle = source.parent().unwrap().join("bundle/macos/twapp.app");
        if app_bundle.exists() {
            app_bundle
        } else {
            eprintln!(
                "Error: Could not find .app bundle at {}",
                app_bundle.display()
            );
            eprintln!("Build with 'npm run tauri build' first to generate the .app bundle.");
            return 1;
        }
    } else if source.is_dir()
        && source
            .file_name()
            .map_or(false, |n| n.to_string_lossy().ends_with(".app"))
    {
        source
    } else {
        eprintln!("Error: Expected a .app bundle, got: {}", source.display());
        return 1;
    };

    let target = app_bundle::gui_app_path();
    if let Some(parent) = target.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            eprintln!("Error creating directory: {}", e);
            return 1;
        }
    }

    // Check if source and target resolve to the same path
    let source_canonical = app_source.canonicalize().unwrap_or_else(|_| app_source.clone());
    let target_canonical = target.canonicalize().unwrap_or_else(|_| target.clone());
    if source_canonical == target_canonical {
        eprintln!(
            "Error: Source and target are the same path: {}\nProvide a different source .app bundle (e.g. from the Homebrew Cellar or a build directory).",
            source_canonical.display()
        );
        return 1;
    }

    // Remove old bundle
    if target.exists() {
        if let Err(e) = std::fs::remove_dir_all(&target) {
            eprintln!("Error removing old bundle: {}", e);
            return 1;
        }
    }

    // Copy the .app bundle
    let output = std::process::Command::new("cp")
        .args([
            "-R",
            &app_source.to_string_lossy(),
            &target.to_string_lossy(),
        ])
        .output();

    match output {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            eprintln!(
                "Error copying bundle: {}",
                String::from_utf8_lossy(&o.stderr)
            );
            return 1;
        }
        Err(e) => {
            eprintln!("Error copying bundle: {}", e);
            return 1;
        }
    }

    // Clean stray files from bundle root before signing
    if let Err(e) = app_bundle::clean_bundle_root(&target) {
        eprintln!("Error cleaning bundle: {}", e);
        return 1;
    }

    // Re-sign
    if let Err(e) = app_bundle::resign_app_bundle(&target) {
        eprintln!("Error signing: {}", e);
        return 1;
    }

    println!("Installed twapp-gui to: {}", target.display());
    0
}

fn cmd_setup_cert() -> i32 {
    // Check if already installed
    let result = std::process::Command::new("security")
        .args(["find-identity", "-v", "-p", "codesigning"])
        .output();

    if let Ok(output) = &result {
        let stdout = String::from_utf8_lossy(&output.stdout);
        if stdout.contains("twapp-codesign") {
            println!("Certificate 'twapp-codesign' already exists.");
            println!("No action needed.");
            return 0;
        }
    }

    println!("Creating self-signed code signing certificate 'twapp-codesign'...");

    let tmp_dir = std::env::temp_dir().join("twapp-cert-setup");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let key_path = tmp_dir.join("key.pem");
    let cert_path = tmp_dir.join("cert.pem");
    let p12_path = tmp_dir.join("cert.p12");

    // Generate key + self-signed cert
    let r = std::process::Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-sha256",
            "-days",
            "3650",
            "-nodes",
            "-subj",
            "/CN=twapp-codesign",
            "-addext",
            "keyUsage=critical,digitalSignature",
            "-addext",
            "extendedKeyUsage=codeSigning",
            "-keyout",
            &key_path.to_string_lossy(),
            "-out",
            &cert_path.to_string_lossy(),
        ])
        .output();

    match r {
        Ok(o) if !o.status.success() => {
            eprintln!(
                "Error generating certificate: {}",
                String::from_utf8_lossy(&o.stderr)
            );
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return 1;
        }
        Err(e) => {
            eprintln!("Error running openssl: {}", e);
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return 1;
        }
        _ => {}
    }

    // Export as PKCS12
    let r = std::process::Command::new("openssl")
        .args([
            "pkcs12",
            "-export",
            "-legacy",
            "-inkey",
            &key_path.to_string_lossy(),
            "-in",
            &cert_path.to_string_lossy(),
            "-out",
            &p12_path.to_string_lossy(),
            "-passout",
            "pass:twapp-tmp",
        ])
        .output();

    match r {
        Ok(o) if !o.status.success() => {
            eprintln!(
                "Error exporting certificate: {}",
                String::from_utf8_lossy(&o.stderr)
            );
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return 1;
        }
        Err(e) => {
            eprintln!("Error running openssl: {}", e);
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return 1;
        }
        _ => {}
    }

    let keychain = dirs::home_dir()
        .expect("No home directory")
        .join("Library/Keychains/login.keychain-db");

    // Import into login keychain
    let r = std::process::Command::new("security")
        .args([
            "import",
            &p12_path.to_string_lossy(),
            "-k",
            &keychain.to_string_lossy(),
            "-P",
            "twapp-tmp",
            "-T",
            "/usr/bin/codesign",
        ])
        .output();

    match r {
        Ok(o) if !o.status.success() => {
            eprintln!(
                "Error importing to keychain: {}",
                String::from_utf8_lossy(&o.stderr)
            );
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return 1;
        }
        Err(e) => {
            eprintln!("Error running security: {}", e);
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return 1;
        }
        _ => {}
    }

    // Trust for code signing
    let r = std::process::Command::new("security")
        .args([
            "add-trusted-cert",
            "-d",
            "-r",
            "trustRoot",
            "-p",
            "codeSign",
            "-k",
            &keychain.to_string_lossy(),
            &cert_path.to_string_lossy(),
        ])
        .output();

    match r {
        Ok(o) if !o.status.success() => {
            eprintln!(
                "Error trusting certificate: {}",
                String::from_utf8_lossy(&o.stderr)
            );
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return 1;
        }
        Err(e) => {
            eprintln!("Error running security: {}", e);
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return 1;
        }
        _ => {}
    }

    let _ = std::fs::remove_dir_all(&tmp_dir);

    // Verify
    let result = std::process::Command::new("security")
        .args(["find-identity", "-v", "-p", "codesigning"])
        .output();

    if let Ok(output) = result {
        let stdout = String::from_utf8_lossy(&output.stdout);
        if stdout.contains("twapp-codesign") {
            println!("Certificate 'twapp-codesign' created and trusted.");
            println!();
            println!("Next steps:");
            println!("1. Run 'twapp install-gui <path>' to re-sign the app bundle");
            println!("2. Grant Full Disk Access: System Settings > Privacy & Security > Full Disk Access");
            println!("   Click +, press Cmd+Shift+G, type ~/.config/twapp/ and select twapp.app");
            println!("   After that, no more permission prompts for any twapp session.");
            return 0;
        }
    }

    eprintln!("Error: certificate was not found after installation.");
    1
}

fn cmd_dev_reload(pid: Option<u32>, cwd: &str, gui_src: Option<&str>) -> i32 {
    let work_dir = std::path::PathBuf::from(cwd)
        .canonicalize()
        .unwrap_or_else(|_| std::path::PathBuf::from(cwd));

    let gui_src_dir = gui_src
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            dirs::home_dir()
                .expect("No home directory")
                .join("Dev/twapp")
        });

    if !gui_src_dir.exists() {
        eprintln!("Error: GUI source not found at {}", gui_src_dir.display());
        return 1;
    }
    if !work_dir.join(".twapp-session.json").exists() {
        eprintln!("Error: No session file in {}", work_dir.display());
        return 1;
    }

    // Step 1: Build GUI
    println!("Building twapp-gui from {}...", gui_src_dir.display());
    let result = std::process::Command::new("npm")
        .args(["run", "tauri", "build"])
        .current_dir(&gui_src_dir)
        .status();

    match result {
        Ok(s) if !s.success() => {
            eprintln!("Build failed — old instance is still running.");
            return 1;
        }
        Err(e) => {
            eprintln!("Build failed: {}", e);
            return 1;
        }
        _ => {}
    }

    // Step 2: Install GUI bundle
    println!("Installing GUI bundle...");
    let binary = gui_src_dir.join("src-tauri/target/release/twapp");
    let install_result = cmd_install_gui(&binary.to_string_lossy());
    if install_result != 0 {
        eprintln!("install-gui failed — old instance is still running.");
        return 1;
    }

    // Step 3: Kill old instance
    if let Some(old_pid) = pid {
        println!("Stopping old instance (pid {})...", old_pid);
        let _ = std::process::Command::new("kill")
            .arg(old_pid.to_string())
            .status();
        std::thread::sleep(std::time::Duration::from_secs(1));
    }

    // Step 4: Start the new window. Sessions kept running in ptyd, so the
    // window reattaches to every one of them.
    println!("Starting twapp...");
    let result = std::process::Command::new("open")
        .args(["-a", &app_bundle::gui_app_path().to_string_lossy()])
        .status();
    let _ = &work_dir;

    match result {
        Ok(s) if s.success() => 0,
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("Error starting twapp: {}", e);
            1
        }
    }
}

/// If `cmd` begins with a `cd <dir> && ...` pattern, return the `<dir>`.
/// Keeps parsing intentionally small: matches a leading `cd `, supports a
/// single-quoted or unquoted bare-word directory, and requires ` && ` right
/// after. Anything more complex is skipped rather than mis-parsed.
pub fn parse_cd_prefix(cmd: &str) -> Option<String> {
    let trimmed = cmd.trim_start();
    let rest = trimmed.strip_prefix("cd ")?;
    let rest = rest.trim_start();
    let (dir, tail) = if let Some(after_quote) = rest.strip_prefix('\'') {
        // Single-quoted path: take everything up to the next unescaped single quote.
        // Bash literal single quotes can't be escaped, but callers sometimes
        // use the `'\''` trick — treat that as part of the path.
        let mut out = String::new();
        let mut chars = after_quote.char_indices();
        let mut end = None;
        while let Some((i, c)) = chars.next() {
            if c == '\'' {
                // peek for the escape pattern '\''
                let next = after_quote.get(i + 1..i + 4);
                if next == Some("\\''") {
                    out.push('\'');
                    chars.next();
                    chars.next();
                    chars.next();
                    continue;
                }
                end = Some(i);
                break;
            }
            out.push(c);
        }
        let end = end?;
        let tail = &after_quote[end + 1..];
        (out, tail)
    } else {
        // Unquoted bare word: up to first whitespace.
        let end = rest.find(char::is_whitespace)?;
        (rest[..end].to_string(), &rest[end..])
    };
    let tail = tail.trim_start();
    if tail.starts_with("&&") {
        Some(dir)
    } else {
        None
    }
}

#[cfg(test)]
mod brief_tests {
    use super::*;

    #[test]
    fn a_new_named_session_never_takes_another_sessions_directory() {
        let dir = std::env::temp_dir().join(format!("twapp-name-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(name_in_use(&dir), None, "an empty directory is free");
        std::fs::write(dir.join(".twapp-session.json"), "{}").unwrap();
        assert!(name_in_use(&dir).unwrap().contains("already uses"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_name_in_use_gets_the_next_number() {
        let used = ["Fix it", "Fix it 2"];
        assert_eq!(first_unused_name("Fix it", |n| used.contains(&n)), "Fix it 3");
        assert_eq!(first_unused_name("Other", |n| used.contains(&n)), "Other");
    }

    #[test]
    fn a_followup_starts_as_its_size_says() {
        let d = std::env::temp_dir().join(format!("twapp-followup-start-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let start = |size| {
            let fields = asks::Fields { context: Some("Do it.".into()), size, ..Default::default() };
            let (ask, _) = asks::add(&d, asks::AskKind::Followup, "Retire the old sync", fields).unwrap();
            followup_start(&ask, "Sync work", false, None)
        };
        let quick = start(Some(asks::FollowupSize::Quick));
        assert!(quick.quick && !quick.separate && quick.effort.is_none());
        let regular = start(Some(asks::FollowupSize::Regular));
        assert!(!regular.quick && !regular.separate && regular.effort.is_none());
        let effort = start(Some(asks::FollowupSize::Effort));
        assert!(!effort.quick && effort.separate);
        assert_eq!(effort.effort.as_deref(), Some("Retire the old sync"));
        assert!(effort.brief.contains("twapp work --name"));
        assert_eq!(effort.name, "Retire the old sync");
        let unsized_ask = asks::Ask { size: None, ..asks::load(&d).remove(0) };
        let unsized_start = followup_start(&unsized_ask, "Sync work", false, None);
        assert!(!unsized_start.quick && !unsized_start.separate, "a follow-up without a size starts as a regular session");
    }

    #[test]
    fn the_directory_line_has_the_form_a_relay_reads() {
        assert_eq!(directory_line("/Users/a/work/x"), "Directory: /Users/a/work/x");
    }

    #[test]
    fn a_brief_or_summary_may_start_with_a_dash() {
        use clap::Parser;
        let list = "- check the retry window\n- answer in the thread";
        let cli = crate::Cli::try_parse_from(["twapp", "work", "--quick", "--name", "help ana", "--brief", list]).unwrap();
        assert!(matches!(cli.command, Some(Commands::Work { brief: Some(ref b), .. }) if b == list));
        let cli = crate::Cli::try_parse_from(["twapp", "done", "--summary", "- ran it"]).unwrap();
        assert!(matches!(cli.command, Some(Commands::Done { summary: Some(ref s), .. }) if s == "- ran it"));
        let cli = crate::Cli::try_parse_from(["twapp", "--cwd", "/w", "--brief", list, "--prefill", "-x"]).unwrap();
        assert_eq!((cli.gui.brief.as_deref(), cli.gui.prefill.as_deref()), (Some(list), Some("-x")));
    }

    #[test]
    fn a_brief_is_the_opening_prompt_or_typed_to_send() {
        let brief = || Some("Run the migrations Sam asked for: https://example.com/thread".to_string());
        assert_eq!(
            deliver_brief("claude --session-id abc".into(), brief(), true),
            ("claude --session-id abc -- \"$TWAPP_BRIEF\"".to_string(), None, brief())
        );
        assert_eq!(deliver_brief("agy".into(), brief(), false), ("agy".to_string(), brief(), None));
        assert_eq!(
            deliver_brief("agy".into(), Some("- run a\r\n\n- then rm -rf b\n".into()), false),
            ("agy".to_string(), Some("- run a - then rm -rf b".to_string()), None),
            "typed on one line, so a shell that gets it runs nothing"
        );
        assert_eq!(
            deliver_brief("agy".into(), Some("run a\x0f\x1b[201~ then\tb\x7f".into()), false),
            ("agy".to_string(), Some("run a [201~ then b".to_string()), None),
            "no control character reaches the line editor"
        );
        assert_eq!(deliver_brief("claude".into(), None, true), ("claude".to_string(), None, None));
    }

    #[test]
    fn the_brief_reaches_the_command_unchanged_through_the_shell() {
        let nasty = "- it's \"quoted\", $(not run) `nor this`\nand a second line";
        // Stands in for a harness: prints its one argument after `--`.
        let harness = "f() { [ \"$1\" = -- ] && [ $# -eq 2 ] && printf %s \"$2\"; }; f";
        let (command, _, value) = deliver_brief(harness.into(), Some(nasty.to_string()), true);
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(&command)
            .env(BRIEF_VAR, value.unwrap())
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), nasty);
    }
}

#[cfg(test)]
mod cd_prefix_tests {
    use super::parse_cd_prefix;

    #[test]
    fn bare_word() {
        assert_eq!(
            parse_cd_prefix("cd /tmp/foo && claude").as_deref(),
            Some("/tmp/foo")
        );
    }

    #[test]
    fn single_quoted() {
        assert_eq!(
            parse_cd_prefix("cd '/tmp/some dir' && claude").as_deref(),
            Some("/tmp/some dir")
        );
    }

    #[test]
    fn no_cd() {
        assert_eq!(parse_cd_prefix("claude --help"), None);
    }

    #[test]
    fn cd_but_no_chain() {
        assert_eq!(parse_cd_prefix("cd /tmp/foo"), None);
    }

    #[test]
    fn leading_whitespace() {
        assert_eq!(
            parse_cd_prefix("   cd /tmp/bar && true").as_deref(),
            Some("/tmp/bar")
        );
    }
}

#[cfg(test)]
mod provider_selection_tests {
    use super::*;

    const CLAUDE: AgentProvider = AgentProvider::Claude;
    const CODEX: AgentProvider = AgentProvider::Codex;

    #[test]
    fn explicit_provider_must_be_configured() {
        assert!(resolve_new_session_provider(&[CLAUDE], Some(CODEX), true).is_err());
        assert_eq!(
            resolve_new_session_provider(&[CLAUDE, CODEX], Some(CODEX), true),
            Ok(ProviderChoice::Chosen(CODEX))
        );
    }

    #[test]
    fn a_single_configured_harness_is_chosen_without_prompting() {
        assert_eq!(
            resolve_new_session_provider(&[CODEX], None, true),
            Ok(ProviderChoice::Chosen(CODEX))
        );
        assert_eq!(
            resolve_new_session_provider(&[CODEX], None, false),
            Ok(ProviderChoice::Chosen(CODEX))
        );
    }

    #[test]
    fn several_configured_harnesses_prompt_only_when_interactive() {
        assert_eq!(
            resolve_new_session_provider(&[CLAUDE, CODEX], None, true),
            Ok(ProviderChoice::NeedsPrompt)
        );
        let error = resolve_new_session_provider(&[CLAUDE, CODEX], None, false).unwrap_err();
        assert!(error.contains("--provider"), "{}", error);
        assert!(error.contains("claude, codex"), "{}", error);
    }
}

#[cfg(test)]
mod resume_recovery_tests {
    use super::*;

    #[test]
    fn cli_retry_starts_an_unwritten_claude_fork_with_its_saved_history() {
        let dir = std::env::temp_dir().join(format!("twapp-cli-retry-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let roots = transcript::TranscriptRoots {
            claude_projects: dir.join("projects"),
            codex_history: dir.join("history.jsonl"),
        };
        let mut parent: session::SessionData = serde_json::from_str(include_str!("../../tests/fixtures/migration/session.json")).unwrap();
        parent.provider = Some(AgentProvider::Codex);
        parent.codex_session_id = Some("codex-456".into());
        let source = dir.join("sessions/rollout-codex-456.jsonl");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(source, include_str!("../../tests/fixtures/migration/codex.jsonl")).unwrap();
        let (mut fork, _) = harness::fork_into_provider(&parent, &dir, &dir, AgentProvider::Claude, &roots).unwrap();
        let id = fork.session_id.clone();
        let retry = prepare_cli_resume(&mut fork, &dir, &roots);
        assert!(retry.command.starts_with(&format!("claude --session-id {}", id)));
        assert!(retry.command.contains("Saved source conversation:"));
        assert!(fork.last_resumed.is_some());
        session::write_session(&dir, &fork).unwrap();
        assert_eq!(session::read_session(&dir).unwrap().session_id, id);
        let transcript = roots.claude_transcript(&fork.claude_cwd, &id);
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(transcript, include_str!("../../tests/fixtures/migration/claude.jsonl")).unwrap();
        let resumed = prepare_cli_resume(&mut fork, &dir, &roots);
        assert!(resumed.command.starts_with(&format!("claude --resume {}", id)));
        assert!(!resumed.command.contains("Saved source conversation:"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod wake_tests {
    use super::*;

    fn session(key: &str) -> serde_json::Value {
        let snapshot: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/status/wake-snapshot.json")).unwrap();
        snapshot["sessions"].as_array().unwrap().iter().find(|s| s["key"] == key).unwrap().clone()
    }

    fn by_pid(view: &serde_json::Value) -> Option<String> {
        view.pointer("/status/harness_pid").and_then(serde_json::Value::as_u64).map(|pid| format!("pid {}", pid))
    }

    #[test]
    fn a_claude_session_is_reachable_once_it_listens_for_messages() {
        assert_eq!(wake_progress(&session("/work/starting"), &by_pid), WakeProgress::Waiting("starting".into()));
        assert_eq!(wake_progress(&session("/work/prompt"), &by_pid), WakeProgress::Waiting("needs approval".into()));
        assert_eq!(wake_progress(&session("/work/reachable"), &by_pid), WakeProgress::Reachable("pid 4242".into()));
    }

    #[test]
    fn another_harness_is_done_waiting_once_it_runs() {
        assert_eq!(wake_progress(&session("/work/codex-starting"), &by_pid), WakeProgress::Waiting("starting".into()));
        let no_address = |_: &serde_json::Value| None;
        assert_eq!(wake_progress(&session("/work/codex"), &no_address), WakeProgress::NoMessages("Codex".into()));
    }

    #[test]
    fn an_agent_that_stopped_fails_the_wait() {
        assert_eq!(
            wake_progress(&session("/work/shell"), &by_pid),
            WakeProgress::Failed("its agent exited to a shell prompt: exit 1".into())
        );
        assert_eq!(wake_progress(&session("/work/exited"), &by_pid), WakeProgress::Failed("its agent stopped".into()));
    }

    #[test]
    fn memory_reads_as_the_resources_view_writes_it() {
        assert_eq!(format_kb(900), "900 KB");
        assert_eq!(format_kb(312_000), "305 MB");
        assert_eq!(format_kb(1_572_864), "1.5 GB");
    }
}

#[cfg(test)]
mod install_skill_tests {
    use super::*;

    fn home(harnesses: &[&str]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("twapp-skills-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        for harness in harnesses {
            std::fs::create_dir(dir.join(harness)).unwrap();
        }
        dir
    }

    fn installed(home: &std::path::Path) -> Vec<String> {
        install_skills_in(home)
            .unwrap()
            .iter()
            .map(|f| f.strip_prefix(home).unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn each_harness_gets_its_skills_and_a_matching_file_is_left_alone() {
        let home = home(&[".claude", ".codex"]);
        assert_eq!(
            installed(&home),
            [
                ".claude/skills/twapp/SKILL.md",
                ".claude/skills/twapp/CHANGES.md",
                ".claude/skills/twapp-switch-login/SKILL.md",
                ".claude/skills/twapp-switch-login/stopped.py",
                ".codex/skills/twapp/SKILL.md",
                ".codex/skills/twapp/CHANGES.md",
            ]
        );
        assert!(installed(&home).is_empty());

        let script = home.join(".claude/skills/twapp-switch-login/stopped.py");
        std::fs::write(&script, "an older version").unwrap();
        assert_eq!(installed(&home), [".claude/skills/twapp-switch-login/stopped.py"]);
        assert!(std::fs::read_to_string(&script).unwrap().contains("twapp status --json"));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_harness_that_is_not_installed_gets_nothing() {
        let home = home(&[".codex"]);
        assert_eq!(installed(&home), [".codex/skills/twapp/SKILL.md", ".codex/skills/twapp/CHANGES.md"]);
        assert!(!home.join(".claude").exists());
        std::fs::remove_dir_all(&home).unwrap();
    }
}

#[cfg(test)]
mod status_row_tests {
    use super::one_line;

    #[test]
    fn a_summary_is_shown_on_one_line_and_cut() {
        assert_eq!(
            one_line("- Ran the migration\n- Answered in\tthe thread:  https://x/1\n", 100),
            "- Ran the migration - Answered in the thread: https://x/1"
        );
        assert_eq!(one_line("abcdef ghij", 6), "abcde…");
    }
}

#[cfg(test)]
mod starter_tests {
    use super::starter;
    use crate::gui::hub::session_key;

    fn temp_dir(tag: &str) -> String {
        let dir = std::env::temp_dir().join(format!("twapp-starter-{}-{}", tag, uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.to_string_lossy().to_string()
    }

    #[test]
    fn a_session_started_from_another_is_listed_under_it() {
        let (here, new) = (temp_dir("here"), temp_dir("new"));
        let own = session_key(&new);
        assert_eq!(starter(Some(&format!("{}/", here)), false, &own), Some(session_key(&here)));
        assert_eq!(starter(Some(&here), true, &own), None, "--separate");
        assert_eq!(starter(Some(&new), false, &own), None, "twapp work on the session's own ticket");
        assert_eq!(starter(None, false, &own), None, "run outside every session");
        assert_eq!(starter(Some(""), false, &own), None);
    }

    #[test]
    fn work_takes_separate_and_ungroup_takes_a_directory() {
        use clap::Parser;
        let cli = crate::Cli::try_parse_from(["twapp", "work", "--name", "x", "--quick", "--separate"]).unwrap();
        assert!(matches!(cli.command, Some(super::Commands::Work { separate: true, quick: true, .. })));
        let cli = crate::Cli::try_parse_from(["twapp", "work", "--name", "x", "--effort", "Partner cutover"]).unwrap();
        assert!(matches!(cli.command, Some(super::Commands::Work { effort: Some(ref e), .. }) if e == "Partner cutover"));
        let cli = crate::Cli::try_parse_from(["twapp", "group", "--backfill", "--yes"]).unwrap();
        assert!(matches!(cli.command, Some(super::Commands::Group { backfill: true, yes: true, under: None, .. })));
        let cli = crate::Cli::try_parse_from(["twapp", "group", "--under", "/w/lead", "--dir", "/w/a"]).unwrap();
        assert!(matches!(cli.command, Some(super::Commands::Group { under: Some(ref u), .. }) if u == "/w/lead"));
        assert!(crate::Cli::try_parse_from(["twapp", "group"]).is_err());
        assert!(crate::Cli::try_parse_from(["twapp", "group", "--under", "/w", "--yes"]).is_err());
        let cli = crate::Cli::try_parse_from(["twapp", "ungroup", "--dir", "/w"]).unwrap();
        assert!(matches!(cli.command, Some(super::Commands::Ungroup { dir: Some(ref d) }) if d == "/w"));
    }
}

#[cfg(test)]
mod session_dir_tests {
    use super::{target_dir_from, session_dir_from};
    use std::path::PathBuf;

    #[test]
    fn a_command_reaches_the_session_running_it_from_any_directory() {
        let elsewhere = PathBuf::from("/w/worktree");
        assert_eq!(session_dir_from(None, elsewhere.clone(), Some("/s/main".into())), PathBuf::from("/s/main"));
        assert_eq!(session_dir_from(Some("/s/given"), elsewhere.clone(), Some("/s/main".into())), PathBuf::from("/s/given"));
    }

    #[test]
    fn outside_a_session_terminal_the_working_directory_is_the_session() {
        let here = PathBuf::from("/w/here");
        assert_eq!(session_dir_from(None, here.clone(), None), here);
        assert_eq!(session_dir_from(None, here.clone(), Some(String::new())), here);
    }

    #[test]
    fn closing_and_deleting_take_only_the_named_directory() {
        let worktree = PathBuf::from("/w/worktree");
        assert_eq!(target_dir_from(None, worktree.clone()), worktree);
        assert_eq!(target_dir_from(Some("/s/given"), worktree), PathBuf::from("/s/given"));
    }

    /// Every `--dir` says which rule its command follows, so a new command
    /// has to pick one: the commands that close, stop, wake or delete a
    /// session take only the named directory (`target_dir`); those that go
    /// through the window's sessions take the named ones or all; the rest
    /// reach the running session (`session_dir`).
    #[test]
    fn every_dir_flag_names_the_rule_its_command_follows() {
        use clap::CommandFactory;
        const NAMED_ONLY: &[&str] = &["twapp close", "twapp suspend", "twapp wake", "twapp archive", "twapp unarchive", "twapp delete"];
        const EVERY: &[&str] = &["twapp remote-control restore"];
        fn walk(cmd: &clap::Command, path: &str, seen: &mut Vec<String>) {
            for arg in cmd.get_arguments().filter(|a| a.get_id() == "dir") {
                let help = arg.get_help().map(|h| h.to_string()).unwrap_or_default();
                let named_only = NAMED_ONLY.contains(&path);
                let want = if named_only {
                    "(default: current directory)"
                } else if EVERY.contains(&path) {
                    "(default: every session"
                } else {
                    "(default: this terminal's session, else the current directory)"
                };
                assert!(help.contains(want), "{} --dir: {:?} should say {:?}", path, help, want);
                seen.push(path.to_string());
            }
            for sub in cmd.get_subcommands() {
                walk(sub, &format!("{} {}", path, sub.get_name()), seen);
            }
        }
        let mut seen = Vec::new();
        walk(&crate::Cli::command(), "twapp", &mut seen);
        for name in NAMED_ONLY.iter().chain(EVERY) {
            assert!(seen.iter().any(|p| p == name), "{} has a --dir", name);
        }
    }
}
