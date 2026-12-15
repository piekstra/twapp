# twapp Development

## Usage Reference

This section is the reference for agents running inside twapp sessions.

twapp is one window hosting every session. Each session is a directory with a `.twapp-session.json`; its terminals run in `twapp ptyd`, so the window can quit or restart without stopping them.

**Commands an agent in a session uses:**
- `twapp note add|list|remove`: notes for the current session (the panel shows them).
- `twapp blocker add|list|show|note|update|check|approve|wait|seen|resolve|remove`: what the session waits on outside itself (a vendor ticket, an email, a review, a chat thread), with an optional check command whose output change the window flags. `approve` records the same approval as the window's "Run now and every hour" for one blocker's current check, or every open one's with `--all`. `wait` runs the check on a short interval and exits when the blocker is updated or resolved, so an agent running it in the background resumes when the answer arrives. An update no `wait` delivered within a minute the window pastes and submits into its session once the session is idle and not selected (`blockers.wake_sessions: false` in `config.yaml` turns this off). `skills/twapp/SKILL.md` tells agents how to use it; the window installs and refreshes it at start (`twapp install-skill` by hand), and every harness twapp launches gets `hub::SESSION_CONTEXT` (Claude `--append-system-prompt`, Codex `developer_instructions`).
- `twapp decision|action|followup add|list|answer|done|drop|remove|wait`: what the session needs from the user (a decision, an action only they can take) and work noticed outside its scope; the window lists them under For you, per session and across sessions, and pastes an answer given there into the session. `add --attach <file>` (decisions and actions, repeatable; pictures and videos only) adds files the user needs to see: twapp keeps a copy of each, the window shows them with the item, and Slack shows a PNG, JPEG or GIF on the card itself and puts a WebP or a video in the card's thread; `--no-attach` removes them. `wait <id> [--timeout <minutes>]`, run in the background, exits 0 with the answer or outcome once it is recorded (in the window, in Slack or by the agent), so a session that works on gets it at once; the window then does not send it again. It exits 1 on its timeout, when the item is removed, or when its session has ended (the window then sends the answer).
- `twapp approval run "<title>" --command "<command>" --changes "<what it changes>" [--expires <minutes>]`: asks the user, in the window and in Slack, to approve one exact command, waits, and runs it in the current directory once approved, exiting with its exit code (120 when denied, 121 when it expired or could not be asked; nothing ran). `approval list [--all]` shows requests; only the window and the route owner's click in Slack answer one. `permission-hook` (hidden) is the `PermissionRequest` hook Claude is launched with while a route has `permission_dialogs: true`.
- `twapp ticket link <ref>|refresh|create`: the session's ticket. `<ref>` is a Jira key, a bare number (prefixed with `defaults.jira_project`), or a GitHub issue (`owner/repo#N`, `#N`). The window also links the ticket the session's summaries find it working under, and never replaces one linked by hand.
- `twapp pr add|list|remove|marker`: the session's pull requests. The window finds the ones `gh pr create` opens in the session and lists other pull request URLs the conversation names as mentioned; `add` records one opened another way. `marker` prints the hidden line (`--trailer`, the commit trailer) that agents put in pull requests and commits they make; a fetched pull request whose body carries the session's marker counts as worked on.
- `twapp who <PR URL|ticket key|owner/repo>...`: the window's sessions that opened or mentioned a pull request, are or were under a ticket, or hold open pull requests in a repository, with each running Claude session's message address and the blockers subscribed to it.
- `twapp report "<what happened>" --on <PR URL|ticket key|owner/repo>...`: records a report on every other session's open blocker subscribed to it (`twapp blocker add --on`), marks them updated, keeps it for the overview's Board, and lists those sessions with their message addresses for the reporting agent to message. `blocker add|update --on` prints earlier reports on the same work, and `twapp who` shows the latest.
- `twapp watch sources|list|poll|show|log|approve|resume`: external items (a vendor case, a merge request elsewhere) read through sources, YAML files in `~/.config/twapp/sources.d/` that plugins install. `poll <source>:<id>` runs the source's command, compares the item's state with the last poll's and records what changed as an event. Every poll keeps to the source's policy (interval, backoff, concurrency, spacing, quiet hours); a source pauses after three failed polls in a row until `resume`. A blocker added with `--watch <source>:<id>` subscribes to the item: each change a poll finds is delivered to every open blocker watching it and carried in its update message. The window polls the watched topics of sources the user approved (`approve`, kept by file hash in `~/.config/twapp/approved-sources.json`) every minute within each source's policy. [docs/watch.md](docs/watch.md) is the design and the source format.
- `twapp relay list [--json]`: the chat channels in `config.yaml`'s `relays:` list that a relay session reads and posts in for every session (service, workspace, channel, `post_as`, instructions). The procedure is in `skills/twapp/SKILL.md`.
- `twapp slack route|status|resume`: decisions and approval requests posted to Slack and answered there, by the routes in `config.yaml`'s `slack_asks.routes`. `route [--json]` prints the session's route ("Slack: <workspace> #<channel>", or none) and its state, `status [--json]` every route with its state, whether its cards carry buttons, posts and last error, `resume [--route]` asks the window to start a stopped or failing route's calls again, and to send again uploads that did not confirm. The window posts and reads (`cli/slack.rs`, `gui/slack.rs`); [docs/architecture.md](docs/architecture.md) has the design.
- `twapp status [--json]`: the sessions open in the window by lane, their state, memory and summary, and each Slack route's sessions; `--json` also carries each session's memory and CPU (`resources`) and Slack route (`slack`).
- `twapp lane [priority|background|blocked|parked]`: show or set the session's lane (`--dir` for another session). Parked keeps sessions available outside the work queue without stopping terminals.
- `twapp effort [name|--clear]`: show or set the larger effort the session belongs to.
- `twapp rename <name>` or `twapp rename --suggested`, `twapp close`, `twapp delete [--everything] --yes`.
- `twapp suspend [--force]`: stop the session's agent (the main terminal, as Stop in Resources does) to free its memory, keeping it in the window with its asks and blockers. Refused while it starts, works on a turn or waits on a prompt, and for the session running the command, unless `--force`.
- `twapp wake [--background] [--timeout <s>]`: start a suspended, closed or archived session's agent in the window, resuming its conversation, then print its message address once a Claude session listens; past `--timeout` it exits 2 while the session keeps starting. It types nothing into the session.
- `twapp archive [--note <why>]`, `twapp unarchive`: close a session and keep a copy of its conversation in `.twapp-archive/`, restored on the next launch when the harness no longer has it. An archived session cannot be deleted.
- `twapp work <ticket|--name> [--background] [--quick] [--brief <text>] [--separate]`, `twapp resume`: start or open a session in the window. `--quick` makes a quick task, a session for one small piece of work that leaves the window once done; `--brief` is the agent's first message. Run from inside a session, the new one is listed under it in the window; `--separate` lists it on its own.
- `twapp ungroup`: list the session in its own lane instead of under the session that started it (it stays there: `group --backfill` skips it).
- `twapp group --under <dir>`: list the session under another, as if that session had started it. `twapp group --backfill [--yes]` finds, in Claude's transcripts, the `twapp work --name` call that started each session in the window that has no starter (sessions made before twapp recorded one), and lists what it found; `--yes` makes the changes. A name more than one session fits, and a session made since starters were recorded (so on its own by choice), are listed for `--under` instead.
- `twapp done --summary <text>|--undo`: mark a quick task done (refused while a blocker, decision or action is open); the window archives it once that turn ends, the user is not on it and no follow-up is open, and lists it under Done.
- `twapp journal [day|period]`: the work journal, one entry per work day across every session, and summaries of weeks, months and years (`--list`, `--path`, `--json`). Concise bullets are the default; `--paragraph` shows the paragraph overview.

