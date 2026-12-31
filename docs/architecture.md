# twapp architecture

twapp is one window that hosts every running agent session. Sessions appear in a
rail with live state, and switching between them is instant. twapp helps the user
keep track of their own sessions. It never drives the sessions or tells an agent
what to do.

## Processes

| Process | What it is | Lifetime |
|---|---|---|
| `twapp` (GUI) | The single Tauri window: the rail, the terminals, the per-session panel, the overview, settings. It also runs the status engine and the summarizer. | Started from Spotlight, the dock, or a CLI command. Quitting it or reloading it does not stop any session. |
| `twapp ptyd` | A headless PTY host with no webview. It owns every session's pseudo-terminal and keeps a ring buffer of recent output for each one. | Spawned detached by the GUI when its socket is not answering. It exits on its own once no PTY is alive and no client has been connected for a minute. |
| `twapp <command>` (CLI) | Short-lived commands (`work`, `resume`, `sessions`, `note`, `ticket`, ...). Commands that open a session hand it to the GUI over the hub socket, and start the GUI when it is not running. | One invocation. |

Splitting the PTYs out of the GUI is what lets the GUI restart without killing
agents: an update, a crash or a dev reload of the GUI reconnects to `ptyd` and
replays each session's buffer into a fresh terminal.

Both sockets live in `~/.config/twapp/run/` (mode `0700`): `ptyd.sock` and
`hub.sock`.

## Session identity

A session is a working directory holding `.twapp-session.json`. The absolute
path of that directory is the session key everywhere: the hub socket, `ptyd`,
the status engine, the summary cache and the frontend store. Each hosted
session has a `main` tab running the harness and can have extra plain-shell
tabs (`tab-1`, `tab-2`, ...).

The session file names the harness conversation a start resumes. Claude moves
a running process to a new conversation id on `/clear`, on `/resume`, and when
a compaction continues in a new conversation, so the status poll reads the
`~/.claude/sessions/<pid>.json` file of the session's own Claude process and
records its `sessionId` and `cwd` in the session file when they differ. Only
the process under the session's shell counts: other Claude runs in the same
directory have conversations of their own.

Per-session data stays in the working directory: the session file, notes
(`.twapp-notes*.json`) and the linked ticket.

## ptyd protocol

`ptyd` speaks length-prefixed frames on `ptyd.sock`: a 4-byte big-endian length,
a 1-byte kind, then the payload.

| Kind | Payload | Direction |
|---|---|---|
| `1` control | UTF-8 JSON (`Request`, `Response` or `Event`) | both |
| `2` output | 8-byte big-endian PTY id, then raw bytes | ptyd to client |
| `3` replay | Same as output, for buffered bytes sent by `Attach` | ptyd to client |

The first request on a connection is `Hello { protocol }`. `ptyd` answers with
its protocol number, binary version and pid. A client that sees a different
protocol number does not send anything else. The GUI then offers to restart the
host, which stops the sessions it holds.

Requests: `Spawn`, `Write`, `Resize`, `Kill`, `List`, `Attach`, `Detach`,
`Shutdown`. `Spawn` takes the session key, tab, cwd, environment, size, and an
optional command and prefill. `ptyd` starts a login shell, waits for its output
to settle, types the command, and then types the prefill without a newline, so
the harness drops back to a shell when it exits. `Attach` with `replay: true`
first sends the PTY's ring buffer as output frames, then streams live output.
Output reaches only the clients attached to that PTY. `Exited { pty, code }` is
an event.

Every PTY has these environment variables:

- `TWAPP_SESSION_KEY`: the session directory.
- `TWAPP_SESSION_ID`: the twapp session id.
- `TWAPP_AGENT_TAB=1`, on the main tab only, where the agent runs: `twapp done`
  tells the agent's call from one in a shell tab of the same session.

Inherited `CLAUDECODE` and `CLAUDE_CODE_*` variables are removed. A harness that
inherits them from a parent Claude session writes neither a status file nor a
transcript.

Replayed output arrives in its own frame kind (`3`), so a client can tell it
from live output: the GUI sends replays only to the terminal that asked, and
feeds only live output to the status engine. A client that falls too far behind
is disconnected; it reconnects and replays.

After a replay the GUI resizes the PTY one column narrower and then back. The
harness TUIs redraw completely on a size change, so the screen is correct even
when the ring buffer started partway through a frame.

Each terminal's output reaches the page on its own Tauri channel. Tauri numbers
the messages and the page applies them in that order. A message under 1 KiB is
delivered with the script that announces it; a larger one is fetched by the page
in a second request. Tauri's page script retries a failed fetch once, but the
backend hands each message over only once, so a fetch that failed after the
handover is retried for nothing and the message is never delivered, with only a
console error. With Tauri's own receiving `Channel`, every later message then
waits on the missing one forever: the terminal shows nothing more while its
keys still reach the session, and only a new channel (a new session, or a
restarted window) shows output again. The page's receiver
(`hub/outputChannel.ts`) keeps the order but gives up on a message that has not
arrived after five seconds while later ones wait. The terminal then attaches
again on a new channel, which clears its screen and replays the PTY's buffer as
any attach does. A terminal off screen attaches again too, so it stays current
and the backend stops sending to a channel nobody reads. A terminal that loses
another message within ten minutes of the last waits 5 s, then 10 s, doubling up
to five minutes, so a delivery that keeps failing cannot replay in a loop; it
says so on its screen, and showing it tries at once. The receiver speaks Tauri's
channel protocol, which is not public API, so `tauri` and `@tauri-apps/api` are
pinned to exact versions.

The window logs to `~/Library/Logs/com.piekstra.twapp/twapp.log` (twapp's lines
at info and above, other crates' warnings, two files of at most 1 MiB): losing
and regaining `ptyd`, the first of a run of requests `ptyd` did not answer
within ten seconds and how many it missed once it answers again, input and
resizes that could not be delivered (once per tab until one succeeds), a
terminal that attached again after a lost message, a lost WebGL context, and
the page's console errors and warnings, at most 20 a minute. A log that cannot
be opened leaves the window running without one. What the page sends goes
through `hub_log`, which takes at most 60 lines a minute, cuts each to 1000
characters and writes control characters as escapes, so page text cannot forge
a line. A console message's text arguments are written, each clipped to 500
characters; its byte arguments are described by their size and never written. `ptyd` logs to `~/.local/state/twapp/ptyd.log`.
Restart Window (the twapp menu and the palette) quits the window and opens it
again, and says on screen when it could not; the sessions keep running in
`ptyd`.

## Status engine

The status engine derives one state per hosted session from signals it already
has access to. None of them need the user to install or configure anything.

| State | Meaning |
|---|---|
| `starting` | The PTY exists and the harness has not reported yet. |
| `working` | The harness is running a turn. |
| `needs_approval` | The harness is showing a permission or other dialog that blocks until the user answers. |
| `your_turn` | The turn finished and the harness is waiting for input. |
| `errored` | The last turn ended with an API or harness error. |
| `shell` | The harness exited and the tab is back at a shell prompt. |
| `exited` | The PTY is gone. |
| `suspended` | Known to the hub but its agent is not running: restored from the last run, or stopped by Stop in Resources or `twapp suspend`. |

A session needs attention when it is `needs_approval`, when it is `your_turn`
or `errored` and the user has not viewed it since that state began, or when a
blocker update arrived since the user last viewed it. The session
on screen in the focused window counts as viewed. The rail and the dock badge
count those sessions.

The dock icon also has a progress bar (`dock_progress` in `gui/hub.rs`) while
a command running in any session not parked says how far it is, from a status
feed or OSC 7501. There is one bar for all of them, so it follows the one least
far along and fills as the last finishes. It is yellow while that one waits on
the user, and goes when nothing running reports progress.

Signals, in priority order per harness:

- **Claude Code**
  - `~/.claude/sessions/<pid>.json`, matched to the harness process under the
    PTY: `status` is `busy`, `idle`, `shell` or `waiting`, and `waitingFor`
    says why. `shell` is no turn, but a command running: one the agent left
    in the background, or the user's own `!` command.
    Files left behind by crashed sessions are ignored unless their pid is alive
    and descends from the session's shell. Its `waiting` comes first; a
    blocked OSC 7501 record (below) comes before its `busy` and `idle`,
    because Claude Code reports its folder-trust prompt that way before it
    writes a status file at all.
  - The transcript tail: `stop_reason: end_turn` followed by
    `system/turn_duration` marks a finished turn. Also read from it: the
    `ai-title`, the latest `away_summary`, and the last assistant text.
  - Subagents under `<transcript>/subagents/` (forks, background agents):
    one counts as running while its last assistant message is not a
    finished turn and its transcript changed in the last 30 minutes. A
    session whose turn ended while its agents still run stays `working`,
    because Claude resumes on its own when they report back; the agents'
    descriptions show in the details and go to the summarizer. So does one
    whose background commands still run (`shell`). In both cases the state
    says how many run, which it never does during a turn, and that is how
    the window knows the session takes an answer now (`takes_messages`).
  - Runs (`status/runs.rs`): the commands the agent runs with its Bash tool
    and the monitors it starts, read from the transcript a few lines at a
    time (the first reading takes its last 4 MiB, later ones only what was
    written since; lines without a tool call, a tool result or a task
    notification are passed over unparsed). A foreground call runs until its
    `tool_result`; a result whose `toolUseResult` carries `backgroundTaskId`
    (asked for, or moved to the background by its timeout) or a monitor's
    `taskId` leaves it running as a task, with `backgroundOutputPath` as its
    output file (older transcripts name it only in the result's text). A
    task ends at the `<task-notification>` Claude Code queues for it
    (`queue-operation` enqueue, and again as a `queued_command` attachment
    when delivered): `completed` or `failed` with the exit code its summary
    names, `killed`, or `stopped` for tasks a previous process left behind,
    several to one notification. A monitor's notifications without a status
    are its events; the latest is kept. A result that is an error with
    `Exit code N` first is a failure; any other error (a refused permission,
    a rejected call) ended it without an exit code, as `[Request interrupted
    by user` does for a foreground call. Claude Code records nothing when a
    task is stopped from its own UI, so a running background shell counts
    as stopped once no process below the harness has its output file as
    standard output for 10 seconds (`proctree::stdout_path`, which reads a
    process's fd 1 with `proc_pidfdinfo`); a record arriving later still
    ends it as it says, a result as well as a notification. Every run still going is stopped when the harness
    exits, or when it began before the harness process did
    (`startedAt` in its status file). A poll whose process table is empty (a
    failed `ps`) ends nothing. `SessionStatus.runs` lists at most 12 of these
    agent runs: the ones running, newest first, then those that ended in the
    last half hour; a foreground call that took under 10 seconds is never
    listed or kept. Programs in shell tabs come after them, in any harness's
    session (below). Codex rollouts can include shell calls and results or
    execution events. The reader joins these by call ID in one rollout.
    Providers that delay writing until completion cannot report a live run
    this way. Status feeds remain independent of the rollout.
  - The terminal title: a `◐`/`◑` prefix means the harness is working. `✳`
    marks both idle and a pending dialog, so the title never decides
    `needs_approval` alone.
- **Codex**
  - A blocked OSC 7501 record (below), which Codex sends unasked for its
    approval prompts, its startup hooks prompt included.
  - The rollout tail in `~/.codex/sessions/`: `task_started`, `task_complete`
    and `turn_aborted` events.
  - The terminal title: a braille spinner prefix means the harness is working.
  - Desktop notifications Codex emits in the PTY (OSC 9) when it requests
    approval.
- **Antigravity**
  - A blocked or working OSC 7501 record, should it send one, then the
    terminal title and PTY output activity.
- **Every harness**
  - OSC 7501, the Program Status Protocol (`status/program.rs`, revision 0.4
    of https://www.superlogical.com/rex/docs/build/program-status): the main
    tab's records are the harness's own. Any blocked record means
    `needs_approval`, its message as the detail (the root's when the root is
    blocked), unless the title shows the working spinner, which means the
    harness moved on; a working record counts as `working` where the
    harness's own files say nothing. The records follow the protocol: each
    report replaces its record, `clear` removes a record and everything
    under it, a child without `app` takes its ancestor's, a report that
    breaks a rule (an unknown state, a bad id, bad base64, a control
    character in its text, a limit) is dropped whole, and working and
    blocked records go when the harness process exits.
  - OSC 9 and OSC 777 notification sequences mark the session as needing
    attention.
  - PTY exit and the process tree decide `shell` and `exited`.

Claude Code sends `OSC 7501 ; ?` when it starts and reports only if the
terminal answers. The hub answers (`ESC ] 7501 ; ? ESC \`, `program::QUERY_REPLY`)
for every tab as it receives the bytes from `ptyd` and before it passes them
to the page: once for the queries in one chunk of output, and not again
within 250 ms (`program::QueryAnswers`, `ANSWER_EVERY`), so output that
repeats the sequence (a file printed with `cat`) cannot flood the write
queue. The answer then reaches the program ahead
of xterm.js's answer to the device-attributes request (`CSI c`) the program
sends right after the query, which a program reads as "not supported" when it
arrives first. xterm.js has no handler for OSC 7501 and answers nothing for
it. Replayed output is never scanned, so a reattach does not answer a query
twice. The records live only in the window's memory and are not rebuilt from
a replay, so after the window restarts a harness still at a prompt it
reported once (Claude's folder trust, Codex's startup hooks) is read from
its other signals until it reports again.

A program in one of the session's other tabs that reports with OSC 7501 (a
command-line tool such as `mup`, run by hand) is listed among the session's
runs (`RunKind::Program`, `program::Records::runs`): its title or app as the
label, its message as the latest words, its progress, and what it waits on.
Each tab keeps its own records (`program::TabPrograms`). Its working and
blocked records go when the tab's shell has no process running under it, as
the protocol has a terminal drop them when the program exits
(`TabPrograms::sweep`); its done, error and idle records stay listed for
half an hour. A report for a record that already ended starts a new run
with its own start, as when the same tool runs again later in the tab. A
run that waits on the user leads the pill, which says so in its head, and a
screen reader hears it once.

Status feeds (`status/feeds.rs`, https://github.com/piekstra/status-feed)
carry what the programs the agent runs report. Its Bash tool gives them no
terminal, so their OSC 7501 reports never reach the window; a program that
writes a feed appends one JSON line per change to `<run>.jsonl` in the
directory `STATUS_FEED_DIR` names. The agent's tab gets its own directory,
`~/.local/state/twapp/feeds/<digest of the session key>/`, made owner-only
when the tab starts (`feeds::prepare`) and removed when the session is
closed, archived (a finished quick task's archive included) or deleted
(`feeds::remove`), or forgotten after a failed wake. The root is twapp's
own: when the window starts, `Hub::restore` sweeps it (`feeds::sweep`), and
any entry that is not an open session's directory and has not been written
for 24 hours is removed, a link without following it.
Shell tabs get none: a program there has the terminal and reports over OSC
7501, so it would be listed twice. Each poll lists the directory and reads,
with the `status-feed` crate's `read_file` (this user's regular files only,
without following links, bounded), only the files whose size, modification
time or inode changed. The file of a run that is not running
(ended, lost or unknown), and a file that is not a feed, is removed 24 hours
after its last write.

A command that reads a pull request's checks (`gh pr checks`, usually with
`--watch`) gets those checks as its feed (`status/gh_runs.rs`), unless a
program's own feed already describes it. The pull request is the last `gh pr
checks` in the command: a pull request URL, or a number with `-R`/`--repo`, or
else the repository of a pull request URL with that number elsewhere in the
command. Plain shell assignments earlier in the command (`r=owner/repo; ... -R
$r`) are expanded first. One without a repository (the working directory's) is
not read. The window reads `gh pr view --json title,url,statusCheckRollup` on
the same schedule as a run below. Each check is a record, failed, waiting and
unfinished ones first; a skipped check, and an older run of a check that ran
again, are left out. The checks have ended when every one has finished, and
none yet (just after a push) counts as still to come. The progress is the
share of checks finished, and the pull request's checks page is its link.

A command that waits on a GitHub Actions run (`gh run watch`, or a script that
starts a workflow and waits) gets the run's jobs as its feed, unless a
program's own feed already describes it. The
run is the last `https://github.com/<owner>/<repo>/actions/runs/<id>` in the
command or in the last 64 KiB of its output file, which `gh workflow run` and
`gh run watch` print. The window reads the run and its jobs with `gh api` on a
thread of its own, at most every 20 seconds while the command runs, and once
the command ended until a read made after that succeeds; a run GitHub reports
completed is not read again by a command that saw that (a re-run keeps the
run's id, so a command started after it reads it again). A read that fails
leaves what was last read, and is logged once per run until it changes. Each job is a record (working with the step it is on, waiting for a
runner, waiting for a deployment review, done or failed), the command's
progress is the share of steps done, and the run's page is its link.

Each feed run is tied once to the agent's run it came from: while its
process runs, to the background shell whose output file the process, or an
ancestor of it below the harness, has as standard output
(`proctree::stdout_path`); else to the one foreground shell running, if
exactly one began no later than the run. A tie holds after the process
ends. A run whose process runs outside the harness's tree, or that is tied
to nothing, is listed on its own (`RunKind::Feed`) while it runs, while its
end waits on a person, and for half an hour after it ended unless it lasted
under 10 seconds. When several runs tie to one command (`a && b`), the latest
started shows on it and the others are listed on their own. A run whose
`parent` names another run in the directory shows under that run.

A command that writes no feed gets one from `twapp progress "<title>" -- <command>`
(`cli/progress.rs`): it passes the command's output through unchanged, reads
how far it is from lines such as `8,500 of 22,303` (or `--match`), and exits
with the command's code. SIGTERM is always
passed on. SIGINT and SIGHUP are too, except when twapp is in a terminal's
foreground group, where the terminal has sent them to the command itself; to
stop it from another process, use SIGTERM.
The session context and the twapp skill tell agents to use it for long work.

A run's condition comes from the crate (`Feed::condition` for
`Here::this_host`): running, ended, lost (no end and no process), or unknown
(written in another boot session or pid namespace, as every unfinished run
reads after a reboot). Unknown is shown as lost: neither keeps its working or
blocked records or its actions (`Feed::live`, `Feed::live_actions`). An ended
run keeps its done and error records, and its blocked records and their
actions while a blocked end still waits. `Run.feed` carries what the window
shows: app, version, title, condition, the root record, the other records
(each before those beneath it, records beside each other in the order of
their latest report, then by name), links, the actions that apply, the
latest five notes, the end, and the runs it started. `Run.progress` comes
from the root record; `Run.waiting` and `Run.last_event` from the first
blocked record (the root first, then the run's others, then the runs it
started), else the root's message, the latest working record's, or the end's.
Text from a feed is shown as text, without invisible format characters, and
clipped to 300 characters; a command is shown as written, since the crate
refuses one that holds such characters. A link shows the host its URL opens
beside its label, and a URL that is not http(s) is plain text, not a link.

The harness process is found by walking the process tree from the PTY's shell.
The engine re-reads the process tree and status files every two seconds while
the GUI is open. It reads transcripts only when their size changes.

The same `ps` call carries each process's resident memory and %CPU. Every
fifth poll (ten seconds) the hub totals them over the shells of every live tab
of each session, main or not, and everything below them, and sends the totals
that changed as one `hub:resources` event (key to `resources`). The frontend
keeps them apart from the session list, so a refresh re-renders only what
reads them. A session loses its reading as soon as its last terminal goes
(closed, exited or a terminal host gone); a live shell missing from the table
(a failed `ps`) keeps the last reading rather than reading as zero. A
process belongs to the session whose terminal started it, so work a harness
hands to a daemon outside that tree, such as detached background tasks, is not
counted.

## Summaries

Every session carries a headline, a short description of what it is doing, and
what it needs from the user, if anything. The summarizer produces these with
the user's preferred harness, run headless, and does nothing to the session
itself.

- **Free text first.** Until a model summary exists, the rail shows the
  harness's own title (Claude `ai-title`, Codex thread title), then the last
  assistant message.
- **When a summary runs.** A summary is requested when a session enters
  `your_turn`, `needs_approval` or `errored`, unless the user is looking at
  it in the focused window; that session is summarized when the user
  selects another one or the window loses focus. The cached summary is reused when
  the transcript has not grown and the state is the one it was written for.
  Requests are debounced per session and run one at a time.
- **Main effort and tangents.** The summarizer names the session's main
  effort and, when the current work is a detour from it, the tangent, reusing
  the title of a tangent it saw before (the known titles go in the input). For
  a transcript longer than the tail, one pass over its user lines supplies the
  opening prompt (the message from another session, when one started it),
  up to six prompts spread across the session, and the
  harness's latest compaction summary; when the excerpt budget is tight, the
  newest assistant message outranks them, and the earlier prompts go first,
  then the recap, then the opening prompt. Each model summary is folded into
  `.twapp-yaks.json`: a tangent seen again is the same yak; one reported done,
  or named in `finished_tangents` (known tangents the excerpt shows were
  completed, which the summarizer answers from the known-tangents list in its
  input), is shaved, including one set aside earlier; one the work left
  without either is set aside. A tangent finished outside the excerpt stays
  set aside. Transcript growth
  since the previous summary counts toward the current tangent. The log also keeps, per local day,
  the number of summaries and the transcript growth, split by whether the
  summary found a tangent; the Yaks report (`hub_yak_report`) sums those days
  across every session on disk and every hosted session.
- **Ticket.** The same call names the ticket (a Jira key or `owner/repo#N`)
  the main effort is worked under, when the excerpt shows the work is for it.
  A key the input does not contain as a whole token is dropped. A session with
  no ticket gets that one linked, fetched like `twapp ticket link` and
  recorded as `linked_by: auto` in `.twapp-ticket.json`. A ticket linked that
  way moves to another once two summaries in a row name the other one. A
  ticket the user or an agent linked is never replaced; the panel offers the
  other one with Link and Dismiss. Dismissing it, or unlinking an automatic
  link, keeps that ticket from being linked or offered again for the session
  (`dismissed_tickets` in `hub.json`). A ticket whose fetch fails is not tried
  again while the window runs.
- **Name suggestions.** The same call returns a suggested name when the
  session's name no longer describes its work. The panel offers it with Rename
  and Dismiss; a suggestion matching the current name or one the user
  dismissed (kept per session in `hub.json`) is not shown. Nothing renames a
  session without the user accepting.
- **Input.** A condensed transcript tail: the latest user prompt, the last few
  assistant messages, the tools used, the harness title, plus the ticket key and
  title, and the session state in words when the transcript cannot show it (an
  open permission prompt, an error). It is capped at a fixed character budget.
- **Commands.**
  - Claude: `claude -p --model <summary model> --no-session-persistence
    --tools "" --strict-mcp-config --safe-mode --disable-slash-commands
    --max-turns 1 --output-format json`.
  - Codex: `codex exec --ephemeral --skip-git-repo-check --ignore-user-config
    --ignore-rules -s read-only`.
  - Both run with a system prompt that asks for a JSON object, in an
    environment with the `CLAUDE*` variables removed.
- **Cache.** Summaries are cached in `~/.local/state/twapp/summaries/`, keyed by
  session key, with the transcript size they were built from.
- **Staleness.** A summary is written when a turn ends, so through the next
  turn it would still say what the session needed then. `summary::is_stale`
  marks it stale while the session is working or waiting on an approval and
  its transcript's length differs from the one the summary was built from (a
  summary the cache kept, or one written for the approval it waits on, still
  matches). The window computes the same in `currentSummary` (`hub/api.ts`)
  from each live status, and the session view carries the backend's verdict
  as `summary_stale` for `twapp status --json`. While it is stale, the rail,
  the panel, the collapsed status line, the overview cards, `twapp status` and
  triage use the harness's title or last message instead of the headline,
  doing and needs; the panel keeps the main effort and tangent.
- **Settings.** `summaries.provider` (`auto`, `claude`, `codex`, `off`),
  `summaries.model` and `summaries.daily_limit` in `config.yaml`. `off` keeps
  the free text.
- **Usage.** Every summary and triage call goes through a metered runner that
  appends its tokens, cost and duration to `~/.local/state/twapp/usage.jsonl`
  and refuses calls past the daily limit (the summarizer then writes a free
  summary). The overview compares the ledger's last seven days with the
  tokens the user's Claude transcripts (subagents included) recorded over the
  same days, both counted as input, cache writes and output.

The overview's **Triage** action sends every hosted session's state, wait time
and summary to the same harness in one call. It returns an ordered list of which
sessions to look at and why, plus observations (a session waiting a long time,
two sessions on the same ticket, a finished session that could be closed). The
result is advice shown to the user; twapp takes no action from it.

## Journal

The journal keeps one entry per work day, written from every session's
activity, so days can be read back and summarized into weeks, months and
years. A work day runs from 4 AM to 4 AM local time (`journal::DAY_START_HOUR`),
so work past midnight counts toward the day it continues. Everything lives
under `~/.local/share/twapp/journal/`.

- **Trail.** Each summary the window receives is appended to
  `activity/<day>.jsonl` with the session, its effort, ticket, headline, main
  effort and tangent. A summary that repeats the session's previous headline
  is not appended again.
- **Programs.** When a command whose program writes a status feed ends, the
  window appends how it ended to `programs/<day>.jsonl`, once per run: the
  session, the program, what it did, its outcome and its last message. The feed
  itself goes with its session or after a day, before the entry is written. A
  program that does not name its work (its run has no title) is left out, and a
  day with nothing but programs counts as having no activity.
- **Facts.** An entry's facts are gathered for the day from the trail and the
  session directories: the prompts typed that day and the agent's closing
  message of each turn (Claude transcripts, Codex `history.jsonl` prompts),
  notes written that day, how the programs its agent ran ended, the day's tangents and tangent share from
  `.twapp-yaks.json`, and the blockers opened, noted, changed or resolved that
  day or still open when it ended. The facts are saved with the entry, and
  writing an entry again keeps sessions an earlier write recorded, so an entry
  outlives a deleted session.
- **Digest.** One headless harness call per entry turns the facts into a
  headline, a paragraph overview, at most five concise summary bullets, and the day's efforts with what was done and where
  each stands. Blockers, tangents and the session list are shown from the
  facts, not the digest. Journal calls go through the usage ledger as kind
  `journal` but are not refused by `summaries.daily_limit`, and have a longer
  timeout than summaries.
- **When entries are written.** At start and whenever a new work day begins,
  the window writes entries for finished days with activity in the last two
  weeks that have none, most recent first, a few per pass. A finished day's
  entry is kept as written unless the user rewrites it. Today's entry is
  written only on request, and is marked as written before the day ended.
- **Periods.** A week or month is summarized from its days' digests, a year
  from its months', into `periods/<id>.json` (`2026-W39`, `2026-09`, `2026`).
  A past day with activity and no entry gets one first. A period is written
  again when the digests it covers changed.
  Summary bullets are presentation and do not affect the period's input hash;
  its legacy field order is preserved so adding the bullet view does not rewrite
  cached summaries. Older entries derive bullets from saved effort status/outcomes
  on read without rewriting their files or calling a model.
- **Files.** `days/<day>.json` and `periods/<id>.json` hold the facts and
  digest; the `.md` beside each is the same entry for reading, which is what
  an agent reads to look back over a stretch of work.
- **Surfaces.** The Journal tab in the overview (`hub/Journal.tsx`,
  `hub_journal_days`, `hub_journal_day`, `hub_journal_period`) and
  `twapp journal [day|period]` (`--list`, `--json`, `--path`, `--regenerate`, `--paragraph`).
  Both show bullets by default and retain the paragraph alternative. The UI keeps
  detailed efforts and recorded activity expandable in bullet mode. Newly written
  Markdown files contain both summary forms and the full details.

## Decisions, actions and follow-ups

What a session needs from the user, as opposed to what it waits on outside
itself (blockers), is kept in `.twapp-asks.json` (`cli/asks.rs`):

- a **decision**: a question only the user can answer, with optional
  choices and context, facts (`--fact "Label=value"`, at most 20, shown as
  a table; adding the item again with `--fact` replaces them, `--no-fact`
  removes them) and the session's recommendation and why (`--recommend`,
  `--why`; `--no-recommend` removes it, and one naming an option the item
  no longer has is dropped when its options change);
- an **action**: something only the user can do, with an optional command to
  run and a condition for when it can be done;
- a **follow-up**: work noticed outside the session's scope;
- an **approval**: one exact command the session runs itself once the user
  says so (see Approvals).

Agents add them with `twapp decision|action|followup add`. Adding an open item
of the same kind and title again updates it, so an agent that restates its
list does not duplicate it. `hub::SESSION_CONTEXT` and the twapp skill tell
agents when to use each. A follow-up's title is refused past
`FOLLOWUP_TITLE_CHARS` (the session-name limit), since it names the session
started for it; the detail goes in `--context`. A follow-up carries the size
its agent judged (`--size`, `FollowupSize`): `quick` starts as a quick task,
`effort` as an effort of its own (named by `effort_name`, listed apart from
its session) whose brief tells its agent it may start sessions, and `regular`
or none as a plain session. The window's Start button and `twapp work
--followup <id>` both decide how it starts in `asks::followup_start` (its
name, quick flag, separate listing, effort and brief), so whoever starts it
does not judge its size again.

`--attach <file>` (decisions and actions, and `approval run`, repeatable;
an approval's are staged under the id `add_approval` gives it) records files the user
needs to see: `attachment_paths` resolves each from the current directory and
refuses a missing path, a directory, more than `ATTACH_MOST` (10) files, one
past `ATTACH_BYTES` (20 MB), and anything that is not a picture or a video.
`media_kind` decides that from the file's first bytes (PNG, JPEG, GIF, WebP,
MP4 or MOV, WebM), whatever its name, so a key or a credentials file cannot
leave the machine as an attachment. `add` copies each file into
`~/.local/state/twapp/attachments/<session>/<item id>/` (`staging_dir`; the
session part is a digest of its directory, and holds a `.session` file
naming it) and records the copies, so what the user approves is what the
agent attached, not a file it kept editing. The directories are 0700 and the
copies 0600, since they are often screenshots of the user's screen; a source
is read only as a regular file (`fsutil::read_regular_file`), so a link
swapped in after the check is refused. Only a plain item id (letters, digits
and dashes) names a staging directory, since the id comes from the asks
file. Two files of the same name get `-2`, `-3` and so on. Adding the item
again with `--attach` replaces the list and the copies; without it, the list
stays; `--no-attach` clears it. Copies go with their item: `add` and `remove`
prune their session's, and the window prunes every session's at its start
and daily (`prune_all_staged`), removing those of items gone or closed for
30 days. It prunes each session under the asks lock, so the copies `add` is
still making for an item it has not saved yet are left alone. A session
whose asks file does not parse is left alone too. Copies an item still keeps
in any session the window finds in its work directory are kept wherever
they are, so a session moved by hand (twapp never moves one) keeps its open
items' files. Otherwise copies in a session whose directory is gone go 30
days after their item's directory last changed. The engine uploads only
from the item's directory under its session's current place, so adding a
moved session's item again, with or without `--attach`, takes over copies
left under the old place (`moved_copy`: the old session directory must be
gone, so an asks file cannot pull in a live session's files). The window shows the files under the item's
context, a picture as a thumbnail (read with `read_file_base64`, pixel art
drawn sharp) and a video by its type, and a click opens one in the file
preview. The preview plays MP4, MOV, WebM, M4A, MP3 and WAV files, read whole
as raw bytes (`read_media`) into an object URL, up to the size `--attach`
allows. **Open in player** hands the file to the Mac's own player
(`open_media`, which takes only such files, links followed: `open` would start
a program).

Every write of an asks file (`add`, `update`, `remove`) holds
`~/.local/state/twapp/asks.lock` while it reads, changes and saves, since the
window, the Slack engine, the agent's commands and a `wait` all write the same
file. Without a home directory a write is refused rather than locking a path
relative to wherever it runs; the tests lock a file in the temporary
directory instead.

`twapp decision|action|followup wait <id>` records its process id in the item
(`waiter`), rereads the file every two seconds, and once the item is closed
(answered, done or dropped, by anyone) prints `Ask::message` and, only once
that printed, marks it `delivered_at` (not in a Codex session, see below) and
clears `waiter`. An agent runs it in
the background, so its exit brings the outcome into a session that is still
working; the window pastes only into a session whose turn has ended. Exit 0
carries the outcome. It exits 1, leaving the item open, after `--timeout
<minutes>`, and also when the item is removed, the id is unknown, or the
outcome could not be printed (the window then sends it). At its start it
finds the process whose end means nobody reads its output: the nearest agent
harness above it (Claude or Codex, by `proctree::harness_of`), or its parent
when none runs it. Once that process is gone (the session ended or
restarted, its background task outliving it), the wait exits 1 without
printing, and the window sends the outcome. The add command names it on
stderr for a new decision or action.

**Codex sessions.** In Claude Code a background command's exit starts the
session's next turn. In Codex it starts none: the output is unread until
something else starts a turn. So in a session whose provider is Codex, what a
`wait` prints is also owed to the session (`cli/owed.rs`), kept in
`.twapp-turns.json` in the session directory under the asks lock, and ends
with a random marker, `[twapp message <id>]`. It is not marked delivered.
Owed the same way are an answer from Slack or the window, a follow-up picked
up in its session, the outcome of `twapp approval run`, what `twapp blocker
wait` printed, and every message the window submits on its own (blocker
updates, later Slack replies, the disk and restart messages). An item is owed
once, however many of these offer it, and not when the session's own agent
closed it.

Every three seconds `gui/owed.rs` looks at each running Codex session that is
owed something. While a turn runs it waits, since the agent may read the
`wait` itself. Once the turn has ended it sends everything owed as one message
with `codex queue --thread <id>`, the thread being the one whose rollout the
session's status is read from; a queue call that takes 20 seconds is stopped,
and since Codex may have the message by then, it is not sent another way. When
the call fails, the message is pasted into the terminal and submitted if the
session takes input, and otherwise tried again for as long as it is owed,
after one minute at first and every 16 minutes in the end. A message is delivered (`delivered_at` for an ask, `delivered` in a
blocker's history) only when the rollout shows its marker in a user message or
in a tool's output given to the model. Codex's own `item_completed` record of
a background command does not count. One not seen three minutes after it was
sent, or after it was owed to an idle or stopped session, shows as a note over
the terminal with why, **Send again** and **Already told**; it is not sent
again by itself, because Codex may still hold it.

The handoff needs the window and the CLI on the same release. They are one
binary (`~/.config/twapp/bin/twapp` points into the app), so they differ only
between an install and the window's restart. Meanwhile a window from before
`wait` ignores `delivered_at` and pastes the answer as well, and its own
writes drop `waiter` and `delivered_at`, which turns the handoff off for that
item: the session may be told twice. One case can tell it not at all: a decision answered in the window while a wait runs is pasted later only by the running window (below), so a window that quits within those seconds while the wait also ends without printing leaves it untold; the answer still shows in the window and in `twapp decision list`.

- **Window.** The panel's For you line counts a session's open items and
  opens them in the session details dialog; the
  rail shows one line per session (a single waiting program, approval or
  decision by name, otherwise counts), in the pressing color only for a
  command, an approval or a decision; the overview's For you section lists
  every session's items by kind and starts folded, with its head counting the
  waiting programs, approvals and decisions (`hub/forYou.ts`), with decisions
  that ask a teammate counted apart as waiting on teammates, listed in their
  own Waiting on teammates group and never popped up on the card
  (`hub/cardItems.ts`); opened, it starts
  actions and follow-ups folded, and each kind folds on its own. Answering a decision (a choice or free text) records the
  answer and, when the session runs, pastes "Decision on: ... My answer: ..."
  into its input with a bracketed paste for the user to submit, unless a
  `wait` on it runs: that wait gives the agent the answer, so the window
  pastes it only if the wait ends without taking it (`delivered_at` unset) or
  has not taken it ten seconds after the answer (`Ask::left_to_wait`, the rule the Slack engine follows too; `paste_unless_taken`). That deferred paste lives only in the running window: a window that quits within those seconds pastes nothing, and the wait, when it is still running, still gives the answer; to a Codex
  session every such outcome is sent as under **Codex sessions** above. An action's
  command is copied with `hub_copy_text` (`pbcopy`, since the webview's
  clipboard API can refuse a write) or opened in a new shell tab of the session
  with the command typed in and not run, which works the same for every
  harness. While the session's agent runs, a one-line command can also be
  typed into the session's own prompt (`hub_run_in_session`,
  `Hub::type_shell_command`) as the harness's shell command, so the agent
  sees its output: the harness's `AgentProvider::shell_prefix` (`!` in all
  three) typed as a key, which switches its input to shell mode, then the
  command pasted, for the user to run with Enter. It is typed only at an
  empty prompt with the turn ended, and marks the prompt in use so nothing
  else is pasted over it. An action is marked done, optionally with a note
  pasted into its input as a bracketed paste like a decision's answer, or,
  when its session runs, handed back once its command was read to the end: closed as done by the user with the note `asks::HANDED_BACK`
  (`Ask::handed_back`; the session's own `action done` closes as the agent
  and refuses that note, so it cannot grant itself the go-ahead), and its message
  (`Ask::message`, which `action wait` also delivers) is "Do this yourself,
  you have my go-ahead: ..." with its exact command. The context is left
  out: the session wrote it, and it is not the user's go-ahead. A follow-up can
  start a new session named after it, with the follow-up as its prefilled
  prompt, or, when its own session runs, be pasted into that session as
  "Go ahead with the follow-up you recorded: ..."; either marks it picked up.
- **The card.** `hub/AskCard.tsx` shows open decisions, live approval
  requests and due actions of every session over the terminal, one at a time
  (`hub/cardItems.ts` picks and orders them), with the list's own row
  (`AskRow`, `compact`), so an answer takes the same path. An action's `after`
  is free text; it is due when it names no condition, or a date or time that
  has come (`isDue`). Permission dialogs reach the window apart from the asks
  (`SessionView.dialogs`) and show on the card alone, except in the session on
  screen, which shows the dialog itself. When the card moves the window to
  another session (its session name, or an answer sent into that session),
  the terminal's edge flashes in that session's color and
  `hub/SwitchNote.tsx` sits under the card (which stays where it was, under the pointer) for six seconds (held while the
  pointer or the keyboard is on it) with the session's name and Back (`⌘[`),
  said on a status line that is always there; a move the user makes anywhere
  else, or the overview, ends it (`hub/switchMove.ts`, wired by
  `hub/useSwitchMove.ts`, which reads the selection when the move happens:
  an answer's move comes only after its request returns). Three rules keep a click or a key from
  landing by accident:
  - A press on the card is kept from moving the focus, apart from text fields
    and text to select; only `⌘⇧A` focuses it. When its item goes while the
    keyboard is in it, the focus stays on the card, and goes back to the
    terminal only after the user's own act there.
  - Clicks of the mouse do nothing until an item has shown for `ARM_MS`; one
    from the keyboard counts, since a new item takes the focus off its button. The item's
    `updated_at` counts, so an item the agent changes starts again.
  - Approve on a command longer than its box waits until the box was scrolled
    to its end.

  Items last raised over a week ago, and those of suspended sessions, form an
  older group that opens only on request (`isOlder`). Adding an item again
  sets its `updated_at` and brings it back.

  "Check these" (`hub_check_asks`, `gui/ask_check.rs`) asks the older ones'
  sessions whether each still stands. One loop takes one session at a time: a
  suspended one is woken through the gate that waking after a restart uses
  (`LastActive::admit`: its limits, one start at a time and one pause for
  both), and one that works on a turn waits without holding
  up the others. Once it is ready it gets one message naming its asks, and
  settles each with `twapp decision keep <id>` (`stands_at`) or `drop`;
  raising one again counts as `keep`. The window closes no ask itself. When
  the turn has ended, however late, a session woken for this is suspended
  again (`put_back`), unless the user opened it or wrote to it through Remote
  Control. A session that stops, sits at a prompt for a minute or gives
  no answer in 10 minutes is named in the result, and its asks stay as they
  were. A run is kept in memory only, so quitting the window ends it
  and leaves a session it woke awake. `stands_at`
  brings an ask back to the card for a week, also from a suspended session.

  Later keeps the ids it set aside in `localStorage` (`twapp-asks-aside`), so
  a restart of the window does not open the card on them again.
- **Waiting programs.** An action in a session's status feeds (a release's
  gate and the command that approves it) is also listed under For you, above
  the recorded items, with the program that asks, why, and its command to copy,
  open typed into a shell tab or type into the session's prompt as above
  (`hub/feedWaits.ts`). It is read from the
  session's runs and stored nowhere, so it goes when the program moves on, and
  it is left out when the agent recorded an item with the same command.
- **Journal.** A day's facts include the items raised or closed that day,
  with decisions' answers, and decisions still open when it ended.

## Approvals

`cli/approvals.rs` asks the user to approve one exact command. Requests are
asks of kind `approval` with the command, its directory (`cwd`) and an expiry,
kept in `.twapp-approvals.json`, apart from the other asks: a twapp from
before them reads `.twapp-asks.json` and would refuse a kind it does not know.
`asks::load_for_update` and `save` join and split the two files.

- **Running a command.** `twapp approval run` records the request with its own
  process id as the `waiter`, waits, and once approved runs the command with
  the user's shell in the directory it was asked from. It runs the text it
  holds in memory, never one read back. `take` uses the approval under the
  asks lock: the request must be unchanged, closed by `user` or `slack`, and
  not used before (`delivered_at`). How the command ended goes into `result`.
  While it runs, the waiter reads the session's status feeds every few
  seconds and keeps the runs whose process is the command's or below it
  (`FeedsReader::runs_below`), a run once found staying its after its process
  ends. Their runs and steps go into `stages`, changed at most every 30
  seconds (the first and the last at once), so the Slack card that shows them
  under its outcome is edited in place no more often.
  It first asks the window `prompting`, so a window from before approvals
  refuses the request instead of showing it nowhere.
- **Ending.** A request is `live` while its process runs and its time is not
  up. One that is not live is not shown and cannot be answered, and the Slack
  engine closes it (`end_stale_approvals`), as does the session's next request. The process also ends it when the
  harness above it is gone.
- **Who approves.** `hub_ask_close` in the window, and the owner's click in
  Slack. No `twapp` command records an approval. The file can be written by
  any program that runs as the user, which could as well run the command, so
  this is how an agent asks and not a boundary around one.
- **What Slack shows.** The whole command, as preformatted rich text outside
  Slack's markup, split only between lines (`pieces`). One of more than 8
  lines or 600 characters is a reply in the card's thread, and the card shows
  its start, how much that is and a link to the rest (`approvals::start`).
  Approve and Deny go on the card only once that reply is posted
  (`Post::whole`). When Slack refuses it, or the send does not confirm, the
  request is answered in the window; `twapp slack resume` sends an
  unconfirmed one again. `kept_back` holds back
  a request that seems to hold a secret, has control, invisible or
  reordering characters, or does not fit: its card has no words of the
  request and no buttons, and points to the window.
- **Permission dialogs.** While any route has `permission_dialogs: true`,
  Claude is launched with `--settings "$TWAPP_CLAUDE_SETTINGS"`, which adds a
  `PermissionRequest` hook running `twapp permission-hook`; the user's own
  settings files are not touched. The hook acts only where the session's own
  route takes dialogs. A Bash dialog's request is titled "Claude asks:
  <description>" when the call's description is one line of at most 120
  characters; a longer one stays in the context under "Claude asks to run a
  command". Claude Code shows its dialog while the hook runs and
  takes whichever answer comes first, but leaves the hook running after an
  answer in the session, so the hook watches the session's state: it asks
  only once the dialog has stood for `DIALOG_GRACE`, and withdraws the request
  after two looks in a row that find no prompt. With several dialogs in one
  session, a request can outlive its own; an answer to it then does nothing.
  Such a request (`dialog`) is not listed under For you, since the session
  shows the dialog itself; the card shows it over other sessions. It also ends when the harness that asked is gone.
  The tools covered are `DIALOG_TOOLS`: Bash, the web tools, and those that
  start, message or stop agents, run skills or set schedules, each shown with
  its whole input. Left out are the file tools, whose input is the file's
  contents and stays on the machine, connector (MCP) tools, which can spend
  money, and the tools that ask the user a question. The hook prints a decision
  only for an answer and otherwise exits 0 with nothing, which leaves the
  dialog as it was.

## Decisions and approvals in Slack

`cli/slack.rs` posts decisions and approval requests to Slack and takes their answers
from there, run by `gui/slack.rs` every 20 seconds (every 4 while
an approval request waits or its command runs, while a decision's replies
are being gathered, and once right after Slack first refuses a card's
pictures; every second after a pass that left work)
while `slack_asks.routes`
in `config.yaml` sets at least one route.

- **Routes.** Each route names a `slck` profile (which picks the
  workspace), a channel id and its owner's user id, and matches sessions by
  effort, repository, directory or name patterns (`*` matches anything,
  case-insensitive; a repository pattern without `/` matches the name alone).
  `route_for` takes the route the session is pinned to
  (`SessionData::slack_route`, set by a requests channel that started it or
  by `twapp slack route --pin`), else the first route that matches, else
  the `default: true` route, else none. An item can name its own route
  (`Ask::route`, from `--route`, cleared by `--no-route`): `item_route`
  sends it there, and nowhere while config.yaml lacks that route (logged
  once, and shown in the window through `RouteShown::missing`), never to
  its session's route instead. The engine posts each
  session's items grouped by route, the post keeps its route (so only that
  route's owner answers it), and `RouteShown::labels` tells the window
  where such an item went. Repositories come from the git config of the session
  directory and of each directory directly inside it (a worktree's `.git`
  file is followed), read again every ten minutes. The window keeps each
  session's route (`SessionView.slack`) for the panel, which shows it only
  while the route is failing or stopped, and `twapp status`;
  `twapp slack route` computes the same from the CLI, and shows the route
  without its state while `state.json` does not parse. A session whose
  patterns match more than one route, such as a directory holding
  checkouts of two clients' repositories, posts to the first in
  `config.yaml`. The others are listed in `also`, which `twapp slack route` and
  `twapp status` print and the panel shows as a `+N` badge while the route
  is failing or stopped, and the first
  pass to see it logs it to `slack.log`. Put the narrower route first.
- **Away or at the Mac.** A route with `when: away` (`SlackWhen`; set for the
  section or a route) posts only while the user is away. Each pass reads the
  signals once (`Host::signals`) and `cli/presence.rs` judges them for each
  route's `away_after`: a locked screen, a sleeping display, a Remote Control
  message newer than the last input, or input older than the limit. Anything
  unknown is away. `gui/presence.rs` reads them from CoreGraphics, none of
  which needs a permission: `CGEventSourceSecondsSinceLastEventType` on the
  hardware state, `CGSessionCopyCurrentDictionary` (the screen lock, and
  whether another user has the screen) and `CGDisplayIsAsleep`. Claude Code
  has no field for where a message was written, but its transcript marks what
  Remote Control queued with `queueSkipSlashCommands`, which nothing typed in
  the terminal carries (`status/claude.rs`, `by_remote_control`). A message
  taken up in the middle of a turn has no mark, and then the idle limit
  decides. Should Claude Code drop the mark, only that sign is lost.

  A decision that asks teammates is not kept back, since it is for someone
  other than the user at the Mac. An item kept back is not recorded: `post_new` passes over it, and the first
  pass that finds the user away posts it as new. `RouteShown.held` and
  `posted` tell the window which items were kept back and which have a card.
  The card's older group has no part in this: whatever its age, an ask that is
  still open is posted, since none waits longer than the user stays at the
  Mac, and one from a suspended session is posted as `always` posts it.
  Items already posted are followed as ever. `slack.log` records each change
  between away and at the Mac, with its sign.
- **Reminders.** A route's `remind:` (`SlackRemind`, on by default: 3 hours
  after the post, then every 24, at most 3, none between 22:00 and 08:00
  local time, and none for a post over `REMIND_WITHIN`, 7 days, old, so
  turning it on over old items mentions nobody about each at once) has `follow` reply in an open item's thread with a mention of
  the owner and of whom the decision asks (`reminder`), since a reply alone
  notifies nobody who does not follow the thread. `remind_due` judges it from
  `Post.posted_at`, `reminded_at` and `reminders`, with the local time from
  `Engine::local_time`; a route that holds asks while the user is at the Mac
  holds its reminders too. The count, time and text are saved before the
  call. A call that failed puts them back, so the reminder is tried again
  once the route's calls go again; one that hung or confirmed nothing
  (`Hung`, `Unsure`) may have posted, so it keeps them and is not sent again,
  as with the whole of a command. `twapp decision bump` writes one file per
  request into `bump/` beside the state file (`request_bump`), so two never
  overwrite each other. Each pass reads them (`pending_bumps`) and posts one
  reminder for an item's requests at once, quiet hours and the count aside,
  setting `reminded_at` only; the files go once it is posted, or the item
  closes, so a window that quits first posts it when it is back.
  `Post.reminded` keeps each reminder's text, which `twapps_own` matches
  exactly, so a reminder posted under the owner's name is never read as their
  answer and the same words typed by a person still are. A build from before
  reminders does not know them: going back to one with a reminder unread in
  an open item's thread would read it as the owner's reply.
- **Loose answers.** A decision's option that asks for words (`wants_words`:
  "(say what)", "(explain)", "Other"...) is held when its button is pressed
  (`Post::held`): the thread asks for the words, and the option is recorded
  with the owner's next reply there or post in the channel, or alone after
  `HOLD_FOR`, 10 minutes. The click thread leaves such a click to the engine.
  The engine also reads each route's channel every minute for the owner's
  own top-level posts (`cli/slack/loose.rs`, from `RouteState::read_until`,
  set on the route's first read): a post goes to the card holding a choice,
  else to the one decision there that is open (as its answer, `pick`) or was
  answered within `LATE_FIRST` (as a later reply); with several, its thread
  asks which, numbered newest first (`State::loose`, followed for 48 hours),
  and with none it says so. A failed channel read is logged and retried
  without failing the route; one that hung fails it. What a post's thread
  is told is best effort, and a post counts as read once its effect is
  recorded, so a notice that fails never applies it twice; a post whose own
  calls keep failing is passed over after three tries. A route whose
  `requests:` channel is its decisions channel leaves that channel to the
  requests engine, so its loose posts are not read as answers. Going back
  to a build from before this loses held choices (whose clicks are already
  taken, so the decision is then answered only in the window or its
  thread) and open which-card questions: answer held cards first.
- **Requests channels.** A route's `requests:` (`SlackRequests`: a channel,
  its name, and the routing model) is read by its own loop
  (`gui/requests.rs`, every 20 seconds), apart from the decisions' engine,
  so a routing call never holds up an answer. `cli/slack/requests.rs` keeps
  `requests.json` beside `state.json`: each channel's cursor (the newest
  top-level post read, from `slck messages history -o table`; a channel
  never read, or changed, is followed from that moment) and its requests.
  Only the route owner's posts become requests. One a pass is routed:
  :eyes:, its permalink, then `summary::route::route_with`, one headless call
  (sonnet for Claude unless the route names a model, metered as
  `requests`) given the route's sessions (`route_for`, so the same sessions
  whose asks go there) as short ids with their summary, which answers
  `session`, `new` or `ask`; a session id it was not given becomes `ask`.
  A placed request keeps what its session is owed until `Desk::ready` (the
  turn has ended, or a Codex session, which `owed` queues for), waking a
  session whose agent does not run once; a new one is started by
  `sessions::start_for_request`, pinned to the route
  (`SessionData::slack_route`, which `route_for` takes before any pattern)
  before its agent starts. A question takes the owner's reply in the thread
  (`pick`: a number, `new`, `skip`, or the one session a name fits). The
  owner's later replies in a placed request's thread are owed to its session
  for `FOLLOW_FOR`, 48 hours, including those written in the same read
  as the answer to a question. A routing call that fails is tried three
  times, then the thread asks. A failed history call backs the channel off
  as a route does; a failed call about one request (its reaction, thread
  or reply) backs off that request alone, so the requests after it go on,
  and a call that hung backs the channel off half an hour. A request not
  yet placed is given up on after five failures in a row, or at once when
  its post is gone. A placed one never loses what its session is owed: its
  delivery runs whether or not its thread could be read, and after five
  failures (or a thread that is gone) only the thread is left
  (`unfollowed`); a later reply that was deleted drops just its own mark.
  Each answer is recorded before the thread is told: where a request went,
  or that the owner left it, is saved with the text to post (`confirm`),
  which a later pass posts if the reply fails. The pass reads the state
  once and writes it after each step with an outside effect: the cursor
  once read, a request once placed, `Stage::Starting` before a session is
  started (a window that stops then asks in the thread instead of starting
  a second), and a message once sent, before its reactions, which stay
  listed (`unmarked`) until added. A `requests.json` that does not parse is
  moved aside as `requests.json.bad-<seconds>` and logged, as `state.json`
  is; one that cannot be read is left, and the pass skipped. A session that
  could not be opened is undone: its directory when it was made for it,
  else only its session file. A reply whose call hung is tried again and
  may show twice.
- **Posting.** A decision or approval request is posted once, to its session's route,
  when it is open and was raised after the route first appeared (each route
  keeps its own start in the state file, and a change to its profile,
  channel or owner starts it again). Each item is a Block Kit card:
  - a header with the title;
  - a context line with the kind, the session, its effort and when it was
    raised, as Slack's date token, shown in the reader's time zone;
  - the context, cut at 2000 characters; one over 400 characters with more than one paragraph shows its first paragraph and "More in this thread", linked to a reply holding the whole of it split into sections (`folded`, `context_reply`, `Post::whole_context`), posted once the way a long command is but holding back no buttons (until it is posted the card says it is on its way; an unconfirmed send says it may be in the thread and is in the window, and `twapp slack resume` sends it again; one Slack refused, or an item closed first, points to the window), and never for an approval `kept_back` keeps the words of, with each `http(s)` address in it
    a link labeled by what it points at (`links.rs`: `owner/repo#12` for a
    pull request, `owner/repo 1.0…1.2` for a comparison, `KEY-1 (site)` for
    Jira, `project!12 (host)` for GitLab, else the whole host and the path
    cut). A label never hides where the link goes: only `github.com` drops
    out, and an address with a user name before its host or a path segment
    a browser would resolve (`..`, `%2e`) is not given a short label. A
    bare issue key (`KEY-12`, a word of its own) of one of jtk's projects
    links to that issue on the site `ticket::jira_base_url` names
    (`config.yaml`'s `jira_base_url`, else jtk's), under its own text, so
    `UTF-8` stays text. `ticket::jira_site` holds the site and projects
    (every page of `jtk projects list`) and never waits on jtk: a missing or
    stale lookup (a day old, or ten minutes after a failure) runs in the
    background while cards use the earlier result, or link no keys; the
    last site found is kept in `~/.local/state/twapp/jira-site.json`, so a
    restarted window's first cards link as before. The
    rest stays escaped, so only an address or key twapp found becomes a
    link. Version numbers (three numbers) no address names stay text: in a
    session with a Slack route, `approval run` and `decision add` tell the
    agent so, asking for the comparison's URL (`links::version_hint`);
  - the item's facts (`Ask::facts`, `--fact`) as fields, a bold label over
    its value, ten per section, before the context; the context goes
    through `markdown::to_mrkdwn` (headings and `**bold**` as Slack's bold,
    `-` items as bullets, a Markdown table as aligned columns in a code
    block, code blocks left as written);
  - a decision's recommendation (`Ask::recommendation`: the option, or with
    none the answer in words, and why), a starred section;
  - the options numbered as fields, ten per section and at most thirty, the
    recommended one starred and its button `primary`;
  - an approval's command, or the start of a long one, and its directory;
  - the After and Ref notes, linked the same way, and a line linking the
    addresses in the title and the command, which Slack shows as plain text
    (at most eight, each once);
  - the item's pictures (PNG, JPEG, GIF) as image blocks, each titled with
    its file's name (`pictures`); a GIF animates in place;
  - its other files by where they stand (`files_line`): in the thread, being
    uploaded, maybe there (an upload that did not confirm), or not there and
    to be seen in the twapp window (gone, refused, failed, or the item
    closed first), so the card never names files Slack lacks;
  - a footer saying how to answer, mentioning the owner, or for a decision
    that asks teammates (`Ask::asked`), mentioning them and saying that
    their reply or click answers it.

  The card's plain `text`, which notifications show, names the kind, the
  session and the title and carries the mention. Agent text is escaped
  (`&`, `<`, `>`), so it cannot mention anyone or form a link of its own
  (only an address or issue key `links.rs` found becomes one, with twapp's label), and every
  field is cut to Block Kit's limits after escaping, never inside an escape;
  an option's room leaves out its number, its answer mark and the "and N
  more" after the thirtieth. `Card::over_limits` checks the assembled card
  against those limits before each send. A card that breaks one, or that
  Slack refuses (`invalid_blocks`, `invalid_arguments`, `msg_too_long`), is
  sent as its text in one section instead, and `slack.log` says so. That
  is a fault of that one card, so its route carries on. The post keeps the
  digest of the card meant, so the next pass does not send it again. The
  session's name and effort are kept on the post when it is posted
  (`from`), and every later edit names them, so closing a session or moving
  its effort does not edit its cards.
  `slck --profile <profile> messages send --blocks-stdin` takes the blocks,
  with the text after `--`. `messages update` takes them as `--blocks` on the command line,
  since slck 3.2.93 reads an edit's blocks no other way.
- **Answers.** A post's thread is read every minute for a day, then every
  five minutes, from the newest reply already seen. Only a reply whose user
  id is the owner of the route the item was posted on, or one of the
  teammates the post asks (`Post::asked`, `Post::may_answer`), counts, read with that
  route's profile in its channel; others are logged to `slack.log`. The
  owner's first reply with text answers a decision (a number or an option's
  words pick that option), unless it opens with a mention (below). On an approval request, a reply denies it and carries
  what to change, and one that only says yes is answered with a pointer to the
  button. Actions are not posted; one posted by a release up to v0.6.233
  has no buttons and still closes on "done" or a check mark reaction. The
  answer is recorded with `closed_by: slack` and `source: slack:<user id>
  <permalink>`, and a teammate's with `answered_by`, so `Ask::message` names
  it as theirs and as covering only that question, never as the user's.
  Whom a post asks is the item's `asked` filtered by the route's `people:`
  on every pass (`as_route_allows`), and only a decision asks anyone: the
  asks file is the session's to write, so an id the user did not list, or
  one written into an approval request, is logged and neither mentioned nor
  heard, and an approval with `answered_by` set approves nothing. `decision
  add --ask codeowners:<PR URL>` or `environment:<owner/repo>:<name>`
  (`cli/reviewers.rs`) fills `asked` from GitHub when the item is added: the
  CODEOWNERS rules (base branch; last matching rule wins, gitignore-style
  patterns) for the changed files plus requested reviewers, or the
  environment's `required_reviewers`; teams expand through the org's team
  members, logins match `people:` `github:` entries, and the author and the
  `gh` login are dropped. The result is stored like named people, so the
  pass's `people:` filter still applies. A decision added with `--on-github`
  (`cli/on_github.rs`) carries `on_github`, pinned when added: a pull
  request's head commit, or the environments a workflow run waits on. Its
  context gets the line saying where to approve. Whenever the thread is due and
  no reply answered, `read_github` reads the pull request's reviews or the
  run's approvals through `Engine::github` (`gh`; a fake in tests). It takes
  the first answer by a person the post asks under the `github:` login their
  `people:` entry gives: an approval only at the pinned commit (each person's
  latest non-comment review), a change request at any commit, or an approval
  or rejection of the run covering the pinned environments, leaving out as
  many of each answer as the run listed when pinned (`prior`), since GitHub
  keeps one list across a run's attempts. It records that
  answer with `closed_by: github`, `source: github:<login> <link>` and
  `answered_by`, so `Ask::message` names it as that person's act on GitHub
  and as no go-ahead from the user. A failed GitHub read is logged and leaves
  the route alone. The teammate needs no twapp: nothing runs under their
  identity except what they do on GitHub themselves. A decision's answer
  from its thread is every reply of the owner's written within
  `GATHER_FOR` (90 seconds) of the one before, recorded once the newest is
  that old (`Engine::gathering` reads the thread every `GATHER_POLL` until
  then), joined by blank lines after the first, which still picks an
  option by its number; a reply after a longer pause is a later reply.
  Answered threads are read after the open ones, those answered in the
  last hour first, with all of a pass's free reads (`LATE_READS_PER_PASS`).
  A picture Slack does not take yet (one still being processed) brings the
  next pass forward once; after `PICTURE_TRIES` refusals in a row the
  pictures go into the card's thread instead. The pause is timed on the
  Mac's clock from when the window first read the newest reply, so a clock
  behind Slack's cannot stretch it. Once an answer is recorded, the thread gets
  "Recorded for <session>. Replies after this reach it too.", and `Ask::message`
  (which quotes the source) is pasted and submitted into the session once
  `Hub::waits_for_input` holds: the main tab runs, the turn has ended
  (agents it started may still work) and nothing is typed. What the terminal
  sends on its own (focus, cursor and device reports, the mouse) is not
  typing (`draft_after`). The session in view and parked sessions count. An
  answer the session's `wait` took (`delivered_at`) is not sent. One whose
  `wait` still runs (its `waiter` process exists) is left to it for
  `WAIT_FIRST` (10 seconds) after it was recorded, then sent as usual; one
  whose wait has ended is sent at once. Every answer waiting for a session is
  sent in one message, so one that was busy for long does not take a turn for
  each. An approval's answer is not sent: the process that asked reads it. A post
  whose route was removed or changed is not read again.
- **Follow-ups in the thread.** Off by default: every item is a post of its
  own, which the owner preferred to reading new questions inside old threads.
  A route's `follow_ups:` (`SlackFollowUps`, also settable for every route
  under `slack_asks:`) turns it on: with `approvals`, a new approval request
  from a session, made at most an hour (`FOLLOW_UP_MINUTES`) after one of its
  approval cards on the same route was answered, and while no card in that
  thread still waits for an answer, is posted in that card's thread instead of the
  channel (`follows`, `Post::thread`), so a command asked again after a
  denial stays with what it follows; with `all`, any item follows any card
  that way. An approved card whose command still runs stays open to show
  its result but counts as answered from when it was first seen answered
  (`Post::answered_at`), so a request made while that command runs follows
  it too. Everything a card sends
  to its thread (the whole command or context, files, acknowledgements) goes
  to that thread's root (`Post::root`), and each card takes only the replies
  newer than itself and older than the next card in the thread
  (`next_in_thread`), so an answer to the follow-up is no later reply on the
  card before it.
- **Replies after the answer.** An answered item's thread is read for 48
  hours after its card closed (`LATE_FOR`), however it was answered: every
  two minutes for an hour, then every ten. These reads take at most two of a
  pass's five, after the open cards' reads, and never bring the next pass forward. The
  pass that finds the answer reads the thread too when it was due, and a
  thread whose approved command runs is read as an open one. Each reply by
  the owner or a teammate the post asks newer than `seen` goes on the post (`Post::late`), in one save
  with `seen`, so none is taken twice, also across a restart. The reply that
  was the answer is recognised by `Ask::source` should the window have quit
  before it saved `seen`. A reply found while the item closed elsewhere is
  left for this read. Each later reply is then:
  - kept on the item (`Ask::later_replies`);
  - acknowledged in the thread, one line for all the replies a read found. When the
    session's agent does not run, or stops before it was sent them, the
    line says that they are kept and sent once the session is opened;
  - sent to the session as an answer is, at most once and after the item's
    own answer (`late_message`): the title, the recorded answer, the words
    and the link, and that the item stays as answered. A teammate's reply is
    named as theirs (`LaterReply::user`). Nothing in this path
    can change an item's status or answer.

  An owner's reply that opens with a mention (slck shows it as `@Name`, or
  `<@U...>`) asks that person in the thread and is logged, not taken as the
  answer to a decision or as denying an approval (`addresses_someone`); a
  teammate's reply is not checked, since it may mention the owner. Other people's replies are logged. twapp's own are known by their
  wording (`twapps_own`), for a profile that posts as the owner. When the message at
  the root of a card's thread (`Post::root`: the card itself, or the card a
  follow-up was posted under) was deleted in Slack, the thread is not read
  again for any card in it (`gone`), a new item that would follow it goes to
  the channel, and the route carries on. Actions are not read after they close.