Run `twapp <command> --help` for flags.

**Binary:** `~/.config/twapp/bin/twapp`, a symlink into `~/.config/twapp/twapp.app`.

**Config and state:**
- Session: `.twapp-session.json` (`quick_task` marks a quick task, with its done mark; `started_by` the session it is listed under, `ungrouped` set by `twapp ungroup`, Show on its own and `work --separate`, which `group --backfill` skips), `.twapp-notes-<name>.json`, `.twapp-ticket.json`, `.twapp-blockers.json`, `.twapp-asks.json` (decisions, actions, follow-ups), `.twapp-approvals.json` (approval requests, kept 30 days), `.twapp-yaks.json` (tangents seen by summaries), `.twapp-pulls.json` (pull requests found in the transcript and how far it was read), `.twapp-tickets.json` (tickets linked before the current one and tickets summaries named), `.twapp-archive/` (an archived session's kept transcripts and `archive.json`) in the session directory.
- Approved check commands: `~/.config/twapp/approved-checks.json`; every check the window runs is logged to `~/.local/state/twapp/blocker-checks.log`.
- Reports (`twapp report`): `~/.local/state/twapp/reports.jsonl`, one per line, oldest first.
- Decisions and approvals in Slack: `~/.local/state/twapp/slack/` (owner-only): `state.json` (each route's start and last error, each post, sends not yet confirmed; written by the window alone), `slack.log` (posts, answers, ignored replies and clicks, each route's buttons going on or off), `resume.json` (`twapp slack resume`'s request).
- Attached files: `~/.local/state/twapp/attachments/<session digest>/<item id>/` (owner-only), the copies `add --attach` makes, removed with the item or 30 days after it closes; the window prunes them at its start and daily.
- Watched items: `~/.local/state/twapp/watch/` (`topics.json`, `events.jsonl`, `polls.log`); sources in `~/.config/twapp/sources.d/`.
- Global: `~/.config/twapp/config.yaml`, `default-permissions.json`, `hub.json` (rail order, lanes, efforts, dismissed name suggestions, selection, last-viewed, quick tasks completed in the last 30 days).
- Sockets: `~/.config/twapp/run/hub.sock` (window), `ptyd.sock` (terminal host).
- Summaries cache: `~/.local/state/twapp/summaries/`.
- Status feeds: `~/.local/state/twapp/feeds/<digest of the session key>/` (owner-only), the agent tab's `STATUS_FEED_DIR`; removed when the session is closed, archived or deleted. The root is twapp's own: each window start removes every entry in it that no open session holds and nothing wrote for 24 hours.
- Journal: `~/.local/share/twapp/journal/` (`activity/` trail, `days/` and `periods/` entries as `.json` and `.md`).

**Harnesses:** `defaults.agent_providers` in `config.yaml` lists the harnesses offered for new sessions (Claude, Codex, Antigravity). Each session keeps its active harness and a separate conversation id per harness; switching stages a migration briefing when the target has no conversation yet. Default permissions are Claude-only.

**Fork and convert:** choose the target harness in the Fork dialog, or run `twapp resume --fork --provider codex` (or `claude`). The copy gets its own directory and native conversation; the original session and all its harness handles stay intact. A cross-harness handoff keeps the saved source transcript under `.twapp-migration/` in the destination, with every saved user/assistant text message in numbered dialogue parts. The receiving harness is instructed to read all parts before acting and report anything it could not read. Do not substitute a summary or a few recent prompts for that history. Tool evidence remains in the raw snapshot. Missing transcripts and unsupported history formats are explicit recovery gaps.

## Architecture

[docs/architecture.md](docs/architecture.md) is the design reference: processes, the ptyd and hub socket protocols, the status engine's signals, summaries, layout and restore.

- **Frontend** (`src/`): `hub/Hub.tsx` (window layout, keyboard, dialogs), `hub/terminals.ts` (one xterm per session tab; the single WebGL renderer moves to the visible terminal; a terminal suspended or woken from the CLI clears or reattaches; one whose output stops on a lost message attaches again), `hub/outputChannel.ts` (the receiving end of a terminal's output channel), `hub/useHub.ts` (session store fed by `hub:*` events, with each session's memory and CPU kept apart from the session list), `hub/layout.ts` (sidebar layouts, folded lanes and lanes hiding their stopped sessions, per viewer), `hub/railFilter.ts` (which rows the lists show and `⌘1` to `⌘9` count), `hub/SessionRail.tsx` (session list as a full rail or the sidebar's switcher), `hub/CompletedTasks.tsx` (the list's Done section of archived quick tasks, and the quick task mark), `hub/ThinBar.tsx` and `hub/StatusLine.tsx` (collapsed sidebar), `hub/ImageStrip.tsx` and `hub/ImageHover.tsx` (the images the agent showed in its latest turn, under the terminal, and the thumbnail on an image path), `hub/RunPill.tsx` and `hub/runs.ts` (the commands the agent runs, the programs in shell tabs that report over OSC 7501, and what programs report in status feeds: the status pill over the terminal, the details' Running section), `hub/feedWaits.ts` (what the programs an agent runs wait on the user for) and `hub/forYou.ts` (that and the recorded items: the one place For you is counted and summed up), `hub/pictures.ts` (a picture's file, or the transcript's copy of it), `hub/imageReads.ts` (the pace those images are read at), `hub/SessionPanel.tsx` (summary, one summary line per ticket, pull requests, asks, blockers, yaks and notes, session settings), `hub/SessionDetails.tsx` (the details dialog those lines open, one tab each), `hub/Overview.tsx` and `hub/overviewOrder.ts` (the overview's lanes and effort groups; dragging a card reorders it within its group), `hub/Board.tsx` and `hub/boardModel.ts` (the overview's Board: pull requests, tickets, subscriptions and reports across sessions), `hub/Resources.tsx` and `hub/resourcesModel.ts` (the overview's Resources: memory, CPU and disk per session, idle sessions to stop), `hub/OutsideAgents.tsx` (agent processes outside every session), `hub/CommandPalette.tsx`, `components/SessionLauncher.tsx` (the All sessions library: search, new session, import, settings), `components/FilePreview/`.
- **Window backend** (`src-tauri/src/gui/`): `hub.rs` (session registry, ptyd client, status polling, `hub.sock`, `hub_*` commands), `sessions.rs` (launch arguments, create, fork, rename, delete, import), `import.rs` (Codex and Antigravity conversations for the import view), `tickets.rs`, `notes.rs`, `pulls.rs` (transcript scan and `gh pr view` loop), `config.rs`, `files.rs`, `disk.rs` (disk a session takes, measured on request), `mod.rs` (app setup, single-instance forwarding).
- **Terminal host** (`src-tauri/src/ptyd/`): headless PTY daemon, framed protocol, client.
- **Status engine** (`src-tauri/src/status/`): per-session state from Claude status files and transcripts (`images.rs`: the images of the latest turn that showed any; `runs.rs`: the Bash calls and monitors the agent runs, with how each ended), Codex rollouts, OSC titles and notifications, OSC 7501 program status (`program.rs`: the harness's own reports, the answer to its query, and the runs of programs in shell tabs), status feeds (`feeds.rs`: the session's `STATUS_FEED_DIR`, read each poll, each run tied to the agent's command that started it), and the process tree; `outside.rs` finds the agent processes no session's terminal started.
- **Summarizer** (`src-tauri/src/summary/`): transcript condensing, headless harness runs, cache, triage.
- **Journal** (`src-tauri/src/journal/`): the activity trail, each day's facts, day and period digests, Markdown entries, `twapp journal`.
- **CLI** (`src-tauri/src/cli/`): subcommands; `quick.rs` (quick tasks: their directory, context, done mark, when the window archives one, and the completed list); `create_session_core()` in `mod.rs` is shared with the GUI; `hub_link.rs` hands sessions to the window.
- **Skills** (`skills/`): embedded in the binary and written by `cli::install_skill`, which lists each file by harness; a file it does not list is not installed. `skills/twapp` goes to Claude and Codex, `skills/twapp-switch-login` to Claude.

## Dev Process

### Verifying UI changes

Verify UI changes visually before committing. Run the Vite dev server (`npm run dev`, http://localhost:1420) and drive it with headless Playwright. `invoke()` needs a Tauri backend, so inject a mock `window.__TAURI_INTERNALS__` (an `invoke` returning fixture data for `hub_snapshot` and friends, plus `transformCallback`) with `page.addInitScript` to render realistic states. Mock `window.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener` too: the dev server mounts effects twice, and a listener that is never removed hears each `hub:*` event twice. `scripts/verify-*.mjs` are examples.

Check every panel or overview change in both themes (set `window.__THEME` in the mock and the page's `colorScheme`) and at sidebar widths 260, 340 and 480 (`sidebarWidth` in the `twapp-layout` localStorage entry), with mock data that fills the view: long names, every optional button present, several items per list. Screenshot each one and flag elements wider than their container.

To exercise the real backend, build the app (`npm run tauri build --bundles app`), open it with `open -g -n -a <bundle>` so it does not take focus, and open sessions with `{"open_background": [...]}` on `hub.sock`. `twapp status` shows what the window sees. Add `--env HOME=<temp dir>` (and run the bundle's `twapp` with the same `HOME`) to keep the build's socket, terminal host and sessions apart from the window in use; a small compiled program named `claude` first on that `PATH`, writing `~/.claude/sessions/<pid>.json` and `/tmp/cc-socks/<pid>.sock`, stands in for the harness without signing in.

### Building and installing

```bash
npm run tauri build
twapp install-gui src-tauri/target/release/bundle/macos/twapp.app
```

### Checks

```bash
npx tsc --noEmit
npm test
cd src-tauri && cargo test && cargo clippy --all-targets
```

### Build output

A worktree's build output stays after its pull request merges: `src-tauri/target` takes a few gigabytes once both the test and release builds have run, and grows as the twapp crate is rebuilt, since each rebuild leaves the object files of the code it compiled again. Remove a worktree once its pull request merges (`git worktree remove <dir>`). In a worktree still in use, `cargo clean -p twapp` in `src-tauri` drops twapp's own test build output, left-behind object files included, and keeps the dependencies built. `node scripts/clean-builds.mjs` lists the build output in every worktree of the repository, and `--apply` removes it from worktrees whose work is finished; its header says what it removes and what it keeps.

### Icon packaging

After regenerating icons, run `python3 scripts/order-icon.py`. Keep the largest
PNG representation first in `src-tauri/icons/icon.icns`: some consumers take the
first available image. Preserve all smaller representations for macOS.

### Versioning

CI derives the version from `version.txt` (major.minor) plus the run number, injects it into the build files without committing, builds, tags, and creates a GitHub release. Bump minor or major by editing `version.txt`.

## Key Patterns

- **Session identity**: the canonical session directory path is the key everywhere (`hub::session_key`). Commands take `directory`; nothing reads a per-process session.
- **Session names**: preserve spaces in display names. Sanitize filesystem directory and notes filenames separately; never write a directory slug back as the user-entered name.
- **Opening sessions**: every path (CLI, new session, fork, resume, palette) builds GUI launch arguments and calls `Hub::open_argv`. Arguments with a command start the PTY at once; restored sessions start when selected.
- **Terminal output**: ptyd output reaches the frontend through one Tauri channel per tab as raw bytes, received by `OutputChannel` (`hub/outputChannel.ts`), not `@tauri-apps/api`'s `Channel`: Tauri's waits forever on a lost message, and this one keeps the order but gives up after five seconds so the terminal attaches again and replays. A terminal that keeps losing messages backs off (`hub/reattachBackoff.ts`). It speaks Tauri's channel protocol, so check it (and `outputChannel.test.ts`) before changing the exact `tauri` (Cargo.toml) or `@tauri-apps/api` (package.json) pin. The backend also feeds the main tab's bytes to the status tracker. A terminal that attaches to a running PTY gets a replay, then a one-column resize so the harness redraws.
- **Status and summaries**: `Hub::poll_once` runs every two seconds. Transitions into `your_turn`, `needs_approval` or `errored` request a summary; the summarizer debounces and caches.
- **Ticket fetching**: `cli/ticket.rs` owns every jtk and gh call; GUI commands call it through `tickets::fetch_blocking`. jtk 1.3+ has no JSON output, so Jira fields come from `jtk issues get --fields ... --fulltext`, parsed by `parse_jtk_issue` (fixtures in `src-tauri/tests/fixtures/jtk/`).
- **CLI/GUI parity**: session operations (create, fork, ticket link, rename, lanes, close, delete) exist in both; change them together. Window-state operations go over `hub.sock` (`HubRequest`), file operations are shared functions.
- **Claude resume cwd**: preserve the configured `claude_cwd` on opens and restarts. Locate history by conversation ID across project folders without rewriting that cwd from transcript records. Cross-project ID resume requires Claude Code 2.1.223 or later.
- **Tauri commands**: `invoke<T>("command_name", { camelCaseArgs })` from the frontend, `#[tauri::command]` in Rust. Snake_case argument keys are silently dropped.
- **Search and identifier fields** (search boxes, paths, tickets, repos, permission rules) spread `PLAIN_INPUT` from `utils/plainInput.ts`, so macOS spelling correction and capitalization leave what was typed alone.
- **Design tokens**: `hub/hub.css` defines the surfaces, lines, text, accent and state colors for light and dark, and maps App.css's older variables onto them; session colors appear as swatches, not painted surfaces.
- **Color palette**: 9 named colors in `cli/theme.rs` and `hub/SessionPanel.tsx`; `getDarkModeAccentColor()` in `color.ts` derives dark-mode variants.