- **Buttons.** Each pass reads every route in use's button clicks with
  `slck --profile <profile> watch clicks --channel <channel> --since <ts>
  -o table`. That command reads the file the profile's
  `slck --profile <profile> watch listen` keeps, so it costs no call to Slack and runs without the pause between
  calls. While it succeeds, the route's cards carry buttons: one per option
  of a decision (`twapp_pick_<n>`, its value a digest of the option's text,
  in actions blocks of 25), or Approve and Deny (`twapp_approve`,
  `twapp_deny`, their value a digest of the request's id, command and
  directory), and the footer says to pick one. A decision
  without options has none. When it fails (no listener runs for the
  profile, or slck predates clicks), the cards carry none, and the next
  pass edits them to match; `slack.log` records each change, and `twapp
  slack status` shows each route's state. The first click by the owner or
  a teammate the post asks that answers the item is recorded like a reply, with the card's permalink as
  its source. A pick counts only while option `n` is still the option the
  button showed (its value), so a click on a card not yet edited to the
  item's new options answers nothing. Other people's clicks and clicks that
  answer nothing are logged and passed over. Each post keeps the newest click handled
  (`clicks_seen`), which moves past a click only once it is handled, as for
  replies. Slack needs nothing back for a click beyond the listener's
  acknowledgement, and the thread gets no reply: the card shows the answer.
- **Clicks between passes.** A pass makes one call after another, so
  `clicks.rs` takes clicks apart from it, with two threads per route. One
  reads the route's clicks every second and records each in the session's
  asks, both local files, so an approved command starts within a few
  seconds. The other edits the cards to show the answer, an approval's
  first; after a failed edit it leaves the cards to the engine for a minute,
  and one that hung stops the route. The threads never write `state.json`:
  the next pass finds the answer in the asks, marks the post `taken` and
  sends it to the session. `Shared` keeps the two from undoing each other's
  edits: a thread waits while the engine edits a card, and the engine takes a
  thread's card as shown only if it made no edit of its own meanwhile.
- **Order and size of a pass.** Approval requests are posted and followed
  before everything else. A pass reads at most five threads, the longest
  unread first, and posts or edits at most five cards of open decisions; the
  rest follow in the next pass, a second later.
- **A listener that was away.** Slack does not send again a click made while
  no listener ran, and shows the person an error on the button. A route whose clicks
  cannot be read for a minute loses its buttons. Once they can be read, the
  cards open then say from when to when buttons were not heard (`gap`), and
  to press again. `slck` not found, as right after a login, is not counted.
- **Closing.** Each pass compares the card a post should show with the
  SHA-256 of what it shows: an item changed by a repeated `add` updates the
  card, and one answered, done, dropped or removed in the window or the
  session edits it in place. The header gets a check mark, or a minus when
  the item was dropped or removed, and the chosen option is marked. The
  answer follows, with who gave it and where: the owner's mention and a link
  to the reply in Slack, the owner in twapp, or the session. A removed item's
  card keeps its title.
- **Attachments.** While the item is open, a pass first uploads a file
  Slack does not have yet, then updates the card, so the card shows or names
  it in the same pass. A picture Slack shows in an image block (a PNG, JPEG
  or GIF; `card_picture`) goes up first, through
  `slck --profile <profile> files upload` (slck 3.2.95 or later), which shares it nowhere and prints its file id.
  The post keeps the id in `pictures` under the file's key, and the card's
  image block shows it by `slack_file`; a changed picture replaces the one
  shown. A picture already in the thread, from a release that put every file
  there, is shown on the card too. Any other file (a WebP, a video) goes
  into the thread as its own reply ("File for this decision: …") through
  `slck --profile <profile> messages send --thread <ts> --file <path>`. Either upload is allowed
  a minute plus a second per 128 KiB (`upload_timeout`, about three and a
  half minutes for 20 MB). A pass makes one upload across every post:
  the engine is synchronous, so this bounds how long a slow upload holds up
  the reading of replies and clicks, and an item's other files follow on
  later passes. Before an upload, `uploadable` checks the file again: it must
  be one of `add`'s copies for this item of this session (under
  `staging_dir`), still a picture or a video within the limit, since
  anything in the session directory can write its asks file. A file it
  refuses, or one gone before its upload, is logged once and kept as
  `<path>|refused` or `<path>|missing`. The upload is recorded in
  `attaching` before the call; a confirmed one moves to `attached` as
  `<path>|<size>|<modified>`, so a repeated `add` with a changed or new file
  uploads only that one. One that hung, may have finished, or was under way
  when the window quit stays in `attaching` and is not made again; the card
  says it may be in the thread and that `twapp slack resume` sends it again,
  and `twapp slack status` lists it. Resuming a route clears its posts'
  `attaching`, as it clears its unconfirmed sends, and `resume` counts a
  route with such uploads as one to resume. A picture's upload is not
  recorded first: it shows nowhere until the card does, so one that failed
  or hung is made again. Each try may still leave a copy that shows nowhere,
  so after `PICTURE_TRIES` (3) failures in a row (`picture_failures`) the
  picture goes into `not_on_card` and from there into the thread, where an
  upload is recorded before it is made. An slck without `files upload`, or
  one that prints no file id (`parse_upload_id`), sends the pictures there
  at once. When Slack refuses a card with pictures (a new file it has not
  finished processing, say, or one shown before whose file has gone), the
  card is sent with only the pictures it showed the last time Slack took it
  (`shown_pictures`), and failing that with none, so a picture the owner
  saw does not vanish while a new one waits. Only when Slack takes one of
  those is the refusal counted against the pictures left out
  (`picture_refusals`), and the full card is tried again on the next pass.
  After `PICTURE_TRIES` refusals in a row, the pictures left out of the card
  Slack took go into `not_on_card`, which ends the retries. Both counts are kept on the post, so a restart or
  a change of routes does not start them again. A failed upload (no `files:write`
  scope, say) never fails the route: the
  post keeps it in `attach_error`, which `twapp slack status` prints and
  which is cleared once nothing is left to upload, and the upload is tried
  again after `ATTACH_RETRY` (10 minutes).

  Going back to a release without attachments drops `attached` and
  `attaching` from `state.json` at its next save, since nothing versions the
  state; upgrading again then uploads each open item's files once more.
  Going back to v0.6.230, which puts every file in the thread, drops
  `pictures` and the other picture fields the same way: that release
  rebuilds each open card without its pictures and uploads them into the
  thread, and upgrading again shows them on the card once more. It
  also drops `attachments` from every item at the asks file's next save
  (`add`, `update`, an answer): after upgrading again those items have no
  files, while their copies stay on disk until pruned, so they need `add
  --attach` again.
- **Upgrading to cards.** A post from v0.6.226 holds the digest of its
  message text, never a card's, so the first pass after the upgrade edits
  each open post once, into a card. Those posts have no stored title or
  origin. A removed one's header names its kind, and their cards name the
  session as the window shows it. Going back to v0.6.226 edits each open
  post's text and leaves its blocks: Slack keeps a message's blocks when an
  edit sends none, so those cards keep their last state.
- **Reading slck.** `slck` has no JSON output, so `thread` and
  `reactions` are read with `-o table`. slck removes control characters
  from every cell and writes a newline as a space and `|` as `¦`, so a
  message is exactly one line. The parsers need the header and accept only
  rows of a ts, a user id and the rest, and any other line fails the call.
  Reply text therefore cannot pass for another author's row. A send must
  print `Message sent (ts: …)`.
- **Answers are not lost.** The newest reply seen moves past a reply only
  once it is handled, so a read that fails leaves it to be read again. An
  answer the session's asks file cannot take (it cannot be written) stays
  on its post as `error`, which `twapp slack status` prints and `slack.log`
  records, and the reply is read again on the next read of the thread. The
  route carries on for every other session. Only an item closed or removed
  since it was read moves past its answer unrecorded. A reply's permalink
  is made from the thread's own, in the form
  `chat.getPermalink` returns, so no call sits between reading an answer
  and recording it. The thread is told the answer is recorded, and the
  session is sent it, on later passes until each succeeds. An answer is
  taken off the list before it is sent, so it is sent at most once.
- **Sends are not repeated.** A send is recorded in `sending` before it is
  made and removed once confirmed, or once it fails with slck exiting in
  error. Two things leave the record in place and stop the route, with a
  message to check the channel before resuming:
  - a send that hung, or exited cleanly with no ts;
  - a record left over from an earlier pass (the window quit mid-send).
- **Failures.** Every call is `slck --profile <profile>` with a 30-second
  limit, one second apart. How a failure is handled depends on its kind:
  - **Stop at once:** a call past the limit (it may be waiting on a
    keychain prompt with nobody there), a keychain or credential error, a
    send that may have posted, or state twapp cannot save.
  - **Stop after three in a row:** credential, channel or permission errors
    (`invalid_auth`, `not_in_channel`, `missing_scope` and the like).
  - **Retry:** anything else (the network, rate limits), on a wait from
    one minute, doubling, at most 30 minutes.

  A route stopped by a call past the limit starts again by itself once a
  later call by another route on the same profile works (`restart_hung`):
  both read the same keychain entry, so no prompt holds it. It waits as
  after any failure, longer each time, and stays stopped after six such
  calls in a row (`HUNG_TRIES`). A send that may have posted, a
  keychain error, and a route alone on its profile stay stopped.

  A stop holds only its own route. The window shows a note while a route
  that any of its sessions uses is stopped, with Try again (`hub_slack_resume`,
  the same as `twapp slack resume`). `SessionView.slack` carries the route's
  name, label, state (`ok`, `failing`, `stopped`, `none`) and last error,
  which `twapp status` prints and the panel shows, with the state as a badge,
  while the state is `failing` or `stopped`. `twapp slack
  resume [--route]` leaves its request in `resume.json`, which the window
  takes on its next pass: it clears the error and makes that route's
  unconfirmed sends again. A change to the route also clears its stop.
- **State.** The window alone writes `~/.local/state/twapp/slack/`, a
  directory only the owner can read. It holds:
  - `state.json`: each route's settings, start and last error; each post's
    route, message ts and permalink, the newest reply seen, and an answer
    waiting for its session; and the unconfirmed sends;
  - `slack.log`: posts, answers and ignored replies;
  - `bump/`: one file for each `twapp decision bump` not yet posted;
  - `requests.json`: each requests channel's cursor, last error and
    requests (where each went, what its session is still owed), kept 30
    days after they finish.

  Each post in `state.json` also keeps its reminders: how many the route
  posted, when the last one went, and their texts.

  A `state.json` that does not parse is moved aside as
  `state.json.bad-<seconds>` and logged, and posting starts afresh from
  then. A post that cannot be followed (its session's asks do not parse, or
  its route was removed or changed) is dropped after 7 days. Closed posts
  are dropped after 30 days.

## History of deleted sessions

A session's yak log, asks, blockers and notes are the record the Yaks report
and the journal build from, and both read them from session directories.
Deleting or forgetting a session would take that record with it, so
`cli::retired::retire` first copies the directory's `.twapp-*.json` files to
`~/.local/share/twapp/retired/<session id>/`, with `retired.json` naming the
session key it had and whether it was deleted or forgotten. A delete is how
the user wraps up finished work, so every deleted session is kept; a
forgotten one (a session whose conversation is gone) is kept only when it has
a yak log, asks or blockers. A delete whose copy fails deletes nothing; a
forget skips that session. A day's journal facts list the sessions deleted
that day as `wrapped_up`, with their main effort, ticket and start date, and
the day's digest names that work as finished. The
Yaks report lists retired sessions marked deleted, and the journal reads them
as sources under their old key, so a day not built yet still gets their
tangents, asks and blockers. The conversation itself is deleted, so such a
day has no prompts or replies from it.

## Harness migration

`cli::harness::build_migration_prompt` is shared by the launcher, restarts and
CLI resume and formats an explicitly prepared export. `cli::migration::export_history`
locates the source conversation, copies the entire saved JSONL transcript into the destination's `.twapp-migration/`
directory, and exports every saved user/assistant text message and compaction
summary in transcript order. Dialogue parts are at most 24 KiB, splitting
long messages at UTF-8 boundaries without shortening their text. A manifest
lists every part and the raw snapshot that retains tool calls, results and
non-text records. Snapshot files are private to the user and ignored by git.
Pending launch retries reuse a complete export of the same source path, provider, size and modification
time. If the transcript changes, a new immutable export preserves the previous
snapshot for conversations that already reference it. Corrupt saved fork briefings
are reported as recovery gaps rather than silently discarded. When a receiver
has not written readable history, switching or forking the copy to another harness
falls back to its saved source briefing and reports the unavailable intermediate
history. A readable intermediate transcript takes precedence over that fallback.

The receiving harness is instructed to read the manifest and every dialogue
part before acting, reconcile earlier corrections and decisions with the
repository, and report any unread history. This supplies saved history; it
does not transplant a harness's internal state or guarantee that a model can
retain an arbitrarily large conversation in its context. Missing source
transcripts and formats without a history reader, including Antigravity's
conversation database, are named as recovery gaps.

Claude lookup uses the recorded project and falls back to locating that
conversation under other projects. Codex reads its rollout in `sessions/`
or `archived_sessions/`, rather than the input-only `history.jsonl`. A fork
converted before its first transcript is written falls back to `forked_from`.

The Fork dialog accepts a target harness. `twapp resume --fork --provider
codex` (or `claude`) uses the same backend. A same-harness fork keeps the
harness's native fork mechanism; a cross-harness fork creates a fresh target
conversation with the saved source history. The copy receives no native
conversation handles from its parent, so switching the copy's harness later
cannot resume the parent's conversation. No source-harness request is needed,
so usage exhaustion does not prevent a copy from being made.

Synchronous `cli::fork::prepare_fork_session` is shared by CLI and GUI callers
and accepts transcript roots and an optional resolved ticket. The GUI resolves
a requested ticket before preparation. The GUI opens the prepared
arguments in its in-process hub; the CLI sends them to the native window over
`hub.sock`, since a CLI process has no in-process GUI hub.

Opt-in verification uses synthetic conversation fixtures:

```sh
cargo test --manifest-path src-tauri/Cargo.toml --test migration_live -- --ignored
cargo test --manifest-path src-tauri/Cargo.toml --test migration_cli -- --ignored
```

The receiver checks use real Claude and Codex authentication and consume usage.
Claude's schema-validated result is checked independently of explanatory prose.
The CLI check requires an installed, running native twapp window. It opens a
separate Claude fork, verifies its terminal, inherited notes and ticket, and
unchanged source metadata and transcript, then closes only that test session.
It does not click the GUI Fork dialog or verify interactive approval prompts.

The fork dialog can also be checked headlessly with a mocked Tauri boundary:

```sh
# With Playwright available in node's module search path:
npm run dev -- --host 127.0.0.1
node scripts/verify-fork-dialog.mjs
```

`TWAPP_URL` overrides the Vite URL; `PLAYWRIGHT_MODULE` accepts an installed
Playwright module path. The check covers both themes and three sidebar widths,
conversion arguments, cancellation through each close control, reopening after
switching source sessions, and clean inputs after success. It writes screenshots
and results to `TWAPP_ARTIFACT_DIR` or a temporary directory. This checks rendered
UI behavior; it does not drive the native window's Fork button.


## Archive

Claude deletes transcripts after its cleanup period (`cleanupPeriodDays`,
measured from the file's last change), so a session left closed long enough
has nothing to resume. Archiving a session closes it and copies its
transcripts into `.twapp-archive/transcripts/` in the session directory: the
Claude conversation, found under whichever project holds it, the subagent
transcripts beside it, and the Codex rollout. `archive.json` records the
note, when it was archived, and each copy with the path the harness reads.

- **Restore.** `harness::prepare_launch`, which every launch goes through,
  first copies back any kept transcript missing from its path, so the
  harness resumes the conversation as if it had never been removed.
- **Keeping the copy current.** Closing an archived session that was open in
  the window copies its transcripts again, and so does archiving it again. A
  copy whose original is gone stays in the archive.
- **Protection.** Delete (window and CLI) refuses an archived session, and
  forgetting sessions with no conversation skips it. Unarchiving restores
  anything missing, then removes `.twapp-archive/`.
- **Surfaces.** Archive at the bottom of the session settings (with an optional note)
  and on each row of All sessions, which shows an Archived badge with the note,
  searches notes, and has an Archived only filter; `twapp archive [--note]`
  and `twapp unarchive`.

## Quick tasks

A quick task is a session for one small piece of work that leaves the window
once it is done. `quick_task` in `.twapp-session.json` marks it, and
`cli::quick` holds its rules.

- **Starting.** `twapp work --quick`, or Quick task in the new session form,
  makes the session in `quick-tasks/<name>` under the work directory, adding
  `-2`, `-3` and so on rather than reusing a directory, since quick tasks often
  share a name. `--brief` (What to do, in the form) is the agent's first
  message. Claude and Codex take it as their opening prompt, which the command
  names as `-- "$TWAPP_BRIEF"` for the same 1024-byte reason as the session
  context, with the value in the spawn request's environment; the `--` keeps a
  brief that begins with a dash, such as a pasted list, from reading as an
  option, which both harnesses reject. Another harness,
  or a command given with `--run`, gets it typed for the user to send, as one
  line of plain text, since a shell that got it (a harness that is missing or
  exited) would run every line but the last, and other control characters can
  accept or edit the line. Only the
  first start carries it, through the session's pending launch arguments.
- **Instructions.** `session_env` adds `quick::CONTEXT` to `SESSION_CONTEXT`
  for a quick task: rename the session once the work is understood, follow the
  user's own instructions on whether it needs a ticket and what finishing it
  involves, and run `twapp done --summary` when nothing is left.
- **Done.** `twapp done` records `quick_task.done`: when, the summary, and
  whether the session's own agent set it during a turn. It refuses while a
  blocker, decision or action is open. `--undo`, and Keep it in the panel,
  clear it.
- **Archiving.** Every fifth status poll, `Hub::archive_done_tasks` archives
  each task marked done once `quick::ready_to_archive` holds: the user is not
  on it (selected in a focused window), no blocker or ask is open, follow-ups
  included, and the agent is idle, after the turn that set the mark when its
  own agent set it. The session's state, the selection and the focus are
  checked in the same lock hold that takes the session out of the window
  (`HubInner::take_finished_task`), so a task the user went to, or whose agent
  started a turn, since the last poll stays. The same lock hold records a
  `CompletedTask` (name, summary, when) marked `copying`, saved to `hub.json`
  with the removal, so the task is in the session list or the completed list
  at every moment. Every ready task is taken out and its terminals stopped
  before any copy is made. A thread off the poll loop then archives each with
  the summary as the note, the only write of that copy, and clears `copying`,
  recording why the copy failed if it did. At start the window makes again
  every copy a quit cut short. An open of the task (`open_args`, and Reopen
  before it unarchives) waits for its copy, off the main thread and the async
  runtime, so its agent never resumes on a transcript still being copied; past
  two minutes the open is refused and the task stays marked. Times are
  compared parsed, not as text.
- **Completed.** The snapshot carries the tasks completed in the last 30 days.
  The sidebar lists the last week's under Done, each with its summary and
  Reopen, which unarchives the session and wakes it. A task that enters the
  window again (Reopen, `twapp wake`, opening it from All sessions) loses its
  done mark and leaves the list.
- **Surfaces.** A bolt on the task's row, a check once done, the panel's Quick
  task block, `twapp status`, and New quick task in the command palette. A done
  task's row and panel name the open asks and blockers that keep it in the
  window (`keptOpenBy` in `src/hub/quickTask.ts`, matching `quick::waiting`);
  with none open they say it is archived when the user leaves it.

## Window layout

- **Layouts.** `right` (the default) puts one sidebar right of the terminal,
  with the selected session's details above the session list (the list can
  move above the details); `left` puts the
  same sidebar on the left; `split` puts the list on the left and the details
  on the right. Widths and the list's share of the sidebar are adjustable and
  kept per viewer.
- **Session list.** Sessions in the user's order. Each row shows the color,
  state, name, time in that state and the headline; the full list in `split`
  also shows the ticket and state label. Sessions that need attention are
  tinted and counted in the header. Selecting a suspended session starts it.
  An eye in a lane's header hides that lane's stopped (`suspended`) sessions;
  the setting is per lane, kept per viewer, and applies to the full list and
  the switcher. The selected session and one that needs attention stay
  listed, a lane with every row hidden says how many are hidden, `⌥⌘↑`/`⌥⌘↓`
  skip hidden rows, and a drag still sends the full order, hidden sessions
  included.
- **Started sessions.** A session another session's agent started with `twapp
  work` records that session's key (`started_by` in its session file;
  `--separate` leaves it out and sets `ungrouped`). The list shows it right under that starter,
  indented with a branch line, whatever its own lane, so one effort reads in
  one place: `laneRows` in `src/hub/railFilter.ts` follows `started_by` up to
  the top-most starter the list shows and nests every session below it one
  level deep, by lane and then in the user's order. A session whose starter is
  hidden or not in the window, or whose starters loop, is listed in its own
  lane. Nested rows fold with their starter's lane, count there and take the
  `⌘` numbers and `⌥⌘↑`/`⌥⌘↓` steps of where they show. A drop from outside
  the group on a nested row lands as a drop on its starter. Within the group a
  row moves next to another of its own lane (after it when dragged down, so
  the group's end can be reached, and just after the starter when dropped on
  it) and keeps that lane; nested rows follow lane order, so a row of another
  lane is no target, and a starter dropped on its own group stays put
  (`dropTarget` and `leavesGroup` in the same file). A nested row dragged out
  of its group leaves it. Whether a nested row is hidden as stopped, and the
  lane it returns to, follow its own lane. **Show on its own** in a nested
  row's menu or the command palette, `twapp ungroup`, or that drag clears
  `started_by` and sets `ungrouped`, as `twapp work --separate` does. `twapp group --under <dir>` sets a
  starter by hand. `twapp group --backfill` (`cli/group.rs`) finds starters
  for sessions made before `started_by` existed: a Bash call `twapp work
  --name <name>` in a Claude transcript names a session, and the transcript's
  conversation id (or, failing that, its working directory) names the session
  that ran it. A match needs one session of that name made between 2 minutes
  before and 15 minutes after the call (both times known), no starter yet, no
  `ungrouped` mark, no `--separate` on the call and no loop; a name more than
  one session or starter fits is reported instead. A session made since
  `STARTERS_RECORDED_SINCE` (when `started_by` began being recorded) that has
  no starter is on its own by choice, possibly ungrouped before `ungrouped`
  existed, so it is reported, not grouped. `--yes` writes through
  `group_under_if_unset`, which reads the session again and leaves it alone if
  it was grouped or ungrouped while the transcripts were read.
- **Thin bar.** Each sidebar collapses to a strip a few pixels wide with one
  tick per session, colored by what the session needs; a tick selects its
  session and hovering the strip shows the full sidebar over the terminal.
  While the details are collapsed, a status line above the terminal shows the
  session's state, what it needs, and how many other sessions need attention.
- **Terminal.** The selected session's terminal, with its extra shell tabs.
  `⌘`-click on a file path previews it; a path may be relative to the
  session directory or start with `~/`. Resting the pointer on an image path
  shows its thumbnail, read from the file each time.
- **Runs.** While the agent runs a command or a program in a shell tab
  reports over OSC 7501, or one ended in the last three minutes, a status
  pill sits over the main tab's top-right corner, where harness interfaces
  rarely draw (`hub/RunPill.tsx`, `hub/runs.ts`). It names the run that
  matters most (one waiting on the user, else the newest running one, else
  a fresh failure, else the latest to end; never a watcher, below), counts the others, and shows the
  time it has run, or what a waiting lead waits on; a thin line under it
  moves while that run works and takes the run's color once it ends or
  waits. A screen reader hears a run that ends or starts waiting, once. A click opens it in place into every run it
  holds, with each run's command and what it last said; Escape on the pill
  or a click outside closes it. The details list what runs now in a
  Running section above the summary (folded to its count until opened, then
  kept as the user left it; gone when nothing runs). While that section is
  open in a shown sidebar and something runs, the pill hides its capsule,
  since the section lists the same runs; it stays mounted, so its status
  line still speaks and the keyboard goes back to the terminal if it was on
  the pill. Hub holds the open state (`hub/runsOpen.ts` keeps it in
  localStorage) and passes it to both. What ended in the last
  half hour folds into one line under it, "Ended lately 5, 1 failed",
  and a session's row in the list shows a turning ring with the number of
  runs going now. A program run shows its progress and, while it waits,
  what on (`waits on your approval`) in the approval color. A run whose
  program reports in a status feed shows in the details' lists, and not in
  the pill, its stages with a glyph per state, their messages and progress,
  the command that would unblock it with a Copy button, its links, which
  open in the browser only when clicked, its warnings, and the runs it
  started; the window never runs an action's command or opens its URL by
  itself. What a run last said is a monitor's latest
  event, or the last line of its output file with a letter or digit: for the session on screen,
  `hub_run_outputs` reads the files of the runs the status engine listed
  (only `tasks/<id>.output` files, the last 16 KiB, escapes removed), every
  3 seconds while one of them runs.
- **Watchers.** A command that only waits for something to happen may run
  for days, so it is not shown as work. `isWatcher` (`hub/runs.ts`) takes a
  monitor, a known waiting command (`twapp decision wait`, `twapp action
  wait`, `twapp decision add --wait`, `twapp action add --wait`, `twapp blocker wait`, `slck watch wait`, `slck watch listen`), and a background command whose description
  starts with "Wait for" or "Watch" and names no end ("until"), and one that
  sleeps in a loop until a time (`hub/waits.ts`), until that time comes: what
  it does next is work. A command with no description that waits in such a
  loop is named by what it waits for ("Wait until 3:18 PM"). One that
  reports progress or waits on the user is work, and how long a run has run
  says nothing. Watchers neither lead the pill nor count in it: with nothing
  else to show, the pill is a small eye with their number, which opens into
  them. The details fold them into one line of their own under Running, a
  session's row shows a faint eye beside the count of its work, and their
  time reads as since when. One that ends well or is stopped clears without
  a word; one that fails shows as any failure does.
- **Images from the latest turn.** Under the main tab, the strip shows
  images from the most recent turn with tool images in a Claude or Codex
  session (`status::images`). Claude uses `tool_result` image blocks from the
  session's own records. Codex uses inline image data URLs in tool outputs.
  The reader skips user attachments and remote URLs. It starts with the
  last 8 MiB and widens the scan up to 512 MiB until it finds the entire
  turn. Later reads take only new lines unless the file changed. Reads run
  off the main thread as the transcript grows, for the session on screen
  only, one at a time and at most every three seconds (`hub/imageReads.ts`).
  The reply lists the images without their bytes. For Claude's `Read`
  or a single Codex `view_image` result with an absolute path, the viewer
  tries the file first so a GIF animates (`hub/pictures.ts`). If it is gone or
  too large to read, and for any other tool's image (an MCP tool's render, a
  screenshot), the window asks for the transcript's copy by its place in the
  transcript (`hub_turn_image`). A picture loads as its tile nears the
  visible part of the row, once for each time the agent showed it, and the
  tile and the preview share it. The row stays scrolled to the newest
  picture unless it was scrolled back. The newest image's tool call names
  the set. Closing the strip records that call per session in local storage
  (`twapp-closed-images`, versioned, pruned to open sessions), so it stays
  closed until the agent shows another image. A tile opens the preview,
  which steps through the pictures with `←` and `→`, says when it shows the
  agent's copy in place of the file, and drops a read that finishes after a
  later one began; pictures 256 pixels wide or less are drawn large with
  sharp pixels.
- **Details.** Summary, restart, fork and close; ticket (link, change, unlink,
  refresh); notes; session settings.
- **Overview.** A card per hosted session with its full summary and what it
  needs, the Triage action, and the list of every known session for opening
  one that is not hosted. Its Resources tab (`hub/Resources.tsx`,
  `hub/resourcesModel.ts`) lists each session's memory, CPU and processes,
  flags sessions whose agent runs while parked or idle for three days, and
  stops one's main terminal on request (the session resumes when opened; its
  other tabs keep running). Disk is measured only when asked
  (`hub_measure_disk`, `gui/disk.rs`): the session directory plus Claude
  Code's scratch directory for its conversation. The hub measures one session
  at a time on its own thread and sends each result as `hub:disk`. A walk is
  given up after two minutes, and a session's whole measurement, reading its
  files included, after both walks' time, so an unreachable volume never
  stalls the run. The hub keeps the last results (`hub_session_disk`), so a
  second request while one runs starts nothing and closing the tab loses
  nothing. A given-up walk is marked (`gave_up`) and reads "over 2 min"; the
  total counts only finished sessions, says how many of the open sessions it
  covers and how old the oldest reading is, and a rerun that gives up keeps
  the earlier full reading.
  The tab also lists agent processes outside every session
  (`hub/OutsideAgents.tsx`, `hub_outside_agents`, `status/outside.rs`):
  processes whose `ps` name is a harness binary (`proctree::harness_of`, the
  same test that finds a session's harness, so Claude Code's native
  `claude/versions/<version>` path and its `claude <role>` helpers count for
  both) and that are neither the terminal host nor below it. Every process
  belongs to one group: a group starts at such a process with no harness
  above it, or whose nearest harness above it is an `<agent> daemon`, or that
  is a daemon; a harness started further down (through a shell another
  harness runs) stays in its ancestor's group, and a group stops at any
  daemon below it. A daemon's row counts only itself, since it hosts
  unrelated work for many sessions, some of it started by sessions in this
  window. A failed `ps` is an error, not an empty list.
  A group is a leftover when it is hosted by a daemon, or is a background
  host (`bg-pty-host`, `bg-spare`) whose parent is gone, everything in it is
  an agent process and no daemon is below it, it uses under 10% CPU, and it
  is at least 30 minutes old. One CPU sample cannot tell a run that is
  waiting from a finished one, so the rule rests on those forms:
  interactive, desktop-app and headless runs are listed but never
  leftovers, whatever their parent (pid 1 may be launchd starting a job
  itself). A hosted task waiting on a response can still match, and the
  section and its confirm say so. Only leftovers can be
  stopped (`hub_stop_outside_agent`, SIGTERM deepest first): the hub scans
  again and asks `outside::stop_target` first, so one that started working,
  joined a session or whose pid was reused is refused, a signal the process
  refuses is an error, and only "no such process" counts as stopped. A row
  shows the harness and, when it is a flag (without its value) or a known
  subcommand, its first argument; anything else could be prompt text. The
  tab refreshes the list every ten seconds while the window is visible.

Keyboard:

| Shortcut | Action |
|---|---|
| `⌘1` to `⌘9` | Select the session at that position among the rows showing, top to bottom (folded lanes and hidden stopped sessions are skipped). |
| `⌘J` | Jump to the next session that needs attention. |
| `⌘[` | Back to the session viewed before this one; again to return. The panel footer shows the same, at the left of the version. |
| `⌘K` | Command palette: switch to or open any known session, new session, fork, settings. |
| `⌥⌘↑`, `⌥⌘↓` | Previous or next session in the rail. |
| `⌘0` | Overview. |
| `⌘N`, `⌘⇧N` | New session, fork the selected session. |
| `⌘T` | New shell tab |
| `⌘⇧F` | Search saved Claude or Codex dialogue |
| `⌘W` | Close the transcript viewer if open, otherwise close the shell tab |
| `⌘⇧[`, `⌘⇧]` | Previous or next tab. |
| `⌘\` | Collapse the sidebar to a thin bar or expand it (`⌘⇧\` for the session list in `split`). |
| `⌘,` | Settings. |
| `⌘=`, `⌘-`, `⌘⇧0` | Zoom in, out, reset. |

The list keeps the user's order (drag to reorder) rather than sorting by state,
so a session's `⌘` number does not change with its state, except in a lane
hiding its stopped sessions: a row that leaves or rejoins the list there
shifts the numbers after it. Sessions sit in
one of four lanes the user assigns (`priority`, `background`, `blocked`, `parked`); every
view lists them lane by lane, keeping the user's order within each; the
session list also nests started sessions under their starters (see Started
sessions). A new
session starts at the top of its lane. The backend
holds one order across all sessions and the frontend groups it, so a drag sends
the new full order and, when the row changed lanes, the new lane.

A blocked session carries `blocked_since` (when it was moved to Blocked) and
`checked_at` (the last time the user sent it input ending in a carriage
return). Its attention is muted except for `needs_approval`, so it stays out of
`⌘J`, the attention count and the dock badge while it waits on someone else.
Only the user moves a session out of Blocked.

Parked retains sessions outside the active work queue. It starts folded, has no
blocked clocks, and suppresses attention navigation, badges, window attention
requests and triage participation. Status remains visible and terminal processes
keep running. Only the user changes its lane; parking never archives a session
or changes its conversation handles.

## Starting feedback

Resuming a session can take seconds before the harness draws: the resume
arguments are rebuilt from the session file and transcripts, and the harness
loads its conversation. A shell tab is covered by a "Starting" card with a
running count of seconds from the moment it starts until its first output
byte. The main tab keeps the card until the status engine leaves `starting`,
because its first bytes come from the login shell `ptyd` types the harness
command into. The card fades in only after a short delay, so a tab that draws
at once never shows it. Keys typed before the
PTY exists are dropped, not queued. Opening a session that is not yet in the
window (the palette, the library) shows "Opening" until the backend returns
it, and neither path runs twice on repeated Enter.

## Efforts

A session's effort comes from, in order: the user (`hub.json`, source
`user`); the agent that started another session for the same goal and named it
(`twapp work --effort`, source `agent`), used only when no session up the new
one's links (`forked_from`, `started_by`) is in an effort, and then recorded
on every session those links join that is in no effort yet; a started session otherwise records the
nearest effort up its links, and changing a session's effort changes it for
the sessions under it that share it (a group made only by a shared epic or
ticket is not recorded, so a name given replaces it); taking a session out of its group
(**Show on its own**, `twapp ungroup`) leaves the effort it recorded, which
`twapp effort` changes or clears; **Find related sessions**, which sends every hosted session's
name, ticket, epic, main effort and headline to one metered small-model call
and stores the groups it names (source `auto`, replaced on the next run, never
over a `user` or `agent` effort); and links the frontend computes on every render, which
join sessions sharing an epic or a ticket, a fork and its parent, or a session
and the one that started it (`started_by`). A link needs two sessions to make
a group. A forked or started session takes the effort of the nearest session
up its links that has one; a group without one is named after its epic or
ticket, else after its top-most starter or original.

## Session context

Every main-tab launch goes through `Hub::main_spawn_request`, which adds
`SESSION_CONTEXT` to the harness command: `--append-system-prompt` for
Claude, `-c developer_instructions=...` for Codex; Antigravity has no such
option and runs unchanged. The command names the text as
`"$TWAPP_SESSION_CONTEXT"`, which the spawn request sets in the shell's
environment, because ptyd types the command into a shell that may still be
starting, and macOS cuts a line typed before the shell's line editor reads it
at 1024 bytes. The text tells the agent it runs in twapp and
points at `twapp blocker`, `twapp decision`, `twapp action`, `twapp followup`,
`twapp note` and the twapp skill, which the window writes to
`~/.claude/skills/twapp` and `~/.codex/skills/twapp` at start, and the
`twapp-switch-login` skill to `~/.claude/skills/twapp-switch-login`, when their
content differs from the built-in copy.

The context is fixed for the life of the harness process. An agent started
by an older twapp hears what changed from `skills/twapp/CHANGES.md` once it
waits for input out of view (`gui/instructions.rs`, see Instructions
changed), so it needs no restart. One started without the
context at all (by hand in the main tab) does not know twapp's commands: the
status poll reads each harness process's command line once per process and
sets `stale_context` on the session when it lacks the context's opening
sentence (`CONTEXT_OPENING`); the panel then offers Restart, which resumes the
same conversation with the current text.

## Blockers

A session records what it waits on outside itself in `.twapp-blockers.json`
(`twapp blocker`). A blocker is `waiting`, `updated` or `resolved`, and may
carry a check command. The window lists the open blockers of every hosted
session in each `SessionView`.

A thread wakes every minute and runs, one at a time with a pause between
them, the checks that are approved and have not run for an hour. A check
runs under `/bin/sh -c` in the session directory with a 60-second limit. Its
standard output, with trailing whitespace dropped, is hashed: the first result
is the baseline, and a different one marks the blocker `updated`, which gives
the session attention in any lane until the user next views the session. The
blocker stays `updated`, and the panel shows it so, until the user marks it
seen (the latest output becomes the baseline) or resolves it. A failing check records its error
and changes nothing else. An updated blocker is not checked again until seen.

Blocker files are written by agents in any directory, so the window runs only
commands the user approved, matched exactly and per session directory (Run
check's "Run now and every hour"; "Run once" runs a command one time without
approving it; both refuse a command that changed in the file since it was
shown), from
`~/.config/twapp/approved-checks.json`. `twapp blocker approve` writes the
same approval from the terminal, for the check text the blocker holds when it
runs. `twapp blocker check` runs checks
directly, as any command the user or agent runs in the terminal would.

The same thread sends updates that nothing delivered. An updated blocker
whose news (a changed check, a report, a watched change) no `twapp blocker
wait` delivered (`delivered`) and no Send sent (`sent`) within a minute is
pasted into its session and submitted, as Send pastes it plus Enter, when
the session's main tab runs, its turn has ended (agents it started in the
background may still work), it is not the selected
session, it is not parked, and the user has not typed into it since last
pressing Enter there (a draft would be submitted with it; what the terminal
sends on its own is not typing); one per session
per minute, oldest first. It is marked seen with `sent` by `window` before
it is written, so a failed record sends nothing, and the conditions are
checked again just before writing. The window's write bypasses `Hub::write`,
so it neither counts as the user typing nor restarts a blocked session's
clock. Every paste of an update, by Send or by the window, drops control
characters other than newlines and tabs, so quoted third-party text cannot
end the paste early; the message itself tells the agent that quoted text is
information, not instructions. A watched change that does not notify is
logged `watched_quiet` and is not news. `blockers.wake_sessions: false` in
`config.yaml` turns this off.

A blocker can instead watch an external item through a source a plugin
installs (`twapp blocker add --watch <source>:<id>`); the window's watch loop
(`gui/watch.rs`) polls those items for sources the user approved, within
each source's policy, and delivers each change to every blocker watching it.
`BlockerView.watched` carries the item and its source as the watcher last saw
them; `hub_watch_poll` (with the digest of the source file shown, and an optional
approval) and `hub_watch_resume` back the card's Check now, Allow and
Resume.
[watch.md](watch.md) describes sources, the store, the policy and delivery.

## Ticket history

`.twapp-ticket.json` is the session's current ticket; `.twapp-tickets.json`
keeps every other ticket the session has been under. `ticket::write_linked`
(the GUI's Link, `twapp ticket link`, and the window's automatic link) and
`twapp ticket create` record the new ticket and, when it replaces another,
the previous one, so a ticket file written at session creation is kept once
replaced. Unlinking keeps the removed ticket; a refresh updates its title and
status. A summary that names a ticket records it with when it was seen, and
the window fetches its details once when it is neither linked nor being
linked. The `SessionView` carries every entry but the current ticket, the
latest first.

A session with no history file is seeded from the journal's activity trail,
which records the linked ticket and its title with every summary: each ticket
there becomes an entry with its first and last sighting. The journal loop
seeds hosted sessions at start and on every pass after.

## Pull requests

`.twapp-pulls.json` holds the pull requests found in the session's transcripts
and how many bytes of each transcript have been read. A thread wakes every
minute, reads the whole lines appended to each hosted session's current
transcript since the last scan (a line still being written waits for the
next), and records every `https://github.com/<owner>/<repo>/pull/<n>` with
its mention count and first and last transcript timestamps. Both harness
formats are read the same way: a line is parsed only when it contains a
GitHub URL or `gh pr create`.

A pull request is marked worked on when the output of a tool call that ran
`gh pr create` holds its URL and no other pull request URL. The call is a
Claude `Bash` `tool_use` or a Codex shell call (anything but `apply_patch`)
whose command runs `gh pr create` at the start of a command, after `;`, `&`,
`|`, `(` or `$(`; a file write or a quoted search pattern that contains the
words is not one, and a PR named in the create command's own body stays a
mention. The output is matched by `tool_use_id` or `call_id`. `twapp pr add`
marks one by hand; `twapp pr remove` and the dialog's Hide set `hidden`, which
later mentions do not undo.

The same thread fetches the due ones with `gh pr view --json`, one call a
second: one never fetched, an open or draft one worked on after ten minutes,
an open mentioned one after an hour, one whose fetch failed after thirty
minutes, and a merged or closed one never again. Checks reduce to failing
(any failed, errored, timed out, cancelled or action-required run), pending
(any still running) or passing. `hub_pulls_refresh` scans and fetches every
visible one at once.

The window's snapshot carries the visible ones without their descriptions
(`brief`), and reads a session's log again only when the file changed: the
window asks for every session's on each change, and descriptions are most of
the log. The Pull requests tab reads them with `hub_pull_bodies` when it
opens and when one was found or fetched since.

### Review view

A pull request link anywhere in the window (a pull request card, a note or
summary, the Board, a terminal) opens the review view (`hub/PullView.tsx`)
instead of the browser: `openLink` in `hub/pullLinks.ts` sends a URL that
`pullUrl` recognizes there, a possible ticket to the ticket view (below), and
any other URL to the browser. A link into the
pull request already on screen, such as a comment's anchor, goes to the
browser, which can scroll to it. The view loads on first use, since it
carries an HTML parser.

The view is for seeing what a pull request changes and where it stands
without opening the forge, so it leaves files and diffs out. Its overview has
where it stands (`standing` in `hub/pullSummary.ts`: conflicts, failing
checks, requested changes, open threads, then what waits and what is done),
its deployments, the description with its pictures taken out, the pictures
as a gallery, and the latest comments and reviews.

What a description says about itself shows as chips under the head, on every
tab, and is left out of the overview's description (`hub/pullMeta.ts`): the
`Key: value` lines its last paragraphs consist of (git's trailer form, such
as `Requires-Deployed: owner/repo#12` or `Model: ...`; a value over 120
characters is prose and ends the run), and a first heading that is only a
link, such as a ticket, with a reference link resolved from its definition.
Hidden comment lines among the trailers (such as twapp's session marker) are
skipped, and reference links in any value are resolved from the
description's definitions. On GitHub, `PullView` makes an `owner/repo#12`,
or a `repo#12` (the pull request's own owner) whose name has a lowercase
letter, dot or hyphen, so `PR#12` stays a word, in a value a link on the pull request's own host, which
opens the review view; one already inside a link or a code span is left as
written. The parser knows no forge: `linkRefs` takes the forge's address
for a pull request, which `PullView` gives as GitHub's. The overview's
description is the text as written when nothing was taken. Lines like these in the middle
of the text stay where they are, since there they may be prose.

It reads the pull request when it opens, with `hub_pull_view`, and keeps
nothing: `gui/pull_view/` builds one provider-neutral `PullView` and each
forge has an adapter that fills it. GitHub's (`github.rs`) reads the pull
request with one GraphQL query (`github.graphql`) through `gh api`; a merged
one takes a second query for its environments' deployments (below). When
GitHub refuses part of a query (a token that cannot read deployments), the
rest shows and `truncated` names what it refused. Lists past the query's page
(comments, reviews, threads, thread comments, checks, commits) are named in
`truncated`, and the view says so. A comment-only review with no text of
its own is left out of the timeline, since its thread comments are in the
threads, and so is the viewer's own review still being written; approvals and
requested changes stay, with or without text.

Comments, reviews and threads that automation wrote fold in the conversation,
each unbroken run of them into one line, and the overview's latest activity
and open-thread count leave them out. Automation is an app's account (GitHub's
`Bot`) or a login `pull_view.automated_authors` in `config.yaml` names, for
reviewer bots that sign in as a user. What the forge hides (minimized
comments) folds the same way.

Pictures come from the forge's rendered HTML (`bodyHTML`), whose image URLs
GitHub signs for a few minutes, so a private repository's uploads load
without a GitHub session. `pictures_in` takes every `<img>` less decoration
(emoji, badges, anything drawn 64 pixels or smaller) and anything not hosted
by the forge, so opening a pull request tells no author's server who looked.
Descriptions and comments render through `rehype-sanitize` with pictures
removed from its allowed tags; each one's pictures show under it instead.

Deployments are the pull request's last commit's (its previews), and, once
merged, the environments deployed most recently across the repository, less
previews: for each, what runs there and whether it has the change, from
GitHub's compare of the merge commit with the deployed commit (one call per
environment, run side by side). What runs there is the environment's active
deployment, which is not always its newest record (a deploy tool can record
its run after the deployment it made); a newer attempt still going or failed
is shown instead, with when the active one went out. A good deployment made
before the merge cannot have the change and is not compared, and an
environment last deployed long before the pull request opened is left out.

Environments that are an Actions job's are left out too. GitHub records a
deployment for every job that names an environment, and workflows name one
just to reach its secrets or a cloud role (a build's registry login, a publish
step). Such an environment names no URL in any deployment, runs from branches
other than the default one (a deleted branch counts), and its latest
deployment was recorded by GitHub Actions (`performed_via_github_app`, from
the REST API: one call per environment that fits the rest, side by side). A
deploy tool records its own deployments, and a deploy job runs from the
default branch or a tag or gives a URL.

A session's marker is a random id kept in `.twapp-pulls.json` (`marker`),
created by the first `twapp pr marker`. Agents end pull request bodies with
`<!-- twapp-session: <id> -->` and add a `Twapp-Session: <id>` commit
trailer. Every fetch reads the markers from the full body, before it is cut
to the kept length, into `markers`; a pull request whose body carries the
session's own marker is marked worked on. The id is random so that a marker
in a public repository names nothing; the trailer is for `git log` readers,
and twapp reads only the pull request body.

`twapp who` answers across sessions from the window's snapshot: a pull
request matches each session whose `.twapp-pulls.json` has it, a ticket key
matches the linked ticket, the earlier tickets in `.twapp-tickets.json` and
pull requests whose title or head branch names the whole key, and a
repository matches the session's open and draft pull requests in it. For a
pull request or a ticket it then reads the sessions on disk that the window
does not host (`closed_sessions` in `cli/who.rs`, the same scan as `twapp
sessions`) and lists those whose ticket it was or that opened a matching pull
request, as `closed` or `archived` with the `twapp wake` command. One that
only mentioned it is left out, and so are closed sessions for a repository,
because nothing refreshes the state of their pull requests. When no
session opened a pull request, its markers (from a session's fetched copy,
else one `gh pr view`) name the session that did, closed ones included, or
say it came from another machine or a deleted session. A
running Claude session's address is `uds:/tmp/cc-socks/<harness pid>.sock`,
the socket Claude Code listens on for messages from other sessions, printed
only while the socket exists.

Sessions coordinate through blockers keyed the same way. A blocker's `on`
holds the canonical pull request URL, ticket key or repository it waits on.
`twapp report` reads every other hosted session's open blockers from the
snapshot and, for each whose `on` covers a reported subject (the same pull
request or ticket, or the repository of a reported pull request), appends a
`reported` event whose `by` is the reporting session's name and marks the
blocker updated, writing the session's `.twapp-blockers.json` through
`blockers::update`. It then asks the window to re-read, and prints the
reached sessions with their message addresses. Delivery to the waiting agent
is the reporting agent's SendMessage, or the window's existing Send for a
session without an address; twapp polls nothing and types nothing on its
own. The update message a blocker sends carries its latest report since it
was last seen or sent.

Every report is also appended to `~/.local/state/twapp/reports.jsonl`
(`cli/reports.rs`), with the sessions it reached, whether or not any blocker
waited on it. A blocker that subscribes after the fact (`blocker add` or
`update` with `--on`) prints the latest reports that subscription would have
heard, on standard error so the new id stays alone on standard output, and
`twapp who` prints the latest for each subject.

The overview's Board (`hub/Board.tsx`) builds its rows in the frontend
(`hub/boardModel.ts`) from the snapshot and `hub_reports`, the newest 200
reports. A row is a pull request some session opened, a session's linked
ticket (status from `SessionView.ticket`, the last fetched
`.twapp-ticket.json`), or the subject of an open blocker's `on`; a pull
request's state is the freshest copy any session fetched. Reports attach to
a row with the same covering rule as delivery, and a ticket row lists the
board's pull requests whose title or head branch names it. The Board
re-reads reports on `hub:changed`, which `twapp report` sends even when the
report reached no blocker.

Only the session's current transcript is scanned, so pull requests from a
conversation the session left before the window first scanned it are not
found.

### Ticket view

A ticket link anywhere in the window opens the ticket view
(`hub/TicketView.tsx`) instead of the browser: its key, title, type, status,
assignee, priority, sprint, points, parent and description, with Open in Jira
(or GitHub). `openLink` sends a URL that `ticketUrl` takes for a possible
ticket (a GitHub issue, or a `/browse/KEY` or `selectedIssue=KEY` page) to
the view, which asks `preview_ticket` (`ticket::fetch_preview`). The backend
shows a GitHub issue, and a Jira issue only from the site jtk reads
(`jira_base_url`, matched by host), since another site's issue with the same
key is not the one jtk would fetch; for any other link it returns nothing and
the view sends the link to the browser. The view opens above the review view,
so a ticket chip in a pull request's description opens over it, and Escape
closes the ticket first.

## Rendering cost

Every hosted session keeps an xterm instance so its screen and scrollback
survive switching. Only the selected terminal is attached to the DOM and holds
the WebGL renderer. Switching moves the renderer, so one WebGL context exists
no matter how many sessions are hosted. Hidden terminals parse their output
but do not render.

The window is one process with one webview. A hosted session costs one PTY and
one harness process, plus an xterm buffer in the webview.

## Restore

The GUI records the hosted sessions, their rail order and lanes, the selected session and
the per-session last-viewed time in `~/.config/twapp/hub.json`. On start it
attaches to every PTY `ptyd` still holds. Sessions from the last run that `ptyd`
no longer holds come back as `suspended`. Those whose agent a restart stopped
are woken (below); the rest resume only when selected.

### Waking what a restart stopped

`cli/last_active.rs` is the record, `gui/last_active.rs` the waking.

- **The record.** Every poll writes the sessions with a running agent to
  `~/.local/state/twapp/last-active.json` when they changed, synced to disk:
  whether each is mid-turn and what it runs in the background, together with
  the boot session (`kern.bootsessionuuid`) and the terminal host's pid.
  Stopping a session on purpose (suspend, close, archive) takes it out at the
  next poll. An agent that ended otherwise stays for `ENDED_FOR`, since a
  shutdown can end agents moments before the window.
- **Finding a restart.** When the boot session or the host's pid differs from
  the record's, every agent in it ended with the old host
  (`Record::on_host`). Nothing is compared with the running terminals, so the
  session in view, which starts as soon as the page shows it, is found too. A
  window that only quit finds the same host and wakes nothing, and neither
  does a boot session or a host the window cannot read. Sessions an
  earlier restart left unwoken within a day stay on the list.
- **Waking.** `wake_loop` waits `SETTLE` after finding them, then starts
  them one at a time (`AT_ONCE`) with `Hub::wake` without selecting them,
  those with work under way first, with `restart.wake_pause` seconds between
  starts. Before each start it reads the free space on the home folder's disk,
  the kernel's memory status (`kern.memorystatus_vm_pressure_level` and
  `kern.memorystatus_level`) and the one-minute load average, and holds the
  next one while free disk is under `restart.min_free_disk` GB, memory
  pressure is above normal, less than `restart.min_free_memory` percent of
  memory is available, or the load is above `restart.max_load` (`admit`). The
  hold is kept with the restart for the note and `--dry-run`, read and written
  only through `Restart::hold` and `set_hold`: `held` carries only the two
  original memory reasons (`pressure`, `low_memory`, with `free_percent` and
  `min_free_percent`), and the later ones (`low_disk`, `load`, with `value`
  and `limit`) go in `held_for`. A release that does not know a reason fails
  to read the whole record and sets it aside, losing the sessions still to
  wake, so a release that rolls back must find only reasons it knows in
  `held`: a new reason goes in `held_for`, never in `held`.
  `twapp wake --last-active --json` reports the hold as `held` with
  `reason` and only its own pair of fields. An agent that has not started within `START_WITHIN`, or
  that stops again, is marked failed; it may show no agent for `GONE_FOR`
  first, and a failed one that turns out to run counts as awake. Each step is written before it is
  taken, so a window that quits midway goes on from there.
- **Telling.** A session that was mid-turn or had something in the background
  gets one message once it has waited for input for `CALM` with nothing typed.
  A resumed conversation reads as waiting before Claude has drawn its input, so
  the clock starts once Claude listens on its message socket, or after
  `READY_WITHIN` for a Claude that does not.
  One held by a dialog is told after the user answers it.
- **Showing.** The snapshot carries `restart` until the user dismisses the
  note (`RestartNote.tsx`); `twapp wake --last-active --dry-run` prints the
  same from the file.

- **Keeping.** A told session's commands are cleared, and the restart goes
  from the file once every session is done with and the note is dismissed, or
  after a day. A file that does not parse, or from a later format
  (`VERSION`), is kept as `last-active.json.bad`.

`restart.wake_sessions` sets `auto`, `ask` or `off`; a value or a file that
cannot be read asks. `step` in `gui/last_active.rs` decides each session's next
step from what the window sees of it.

### Instructions changed

An agent holds the twapp skill and `hub::SESSION_CONTEXT` as they were when
it started, so after a new build a running session does not know what
changed. `skills/twapp/CHANGES.md`, installed beside the skill, lists the
changes agents should act on, newest first, one dated `##` entry each, and
its first line records the digest of the skill and the contexts it describes
(`hub::SESSION_CONTEXT`, and `quick::CONTEXT` a quick task also gets);
a test fails when either changes without the digest, so a change cannot ship
without someone deciding whether it needs an entry. `gui/instructions.rs`
keeps, in `~/.local/state/twapp/instructions.json`, the newest entry each
session's agent knows, by heading: set when the window spawns its main tab,
and when it is told. It reads the file once and changes it under a lock,
writing a temporary file and renaming it; a record not renewed in 90 days is
dropped. A recorded heading the changelog no longer has counts as no record,
so a reworded heading does not send every entry again. Every 10 seconds it picks the first session that waits for input
out of view (`Hub::idle_out_of_view`) and knows an older entry, and sends it
the lines of the entries since (at most six entries) with
`send_blocker_update`, so a Codex session gets it through `cli::owed`; a
session with no record (started before this existed) gets the entries of the
last 14 days. One session is told every 30 seconds, since each message
starts a turn. A suspended or closed session is not told: it starts with the
new instructions.

### Free disk space

`gui/disk_watch.rs` reads the home folder's disk every 10 seconds with
`statvfs` (`cli/disk.rs`) and keeps it for the snapshot's `disk`: free and
total bytes, the thresholds (`disk.warn_below`, `restart.min_free_disk`),
the level (`ok`, `low`, `critical`) and the disk guard's last pass from
`~/.local/state/disk-guard/last-run.json`. The disk guard is an optional
cleanup job outside this repository (the user's own, run by launchd); twapp
only reads its file, using `at` (Unix seconds), `freed_kib` and the length of
`removed`, and shows nothing of it when the file is missing or has another
shape (logged once). It tells the frontend only when the
whole GB, the level or the guard's pass changes. The panel footer shows the
free space; below `disk.warn_below` a note says so (`DiskNote.tsx`). Its Free
up space button (`start_disk_cleanup`) starts a quick task named "Free up disk
space" with the reading in its brief (`disk::cleanup_brief`): find what takes
the space on the whole disk, since each session cleans only its own files,
delete what can be rebuilt or downloaded again and no process uses, record a
decision for anything else, and mark itself done, which archives it. The
user's own files and Docker volumes are named as never to delete. While the
task this window started is open and not done (`hub::quick_task_open`), the
button selects it instead of starting another; it is tracked by key, not by
name, and a lock makes two clicks start one. It is window-only: an agent
that sees the disk low cleans its own files, and the user decides when a
session should clean the whole disk.

When free space falls under a threshold, the sessions working at that moment
(`Hub::working_sessions`) each get one message, sent once the session waits
for input out of view, as a blocker update is. Idle sessions are left alone.
Crossings count only after the hub's first status poll, so a window that
starts with the disk already low tells the sessions found working then. A
level is told once; free space must climb 5 GB past the threshold before a
new fall counts again, and only then are undelivered messages dropped. A
message is written when it is sent, from the reading then (a recovery from
critical to low sends the low one; nothing is sent while the level reads
ok), stays queued until it is sent, and is dropped after two hours.

## CLI hand-off

`twapp work` and `twapp resume` build the same launch arguments the GUI uses
and send them as one JSON line to `hub.sock`. When nothing answers, they start
the GUI app with those arguments. A session that is already hosted is selected
rather than started twice. Only one GUI runs: it holds a lock on `run/hub.lock`,
and a GUI process that starts while another holds it forwards its arguments
over the socket and exits. When the CLI has to start the GUI, it waits for the
socket to answer and then sends the request over it.

A window that does not answer in time is an error, not a window without the
session: `twapp delete` then deletes nothing. After a request that changes
something, the error says that the window may still do it.

`hub.sock` requests, one JSON line each, answered with one JSON line. Each
client is served on its own thread, so a slow request (a wake that resumes a
long conversation) holds up no other:

| Request | Effect |
|---|---|
| `{"open_argv": [...]}` | Put the session in the rail, select it and raise the window. |
| `{"open_background": [...]}` | Put the session in the rail without selecting it or raising the window (`twapp work --background`). |
| `"running"` | Keys of the sessions with a live terminal. |
| `"snapshot"` | The rail as the window sees it, including state and summary (`twapp status`, and `--json` for the whole record). Pull requests come without their descriptions: no `info.body`. |
| `{"set_lane": {"key": "<dir>", "lane": "blocked"}}` | File a hosted session in a lane (`twapp lane`). |
| `{"close": "<dir>"}` | Stop a hosted session and remove it from the window (`twapp close`, `twapp delete`). |
| `{"suspend": {"key": "<dir>", "force": false}}` | Stop a hosted session's main terminal and keep the session, as Stop in Resources does; refused while it starts, works on a turn or waits on a prompt unless `force` (`twapp suspend`). `changed` says whether it was running. |
| `"wake_last_active"` | Wake the sessions the last restart stopped, failed ones again (`twapp wake --last-active`). `changed` is false when there is nothing to wake. |
| `{"wake": {"key": "<dir>", "select": false}}` | Start a session's main terminal, resuming its conversation as selecting it does; a session not in the window is put in it first, and one whose harness exited to its shell gets a new terminal. `select` switches to it and raises the window (`twapp wake`). `changed` says whether it started. |
| `{"set_effort": {"key": "<dir>", "name": "..."}}` | Put a hosted session in an effort; `null` takes it out (`twapp effort`). The sessions under it that share its effort follow. Taking it out is refused while its links give it an effort. |
| `{"join_effort": {"key": "<dir>", "name": "...", "alone": false}}` | The effort a just-started session is in, its starters' included (`effort` in the reply), naming it when there is none and a name is given (`twapp work`). `alone` leaves its links out (`--separate`). |
| `{"restore_remote_control": {"key": "<dir>", "dry_run": false, "named": false}}` | Type `/remote-control` in a session that lost Remote Control to a login change (Remote Control after a login change, below). It carries no text to type. `remote_control` in the reply is `entered`, `ready` (a dry run), `skipped` (nothing typed) or `stopped` (typed, not entered), with why. |
| `"changed"` | Session files changed on disk; the window redraws its list (`twapp rename`). |
| `"ping"` | Liveness check. |

A session opened with a command (new, forked or resumed from the CLI) starts
immediately, whether or not it is on screen. A session restored from the last
run starts when it is selected, or when a restart stopped its agent (Restore).

`twapp suspend` and `twapp wake` stop and start a session's agent while it
stays in the window, so its decisions, actions, blockers and notes stay under
For you and its blockers keep being checked. The window tells the session's
terminal (`hub:suspended`, `hub:woken`): on screen, a suspended terminal keeps
its text and Enter resumes it, and a woken one attaches at once; off screen it
is cleared, so showing it attaches to whatever runs. `twapp wake` then reads the
snapshot each second until a Claude session's harness listens on
`/tmp/cc-socks/<pid>.sock` and prints that address (`--timeout`, 120 seconds by
default; past it, exit 2 while the session keeps starting). Other harnesses
take no messages from other sessions, so it returns once they run. A wake
refused because the conversation is open in another terminal, or whose start
fails, leaves a session it had to add out of the window again.


### Remote Control after a login change

Signing in to another claude.ai account ends Claude Code's Remote Control in
every session on the machine. Nothing reconnects it, and a running session
offers no way to turn it on but typing `/remote-control` there. `twapp
remote-control restore` has the window type it. That opens the session to the
signed-in account, so it happens only where the user had it on and a login
change ended it.

**How it ended** (`status/remote_control.rs`; seen in Claude Code 2.1.353 to
2.1.358, not documented). `bridgeSessionId` in `~/.claude/sessions/<pid>.json`
is an id while connected, null once it has been on and is off in that process,
and missing when it was never on in it. Null follows both a login change and a
disconnect by the user, so the transcript's last record about Remote Control
decides:

| Record | Means | Restored |
|---|---|---|
| `system`/`informational`, "Remote Control disconnected — signed-in claude.ai account or organization changed…", or a local command's output "Login successful. Remote Control disconnected." | A login change | Yes |
| `system`/`local_command` output "Remote Control disconnected." | The user disconnected it from the panel `/remote-control` opens | No |
| `system`/`local_command`, `/remote-control` | Entered since, and it did not connect | No |
| A `system`/`informational` record starting "Remote Control disconnected", "… stopped" or "… was turned off" | Another reason, such as the organization's policy | No |
| `system`/`bridge_status`, "/remote-control is active…" | It was on, and nothing says how it went off | No |

A loss from before the agent's process started is restored only when the
session is named with `--dir`, and never in a fork, whose conversation starts
with a copy of the original's records.

**When it types** (`gui/remote_control.rs`). The turn must have ended, by the
window's state and by the status file read at that moment, with no dialog or
prompt open and nothing typed. The window's record of typing starts empty each
time it opens, so the terminal's screen decides: the window attaches to the
terminal as a second reader, replays its output into a `vt100` screen of the
terminal's size and reads the input box. A grey suggestion counts as empty.
Shell mode, a menu or a screen it does not recognize counts as not free. It
then pastes the fixed text, waits until the box shows that text alone, checks
the session again, and presses Enter. A key the user types in the window
meanwhile cancels the Enter (`Hub::enter_claimed`). If the box shows anything
else it leaves the text there and says so.

**What came of it** (`cli/remote_control.rs`). The command waits, 45 seconds
unless `--timeout` says otherwise, until the status file has an id and the
transcript a `bridge_status` record, then goes on to the next session. If a
dialog opens (Claude Code's one-time confirmation), the run stops: it is the
user's to answer, and the next session would open the same one. Links are
never printed or logged.

### Terminal recovery and provider settings

The daemon tracks terminal modes as bytes leave its replay ring. On a wrapped
attach it restores the modes at the first retained frame, then replays later
changes. Normal shells keep their own scrolling. This needs the updated daemon.
The saved transcript viewer reads the linked conversation on demand through
the migration dialogue reader and keeps no additional copy on disk.

Agent launches add process-local footer settings in `Hub::main_spawn_request`.
Claude's status command shares the settings argument with permission hooks.
Codex owns its status items. The window never infers percentages from terminal
output. Top-level `native_footer` and `codex_inline` both default to false.

For a new Codex thread the window checks the main PTY and its shell's Codex
descendant. It uses the writable rollout under the session store, validating
the ID, launch time and directory. A concurrent thread with the same directory
is insufficient. Without a unique match, check the Codex Session ID in
Session Config before restarting. Codex CLI support for `--no-daemon` is
needed for this process-local capture.
