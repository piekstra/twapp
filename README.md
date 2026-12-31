<p align="center">
  <img src="docs/images/twapp-logo.png" alt="twapp logo" width="300">
</p>

<h1 align="center">twapp</h1>

<p align="center">One window for all of your Claude, Codex and Antigravity sessions: what each one is doing, which ones need you, and a fast way to switch between them.</p>

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![GitHub release](https://img.shields.io/github/v/release/piekstra/twapp)](https://github.com/piekstra/twapp/releases/latest)
[![Build](https://img.shields.io/github/actions/workflow/status/piekstra/twapp/release.yml?branch=main)](https://github.com/piekstra/twapp/actions)
[![macOS](https://img.shields.io/badge/platform-macOS%20(Apple%20Silicon%20%7C%20Intel)-lightgrey)](#install)

![A session in twapp: the rail of sessions on the left, the terminal, and the session panel with its summary, ticket and notes](docs/images/twapp.png)

## What it does

You run several agent sessions at once. Each one is somewhere between working, waiting for an answer, and blocked on a permission prompt, and finding the one that needs you means cycling through windows. twapp puts every session in one window and keeps track of that for you.

- **Every session in one sidebar.** The sidebar lists every session with its state, how long it has been in that state, and a one-line summary, above the selected session's details. It sits on the right by default so the terminal starts at the window's left edge; it can move to the left, split into a session list on the left and details on the right, or collapse to a strip a few pixels wide with one colored tick per session.
- **Live state, no setup.** twapp reads the signals the harnesses already produce (Claude's session status files and transcripts, Codex's session logs, terminal titles and notifications) to tell working, needs approval, your turn, errored, and exited apart.
- **Summaries.** When a session finishes a turn or stops on a prompt, twapp asks your preferred harness, headless and with no tools, to summarize what the session did and what it needs from you. Sessions carry their own titles until a summary arrives.
- **Triage.** The overview has a Triage action that reads every running session and suggests which ones to look at first and why. It is advice for you; twapp never tells an agent what to do.
- **Fast switching.** `⌘1` to `⌘9`, `⌘J` for the next session that needs you, `⌘[` back to the one you were on, and `⌘K` for a palette that switches to, opens or starts anything.
- **Sessions survive the window.** Terminals live in a small background host, so quitting, updating or crashing the window leaves every agent running. The window reattaches when it opens. Restart Window, in the twapp menu and the `⌘K` palette, restarts it on purpose.
- **Per-session context.** Notes, a linked Jira ticket or GitHub issue (changeable at any time), session color, harness, and extra shell tabs.
- **Light on the machine.** One window, one web view and one GPU context, however many sessions are open. Only the terminal on screen renders.

![The overview: counts of sessions that need you, cards with each session's summary, and the Triage action](docs/images/overview.png)

## Install

> **Platform:** macOS (Apple Silicon and Intel).

### Prerequisites

At least one supported agent CLI:

- [Claude Code](https://docs.anthropic.com/en/docs/claude-code)
- [Codex CLI](https://github.com/openai/codex)
- Antigravity (`agy`)

### Step 1: Install the app

**Homebrew (recommended):**

```bash
brew install piekstra/tap/twapp
```

**Manual:**

```bash
ARCH=$(uname -m)
ASSET="twapp-macos-$([ "$ARCH" = "x86_64" ] && echo x86_64 || echo aarch64).tar.gz"
curl -fSL -o /tmp/$ASSET https://github.com/piekstra/twapp/releases/latest/download/$ASSET
cd /tmp && tar -xzf $ASSET
mkdir -p ~/.config/twapp/bin
cp -R /tmp/twapp.app ~/.config/twapp/twapp.app
ln -sf ~/.config/twapp/twapp.app/Contents/MacOS/twapp ~/.config/twapp/bin/twapp
```

Add `~/.config/twapp/bin` to your `PATH` in `~/.zshrc`:

```bash
export PATH="$HOME/.config/twapp/bin:$PATH"
```

### Step 2: Sign the app

twapp signs its bundle on every install and update. With an Apple Development certificate in the keychain (Xcode, Settings, Accounts, Manage Certificates), the signature carries your team id, so a permission or keychain grant given once holds through every later update. Without one, a local self-signed certificate (`twapp setup-cert`) is the next choice; macOS asks again for some grants after each update signed with it. `TWAPP_SIGN_IDENTITY` (a name or SHA-1 hash) picks another identity.

```bash
twapp setup-cert   # only without an Apple Development certificate
twapp install-gui ~/.config/twapp/twapp.app
```

For a Homebrew install, pass the cellar bundle instead:

```bash
twapp install-gui "$(brew --prefix)/Cellar/twapp/$(brew list --versions twapp | awk '{print $2}')/twapp.app"
```

### Step 3: Grant Full Disk Access

Agent CLIs run shell commands as subprocesses of twapp, and macOS attributes their file access to twapp. Without Full Disk Access every protected directory raises its own prompt.

1. **System Settings > Privacy & Security > Full Disk Access**
2. Click **+**, press **⌘⇧G**, type `~/.config/twapp/` and press Enter
3. Select **twapp.app** and click Open

### Step 4: Open it

```bash
twapp work --name "first session"
```

The window opens with the session selected. To launch twapp from Spotlight, create a small wrapper app, because Spotlight skips `~/.config` and symlinked bundles:

```bash
osacompile -o ~/Applications/twapp.app -e 'do shell script "open ~/.config/twapp/twapp.app"'
```

### Optional tools

| Tool | Used for |
|------|----------|
| [jtk](https://github.com/open-cli-collective/atlassian-cli) 1.3 or later | Jira ticket linking and creation |
| [gh](https://cli.github.com/) | GitHub issue linking |

## Using it

### Starting and opening sessions

```bash
twapp work ABC-1234               # new session for a Jira ticket, named after it
twapp work owner/repo#42          # new session for a GitHub issue
twapp work --name "research"      # new session without a ticket
twapp work ABC-1234 --background  # start it without switching to it
twapp work --quick --name "help Sam" --brief "Sam needs the payout migrations run: <thread link>"
                                  # a quick task: it archives itself once done
twapp resume                      # open the session in the current directory
twapp status                      # what every open session is doing
```

A session is a directory holding a `.twapp-session.json` file. `twapp work` creates the directory under your configured work directory and hands the session to the window, starting the window if it is not running. In the window, `⌘N` starts a new session and `⌘K` opens any session twapp knows about.

A quick task is a session for one small piece of work, started with `--quick` or the Quick task choice in the new session form. Its brief is the agent's first message. The agent renames the session once it understands the work and runs `twapp done --summary` when it is finished; the window then archives the session once you are not on it, and lists it with its summary under Done in the sidebar, where Reopen starts it again.

### States

| State | Meaning |
|-------|---------|
| Working | The harness is running a turn. |
| Needs approval | A permission prompt or other dialog is waiting for your answer. |
| Your turn | The turn finished and the harness is waiting for your next message. A filled dot means you have not looked at it since. |
| Error | The last turn ended with an API or harness error. |
| Shell | The harness exited and the tab is back at a shell prompt. |
| Not running | The session is in the rail but not started. It starts when you select it. |

The dock icon shows how many sessions need you and bounces once when a session starts waiting while twapp is in the background.

### Reading long replies

Press `⌘⇧F` in a Claude or Codex session, or choose **Search saved transcript** in `⌘K`. The viewer reads saved messages on demand. You can scroll, find text, copy a message and refresh while the terminal keeps running. It shows the most recent 2,000 messages within 4 MiB of text and flags omitted history. It skips tool records. It cannot recover unsent drafts or messages the provider never saved.

In Codex, Page Up on an empty prompt also scrolls a completed reply. In inline mode try Ctrl+T and Home. Escape returns to the prompt.

### Prompt footer

New Claude and Codex processes in the window request the selected model, weekly allowance left and context left. Claude uses a local command that reads the status data provided by Claude Code. A dash means unavailable or expired. Codex draws its own fields and can omit a missing limit or show full context before measuring it. Check `/status` for available window details. No account lookup is made by twapp.

To keep your own provider footer, set `native_footer: true` at the top level in `~/.config/twapp/config.yaml`. To use the terminal's scrollback for Codex, set `codex_inline: true` there. Each setting applies at the next agent launch, including resume and wake. Neither changes standalone CLI settings. A model specified with `twapp work --model` is reapplied on subsequent launches with that provider. Use a name of up to 256 bytes without control characters. The provider's model picker controls the current process.

### Keyboard

| Shortcut | Action |
|----------|--------|
| `⌘1` to `⌘9` | Select the session at that position among the rows showing |
| `⌘V` | Paste a clipboard image in the main Codex tab. If text is also available, the image takes precedence. |
| `⌘J` | Next session that needs you |
| `⌘⇧A` | Open the card with what waits on you |
| `⌘[` | Back to the session you were on before |
| `⌘K` | Switch to, open or start anything |
| `⌥⌘↑` / `⌥⌘↓` | Previous or next session |
| `⌘0` | Overview, or back to the session you were viewing |
| `⌘N` / `⌘⇧N` | New session / fork the current one |
| `⌘T` | New shell tab |
| `⌘⇧F` | Search saved Claude or Codex dialogue |
| `⌘W` | Close the transcript viewer if open, otherwise close the shell tab |
| `⌘⇧[` / `⌘⇧]` | Previous or next tab |
| `⌘\` | Collapse the sidebar to a thin bar, or expand it |
| `⌘⇧\` | In the split layout, collapse or expand the session list |
| `⌘,` | Settings |
| `⌘=` / `⌘-` / `⌘⇧0` | Zoom in, out, reset |

The session list has four lanes: **Priority** for current focus, **Background** for next work, **Blocked** for work waiting on another party, and **Parked** for sessions kept for later. Drag a row within a lane to reorder it or onto another lane to move it; right-click a row, or use the lane control under the session's name, to move it without dragging. Your order is kept between launches. A new session opened with a command starts in Priority; a restored or adopted one starts in Background. Parked starts folded and stays out of attention navigation, badges, window attention requests and triage. Parking keeps terminals running and preserves the conversation and files; move it back to another lane when you want to work on it.

A session that another session's agent started (a quick task, or any `twapp work` run from inside a session) is listed right under the session that started it, indented with a branch line, whatever its own lane, so the sessions of one effort show together. **Show on its own** in its right-click menu or the command palette, or `twapp ungroup`, lists it in its own lane; dragging it out of the group lists it where you drop it, in that lane. An agent starting work that is not part of its own passes `--separate`.

Blocked is for a session you are keeping open while you wait on someone else. It does not count toward the sessions that need you or the dock badge, except when its harness asks for a permission, and its row shows how long it has been blocked and when you last checked on it. Sending the session a message restarts the "checked" clock; the session stays blocked until you move it.

**Sessions** at the top of the sidebar opens the overview; clicking it again, `⌘0`, `Esc`, or **Back to** in the overview's header returns to the session you were viewing.

**Close** in the ⋯ menu of a session's panel (beside the settings button, with **Restart**, **Fork** and **History**) stops it and removes it from the window; the session stays on disk and opens again from All sessions or `⌘K`. **Delete instead...** in that dialog (or `Delete <session>` in `⌘K`) removes it entirely: it checks for uncommitted changes, unpushed commits, an open ticket and notes first, then stops the session and deletes its conversation, twapp's files and the directory's `.claude/` settings (**Remove Session**), or the whole directory (**Delete Everything**). Either way the session's tangents, decisions, actions, follow-ups and blockers are kept for the Yaks report and the journal, and the journal lists the session under **Wrapped up** on the day it was deleted.

Each lane folds from its header. A lane with stopped sessions (greyed, Not running) shows an eye at the end of its header that hides them in both session lists; while hidden, the eye shows how many, and the selected session and any that needs you stay listed. `⌥⌘↑` and `⌥⌘↓` skip hidden rows too. The list next to a session's details starts with only Priority open, the sessions you switch between most; the full list in the split layout and the overview start with everything but Blocked open. `⌘1` to `⌘9` count the rows that are showing, so hidden ones are skipped. The layout button in the list's header picks where the sidebar goes. A collapsed sidebar shows the full sidebar while you hover it, and a one-line status bar above the terminal carries the selected session's state, what it needs from you, and how many other sessions need you.

### Notes and tickets

The sidebar shows the selected session's details first (its effort and ticket above its name, its state, summary, and one line each for its pull requests, For you items, blockers and notes, a Yaks line while it is on a tangent, with a Ticket line while none is linked) and the session list below them; the layout menu can put the list on top instead. The session's state shows under its name. The summary starts collapsed to its heading in the session you are working in; click it to expand. Each line gives a count and a preview; click it to open the session's details dialog, with a tab for each, where the items are listed in full and acted on. `+` on the Notes line opens the dialog with a new note started.

- **Commands** an agent runs show while they run: a pill over the terminal's top-right corner names the one that matters most and how long it has run, and opens into every command running or just ended, with each command and, when available, its last output line or latest monitor event. Codex rollout entries show the command and recorded outcome. The details list what runs now in a Running section, folded to a count until you open it; while it is open in a shown sidebar and something runs, the pill steps aside, since the section shows the same (with nothing running, the pill still shows what just ended and the watcher eye). The details also list what ended in the last half hour, with each exit code, in an **Ended lately** line under it, and a session's row in the list counts the runs going now. A background command stopped from Claude Code's own UI counts as stopped once nothing writes its output. A command that only waits for something to happen (a monitor, `twapp decision wait`, a background command described as "Wait for…" or "Watch…", or a command that sleeps in a loop until a clock time, until that time comes) shows as a watcher: a small eye with a count instead of the pill, a **Watching** line of its own in the details, and a faint eye on the session's row. It is not counted as running, and shows up again only if it fails. Claude and Codex show commands when their saved records provide enough information. Codex may write a call only after it completes. Use `twapp progress` for explicit progress. A program in any session's shell tab that reports its state over OSC 7501 (such as `mup doctor`) shows the same way, with its progress and what it waits on. A program an agent runs that writes a [status feed](https://github.com/piekstra/status-feed) shows on the command that ran it: its stages, links, warnings and the command that would unblock it, with a Copy button; nothing is run or opened unless you click. A program that waits on you (a release at its approval gate) is also listed under For you, per session and across sessions, with why it waits and its command to copy or open typed into a shell tab; it leaves the list when the program moves on. Any other script can show how far it is too: `twapp progress "Backfill orders" -- ./backfill` reads it from what the script prints, and agents are told to run long work that way. The pill fills with it. While a running command says how far it is, the dock icon shows a progress bar, yellow when it waits on you; with several, it follows the one least far along.
- **Images** an agent shows (a design it drew, a screenshot it took) appear in a strip under the terminal once the turn shows them, GIFs animated. Click one to see it full size and step through the rest with `←` and `→`; one whose file has been deleted since shows the copy the agent saw. `✕` hides the strip until the agent shows another image. Resting the pointer on an image path in the terminal shows its thumbnail, and `⌘`-click opens any file path, including one under `~/`. The strip supports Claude and Codex sessions. In Codex it shows inline tool images and skips user attachments and remote URLs.
- **Notes** are Markdown and belong to the session. `↵` on a note types it into the terminal and removes it from the list.
- **Pull requests** are found in the session's conversation. One whose URL `gh pr create` printed in the session is listed as opened here, with its title, description, state (open, draft, merged, closed), checks and review; every other pull request URL the conversation names is listed under Mentioned. The window reads new transcript lines and fetches pull requests with `gh pr view` once a minute at most: an open one the session opened every ten minutes, a mentioned one every hour, a merged or closed one never again. **Refresh** fetches them all now, and **Hide** stops showing one. Clicking a pull request, here or as a link anywhere in the window (a note, a summary, the terminal, the Board), opens it in the window's review view instead of the browser, to see what it changes and where it stands without opening GitHub. Its overview shows what needs someone (failing checks, conflicts, requested changes, open threads), where the change is deployed (its own previews and, once merged, each environment in use with whether it has the change), the description, the pictures posted on it (screenshots and generated diagrams, full size on a click) and the latest comments. Its other tabs hold the conversation with review threads, the checks and the commits. Comments from automation (GitHub apps, and logins listed under `pull_view.automated_authors` in `config.yaml`, for reviewer bots that sign in as a user) fold into one line per run. Files and diffs are left to GitHub. It is read when opened, with **Refresh** to read it again and **Open on GitHub** for anything more, such as replying or merging. The search box above the list keeps the pull requests that hold every word typed in their number, title, branch, author, state, review state or description, from both groups. An agent adds one the session works on but did not open with `twapp pr add <url>`. Agents also end each pull request body with a hidden marker (`twapp pr marker`, an HTML comment with a random id for the session) and add it as a commit trailer, so a pull request a subagent or another machine opened is still listed as opened here, and `twapp who` can name the session that opened it.
- **Ticket links** (a Jira issue on the site jtk reads, or a GitHub issue) open in a ticket view inside the window, with the ticket's status, assignee, sprint and description, instead of the browser.
- **Tickets** accept a Jira key (`ABC-1234`), a bare number (prefixed with your configured Jira project), or a GitHub issue (`owner/repo#42` or `#42`). The linked ticket shows as its key and status above the session name, next to the effort; click it for the Ticket tab, or use the Ticket row while none is linked. Change or unlink it there, or with `twapp ticket link <ref>`. The Ticket tab also lists the session's earlier tickets: every one linked before the current one, by you, an agent or the window, and every one the summaries found the session working under without linking it, each with its title, status and **Link** to make it current again. A session's history starts from the journal's activity trail the first time the window sees it.

Agents in a session can use the same data from the CLI: `twapp note add`, `twapp ticket link`, `twapp pr add|list|remove`. `twapp who <PR URL|ticket key|owner/repo>` lists the other sessions that hold the same pull request, ticket or repository, so an agent can message them before it merges, releases or deploys. For a pull request or a ticket it includes closed sessions that worked on it. A session that waits on another session's work records a blocker on it (`twapp blocker add "<what>" --on <PR URL|ticket key|owner/repo>`); the agent doing that work runs `twapp report "<what happened>" --on ...` when it moves, which marks every such blocker updated in the window and lists the waiting sessions for the agent to message. Nothing polls GitHub or Jira for it. A blocker added on work that was already reported on prints those reports at once, and `twapp who` shows the latest ones.

The overview's **Resources** tab lists each session's memory, CPU and process count, heaviest first, refreshed every ten seconds and counting every terminal tab the session has open. Sessions whose agent is running while parked, or after three days without a turn or a visit, are flagged, and **Stop** closes that agent's terminal: the session stays in the window as Not running and resumes its conversation when you open it, and its other tabs keep running. Disk is measured only when you ask, one session at a time: the session directory plus its Claude scratch files.

Below the sessions, the tab lists the agent processes outside them: Claude, Codex and Antigravity processes that no session's terminal started, such as a harness's daemon and the background work it hosts, desktop-app conversations, and headless runs other tools start, each with what started it, how long it has run and what it uses with everything under it. Other applications are not listed. Background work a daemon hosts can belong to one of your sessions. A group is marked **Leftover** when it looks like what finished background work usually leaves behind: hosted by a daemon, or a background host whose parent is gone, nothing but agent processes under it, not busy, and at least half an hour old. Only leftovers can be stopped. A conversation, desktop-app session, headless run or daemon is never offered; a daemon-hosted task still waiting on a response can look like a leftover, and stopping it ends that task.

The overview's **Board** tab puts this in one place: the work some session waits on, with who waits, who holds it and the latest report; every report sessions made, newest first, with the sessions it reached; the open pull requests sessions opened, by repository, with state, checks and review; the tickets sessions are under, with their status and the pull requests that name them; and, folded, the merged and closed pull requests. Each session in it opens that session.

### Forking

Fork a session (`⌘⇧N`, or Fork in the panel) to start a new session that carries the current conversation's context. With a ticket, the fork gets the ticket's directory; without one, it gets a sibling directory next to the original. `twapp work <ticket> -s <session-id> --claude-cwd <dir>` forks from the CLI.

### Harnesses

Each session remembers its harness and keeps a separate conversation id for Claude, Codex and Antigravity. To identify the thread safely, twapp starts new Codex conversations and forks with `--no-daemon` and checks which rollout the terminal’s Codex process is writing. Use a Codex CLI with this flag (tested with 0.179.0). If twapp cannot link a Codex launch to one thread, enter the correct **Codex Session ID** in **Session Config** before restarting. An unlinked restart can start a fresh conversation. Change the harness in the session's settings and restart it: if the new harness already has a conversation for this session, twapp resumes it; otherwise it starts one with a briefing built from the previous harness's conversation, the ticket and the notes.

### Summaries and triage

Summaries run with the harness you choose, headless, with tools disabled and without saving a conversation. Configure them in `~/.config/twapp/config.yaml`:

```yaml
summaries:
  provider: auto    # auto | claude | codex | off
  model: haiku      # optional; defaults to a small, fast model for the provider
  daily_limit: 150  # optional; most summary and triage calls per day
```

`auto` uses your default harness if it is installed. `off` keeps the harness's own titles and last messages. Summaries are cached in `~/.local/state/twapp/summaries/` and are only regenerated when a transcript grows or a session's state changes. The session you are looking at is not summarized while you work in it; its summary is written when you switch away or leave the window.

Each summary also names the session's main effort (what it was opened for and what most of its work serves) and whether the current work is a tangent from it. The summarizer reads the session's opening prompt, a spread of the prompts since, and the harness's compaction recap along with the latest turn, so a detour in the last few messages is not mistaken for the whole session. The session panel shows the main effort and the current tangent, and while the session is on a tangent its **Yaks** line opens the list of every tangent seen (the details dialog's Yaks tab has the same list at any time): **shaving** (the current work), **shaved** (finished) or **set aside** (the work moved on and the summaries never saw it finish), with when it started and how many summaries caught the session on it. `twapp yaks` prints the same.

The overview's **Yaks** tab reads every session's log for the last week, month or quarter: the share of work that went to tangents, how many summaries found a session on one, how many tangents started and how they ended, a per-day chart of work on the main effort against tangents, the sessions ranked by their share, and the largest tangents. Work is measured by how much a session's transcript grew between summaries, the closest stand-in for tokens and time the harness offers per task. `twapp yaks --all --days 30` prints the totals.

Click a session's name at the top of its panel to rename it in place (Enter saves, Escape cancels). The panel is lightly tinted with the session's color, which you pick in Session settings. When a session's name no longer describes its main effort, the summary also suggests a new one for the main effort, never for a tangent, and never a narrower name for work a broad name still covers. The session panel shows it with **Rename** and **Dismiss**; a dismissed suggestion is not offered again. The suggestion comes from the same call as the summary, so it costs nothing extra.

These calls use your harness account. The overview shows what they used over the last week: calls, tokens, the approximate API-rate cost, and their share of the tokens your own Claude sessions used in the same days (input, cache writes and output on both sides; cache reads are left out). `summaries.daily_limit` (default 150) caps the calls per day; past it, summaries fall back to the harness's titles until midnight. Every call is recorded in `~/.local/state/twapp/usage.jsonl`.

### Efforts: sessions that serve the same larger goal

Within each lane, the overview groups sessions by effort: an effort with two or more sessions in the lane gets its own heading, and the other sessions show their effort on their card. Lanes fold from their headers (Blocked starts folded). A session's effort is, in order: one you set with `twapp effort <name>`, or by clicking the effort shown above the session's name in its panel (clear the text to remove one set for it; one it takes from linked sessions can only be renamed), or an agent named when it started another session for the same goal (`twapp work --effort`, which joins the effort already set or found for the starter, if any, and otherwise replaces a group made only by a shared epic or ticket); one **Find related sessions** found; or a group its links make, when two sessions share an epic or a ticket, or one was forked from or started by the other. **Find related sessions** makes one small-model call over every session's name, ticket and main effort, and never changes an effort you set or an agent named; it is counted with the other smart features. List rows and cards show each session's effort.

### Waiting on: blockers outside the session

A session often stops on someone else: a vendor's support case, an email, another team's review. The session's agent records each one with `twapp blocker add`, naming who it waits on and, optionally, a command that prints the blocker's current state (a CLI that reads the ticket, say). The overview's **Waiting on** line counts every open blocker across sessions, by who they wait on, and shows the updated ones; open it for the full list. **Check all** runs every check at once; checks not approved yet are listed first, to run once, to approve and run every hour, or to skip. The session panel counts its own on its **Waiting on** line, which opens them in full.

Each blocker keeps notes and a history: the agent adds notes with `twapp blocker note` (what it sent, what the other side asked, what to do once it moves), and the window records when a check's output changed, when it was seen and when it was resolved. Clicking a blocker opens its details, with its reference, check, last output, the notes and history, and a box for your own notes.

For a blocker with a check command, the window runs the command hourly, one at a time, and marks the blocker **Updated** when its output changes. An updated blocker brings its session to your attention even in the Blocked lane, until you open the session; the blocker keeps its **Updated** badge until **Mark seen**, which makes the new output the baseline. The first time you press **Run check** for a command, the window shows the command and asks: **Run once**, or **Run now and every hour**, which allows that exact command from then on. The approval covers that command in that session's directory, since the command runs there and the same text can do something else elsewhere, and a command changed in the file after it was shown is refused. It asks because any agent or repository can write a blocker file; approved commands are kept in `~/.config/twapp/approved-checks.json` and every run is logged. `twapp blocker approve <id>` (or `--all`) approves a check from the terminal; you can tell the session's agent to "approve it" and it runs that command. Checking costs no model calls.

Every session twapp starts knows it runs in twapp: Claude gets a short appended system prompt and Codex the same text as developer instructions, pointing the agent at `twapp blocker`, `twapp note` and the twapp skill. The window installs that skill for Claude and Codex when it starts, and refreshes it when a new version changes it (`twapp install-skill` does the same by hand). For Claude it also installs `twapp-switch-login`: after you sign in to another Claude account, ask any session to move the others over, and it finds the ones that stopped on a usage limit and restarts their work, and turns Remote Control back on where the login change ended it. The skill teaches when to record blockers and how to write a check command whose output changes only when the blocker does.

### Forking into another harness

In the session's **Fork** dialog, choose a different harness and press **Fork and convert**. The copy starts a fresh conversation in its own directory; the original session and its saved conversations stay available. From the CLI, use `twapp resume --fork --provider codex` or `--provider claude`.

The handoff saves the complete source transcript locally and tells the new harness to read all saved user/assistant dialogue before continuing, including earlier corrections and decisions. Tool calls and results remain available in the raw snapshot. It needs no request to the original harness, so you can make the copy when that harness is out of usage. Missing history is reported explicitly; very large histories may still exceed the receiving model's context, and Antigravity source history currently has no reader.

### Sessions whose conversation is gone

Claude removes conversations after its cleanup period (`cleanupPeriodDays`), and a session that never got a message has no conversation yet. All sessions lists those under **No conversation**, folded, and **Forget all...** removes twapp's files from their directories (and a directory that holds nothing else), leaving code and project settings. Opening one starts a new conversation in its directory. A session whose conversation ran in a different directory than the one it records resumes from where the transcript is.

### Importing sessions

Open **All sessions** in the overview and use the import button to adopt conversations started outside twapp, from every harness you have configured: Claude conversations in `~/.claude/projects`, Codex threads in `~/.codex/sessions`, and the latest Antigravity conversation of each workspace. Each imported conversation gets its own session directory under your work directory, and opening it resumes the conversation in the directory it was started in.

## Configuration

`~/.config/twapp/config.yaml`:

```yaml
theme: system            # light | dark | system
session_color: random    # random | a hex color such as "#ffe0e0"
copy_on_select: true     # a mouse selection in a terminal goes to the clipboard on release
defaults:
  work_directory: ~/projects
  jira_project: ABC
  jira_issue_type: Task  # optional; issue type for twapp ticket create
  jira_base_url: https://example.atlassian.net   # optional; defaults to jtk's site
  github_repo: owner/repo
  agent_providers:       # harnesses offered for new sessions
    - claude
    - codex
summaries:
  provider: auto
relays:                  # optional; chat channels shared with other people's agents
  - name: agents
    service: slack       # default slack
    workspace: T0123ABCD # the Slack team id or domain the channel belongs to
    channel: C0456EFGH
    post_as: my-bot      # optional; the identity the relay posts as
    instructions: read and post with slck --profile work --as-bot   # optional; how to reach it with your tools
restart:
  wake_sessions: auto    # auto | ask | off; sessions whose agent a restart of the Mac stopped
  min_free_memory: 25    # percent of memory that must be available before the next one is woken
  min_free_disk: 40      # GB of disk that must be free before the next one is woken
  wake_pause: 30         # seconds between one session's start and the next
  max_load: 16           # the one-minute load average must be under this; default twice the CPUs
disk:
  warn_below: 80         # GB free under which the window warns, and tells the sessions at work
slack_asks:              # optional; decisions and approval requests posted to Slack and answered there
  when: away             # always (default) | away; away posts only while you are not at the Mac; a route can set its own
  away_after: 5          # minutes without keyboard or mouse after which you count as away; a route can set its own
  permission_dialogs: false   # also ask there about Claude Code's permission dialogs; a route can set its own
  follow_ups: separate   # separate (default): every item is a post of its own | approvals: an approval asked within an hour of the session's answered approval goes in that card's thread | all: any item does; a route can set its own
  remind:                # a reply in an item's thread, mentioning you, while it stays open; on by default; `remind: false` turns it off; a route can set its own
    after: 3             # hours after the post
    every: 24            # hours between reminders
    times: 3             # reminders at most
    quiet: 22:00-08:00   # local times with none; `quiet: false` for none
  routes:                # the first route that matches a session wins
    - name: studio
      workspace: Studio  # shown to sessions; the slck profile picks the workspace
      profile: studio    # slck profile whose bot token posts and reads
      channel: C0123ABCD
      channel_name: decisions
      owner: U0456EFGH   # your Slack user id in that workspace: only your replies and clicks count, and those of people a decision asks (see Asking a teammate)
      people:            # teammates a decision may ask with --ask; their reply or click answers what asks them
        Dana: U0DANA0001
        Sam: { slack: U0SAM00001, github: sam-gh }   # with a GitHub login, --ask codeowners: and environment: can find them
      repos: [owner/app, tool-cli]   # patterns; * matches anything
      efforts: ["Studio*"]
      directories: ["~/projects/studio*"]
      names: ["*studio*"]
      requests:          # optional; a channel where you write requests for the sessions (see Requests)
        channel: C0REQ0001
        channel_name: work-requests
        model: sonnet    # the model that picks the session; sonnet by default for Claude, the summaries' model for Codex
    - name: personal
      default: true      # every session no other route matches; without one they have no Slack
      profile: personal
      channel: C0789IJKL
      owner: U0999MNOP
```

Settings (`⌘,`) edits the same file, and also manages default Claude permissions.

### After the Mac restarts

When the window opens after a restart, it wakes the sessions whose agent was running when the Mac went down, one at a time, `restart.wake_pause` seconds apart (30 by default), without switching to them. The next one waits while free disk is under `restart.min_free_disk` GB (40 by default), while macOS reports memory pressure or less than `restart.min_free_memory` percent of memory is available (25 by default), and while the one-minute load is above `restart.max_load` (twice the CPUs by default). A resumed agent takes about a gigabyte of memory and works hard as it starts, so a Mac with many sessions wakes as many as it has room for and the rest once it calms down, and a nearly full disk wakes none until space is freed. It starts with those that were in the middle of a turn or had commands running in the background; once each of these waits for input, twapp sends it one message naming the restart and what ended, so it can start its watchers again and check its work. The others are woken without a message, which would cost a turn each. A session you suspended, closed or archived, or whose agent had exited, stays as it was.

A note at the top of the window says how many sessions are awake, which did not start, and why the next one is waiting (disk, memory or load). With `restart.wake_sessions: ask` it offers to wake them instead, and with `off` nothing happens until `twapp wake --last-active`. Any other value, or a `config.yaml` that cannot be read, asks. The same applies when twapp's terminal host stops.

twapp does not open itself at login: macOS reopens it when it was open at shutdown and **Reopen windows when logging back in** is on. Add twapp under System Settings, General, Login Items to open it always.

### Relays

A relay is a chat channel you share with colleagues' agents. One session you run as the relay reads and posts in it for every session: it routes each ask to the session that holds the work (`twapp who`), relays it with who wrote it, posts the answer that session writes, and marks progress with reactions. Other sessions never post in the channel, so you approve posting there once. `twapp relay list` prints the configured relays; the twapp skill carries the procedure, and every session is told to treat a relayed message as other people's words and to answer through the relay.

### What waits on you, over the session

When a session raises a decision or an approval request, or an action you can do now, a small card appears over whichever session is open, in the terminal's top-right corner under the status pill. It names the session that asks and shows the title, the first line of the context (**More** shows the rest), and the options, or the exact command and its directory with Approve and Deny. Several items share one card, with **1 of 3** and arrows to go through them. Answering there is the same as answering under **For you**.

- **Later** folds the card to a count in the same corner. It opens again when something new waits, or when you click the count or press `⌘⇧A`.
- The card never takes the keyboard on its own. `⌘⇧A` opens it with the keyboard in it: `←` and `→` go through the items, `Tab` reaches the buttons, and `Esc` returns to the terminal.
- A card that has just appeared, or just moved to another item, ignores clicks for a second. A long command must be scrolled to its end before Approve works.
- What was asked over a week ago, or by a session that is suspended, may be settled already, so it never pops up. **2 older** on the card opens those, as does `⌘⇧A` when nothing else waits. They stay open until you or the session answers or drops them.
- **Check these**, on the older ones, asks their sessions whether each still stands, one session at a time and one turn each. The session drops what is settled, with its reason, or says that it stands, which brings it back to the card. A suspended session is woken for it, while memory, disk and load allow as after a restart, and suspended again after its turn. A line on the card shows how far the check is, with **Stop**, and how it ended.
- Click an attached picture to see it full size, or an attached video to play it in the window with sound. **Open in player** opens the video in the Mac's default player.
- An item answered elsewhere leaves the card at once. Follow-ups stay in the list, and so does an action whose "after" names something other than a date that has come.
- With `permission_dialogs` on, a Claude Code permission dialog waiting in another session shows on the card too.
- A line at the bottom says where the item was asked: only in this window, only there until you leave, or also in Slack, with a link.

### Decisions and approvals in Slack

**While you are at the Mac.** With `when: away` under `slack_asks`, an item you are there to see is not posted: the window's card shows it. You count as away when the keyboard and mouse have been idle for `away_after` minutes (5 by default), when the screen is locked or asleep, or when the last thing you did was write to a Claude session through Remote Control. Items still open when you leave are then posted, within about 20 seconds; items already in Slack stay there, show in the window as well, and their cards are marked answered wherever you answer. When twapp cannot tell where you are, it posts. twapp reads these from macOS without asking for a permission. `~/.local/state/twapp/slack/slack.log` records each time you left or came back, and by which sign. Without `when`, or with any other value, everything is posted at once. The setting is about you being at the Mac, not about twapp being in front: while you work in another app, a new item waits in the window.

**Reminders.** A decision or approval request still open in Slack 3 hours after it was posted gets a reply in its own thread that mentions you (and the teammates it asks), so Slack notifies you even if you do not follow the thread: "Still waiting on this one: <title>". Further reminders come at most once a day, never between 22:00 and 08:00 local time, and at most 3 times; they stop once the item is answered, done or dropped, none comes for an item posted more than 7 days ago, and with `when: away` none comes while you are at the Mac. `remind:` under `slack_asks` or a route changes this, and `remind: false` turns it off. A session can post one at once with `twapp decision bump <id>`, which counts toward no limit and moves the next reminder a day on. `slack.log` records each.

**Requests.** A route's `requests:` channel takes requests you write in Slack instead of typing them into a session. Post one at the top level of the channel, in your own words. The window reads the channel every 20 seconds (only your posts; anyone else's are left and logged) and marks your post :eyes:. One model call then picks where it goes among the sessions open in the window whose Slack route is that route:

- a session whose work it belongs to: it gets the post as a message from you once its turn ends (a stopped session is woken), and the thread says "This goes to *<session>*: <why>";
- no session: a new one starts in the background with the post as its brief, pinned to the route so its decisions come back to that workspace, and the thread says "Started a new session for this: *<name>*";
- unsure: the thread lists the likely sessions and a new one by number; reply with a number, `new`, `skip`, or a session's name.

:white_check_mark: replaces :eyes: once the session has it. Your later replies in the thread go to the same session for 48 hours, each marked the same way. `twapp slack requests` lists each channel and where its requests went. The bot needs `channels:history`, `chat:write` and `reactions:write` in that workspace, and slck 4.0.109 or later.

With `slack_asks` routes set, the window posts each decision and approval request a session raises (all of them, or with `when: away` those open while you are away) to the channel of that session's route, so you can answer away from the window. A route matches sessions by effort, repository (`owner/repo`, or `repo` alone for the name), directory or name, and the first match wins, so put narrower routes first; the `default: true` route takes the rest, and a session no route matches stays out of Slack. `twapp slack route` also names the other routes a session matches. `twapp slack route --pin <name>` pins a session to a route ahead of every pattern (a session a requests channel starts is pinned to its route), and `--unpin` takes the pin off. A session that works for several brands can send one item elsewhere: `twapp decision add ... --route <name>` and `twapp approval run ... --route <name>` post it to that route, where only that route's owner answers it, and the window says where it went (`--no-route` sends it back to the session's route). An item naming a route config.yaml no longer has is not posted anywhere, and the window says so. The panel shows a **Slack: Workspace #channel** line only while the session's route is failing or stopped, with the state and a `+N` badge when the session matches other routes too; a working route, or a session no route matches, shows no line. `twapp slack route` prints the route for the session it runs in, and `twapp status` lists the sessions on each route.

Reply in the message's thread to answer a decision (a number picks that option; replies you write within 90 seconds of each other are one answer, recorded once you pause for 90 seconds, so a thought written in two or three messages arrives whole). A reply of yours that opens with a mention (`@Name ...`) asks that person and is no answer, on a decision or an approval request, so you can pull a teammate into the thread and answer once they reply. Cards can also carry buttons: one per option of a decision, or Approve and Deny, and the first answer counts. Actions are things only you can do at your Mac, so they stay in the window. They need slck 3.2.94 or later, a Slack app with interactivity and Socket Mode on (no request URL), an app-level token with `connections:write` stored as the profile's `app_token` (`slck --profile <profile> set-credential --key app_token --stdin`), and `slck --profile <profile> watch listen` running for the route's profile, as a login service. Without them the cards carry no buttons, and a decision is answered in its thread and an approval in the window. Only a reply or a click from the route's `owner`, or from someone the decision asks (below), on the message twapp posted on that route, counts; anyone else's is logged and left. twapp records the answer with its source (`slack:<user id> <permalink>`), shows it on the card (within a second or two of a click; a reply also gets a line in the thread), and submits it into the session once its agent waits for input, or hands it to the session's `twapp decision wait` at once (a click at once; replies once you have paused for 90 seconds, so all of them go together). Each item is posted as a card: its title, the session, its effort and when it was raised, then its facts (`--fact "Label=value"`) as a two-column table, the context (Markdown headings and `**bold**` in bold, `-` items as bullets, a Markdown table as aligned columns), the session's recommendation and why (`--recommend`, `--why`, its option starred and its button the primary one), the options and how to answer. The window's card shows the facts and the recommendation the same way. Pictures attached with `--attach` (PNG, JPEG, GIF) show on the card itself, and a GIF animates there; a WebP or a video goes into the card's thread as its own reply. Pictures on the card need slck 3.2.95 or later; an older slck puts them in the thread. Either needs the bot's `files:write` scope; without it the card is posted all the same, says the files are not uploaded, and `twapp slack status` shows why. One file is uploaded per pass. An upload into the thread that may or may not have finished (it hung, or the window quit during it) is not sent again until `twapp slack resume`. When the item is answered, done or dropped, in Slack, the window or the session, the card is edited in place to show the answer, who gave it and where.

**Asking a teammate.** A session can ask a decision of someone else in the route's workspace: whether it may take their merged change to production in its release, whether to keep or revert their edit, a design choice in their area. `twapp decision add "<question>" --ask <name>` (repeatable) takes a name, or a user id, from the `people:` of the session's route, and refuses anyone the route does not list, the route's owner (who answers everything already), a session without a route, and actions, approvals and follow-ups: only you do or approve those. The window checks whom an item asks against `people:` each time, so a name taken off the list stops counting. The decision is posted at once, also with `when: away`, since it is for someone else; its card mentions the people asked instead of you and says that their reply or click answers it. A reply or click from someone asked, or from you, answers it; anyone else's is logged and left. The session is told whose answer it is, with their name and user id, that it answers only that question, and that it is not your go-ahead for anything else; the source stays `slack:<user id> <permalink>`. Their later replies in the thread reach the session as notes, named as theirs. Instead of a name, `--ask codeowners:<pull request URL>` asks the code owners of the files the pull request changes (from the CODEOWNERS file on its base branch) and the reviewers already requested on it, and `--ask environment:<owner/repo>:<environment>` asks that environment's required reviewers. Teams expand to their members, and each GitHub login is matched to a person by the `github:` login of their `people:` entry. The pull request's author and you (the login `gh` is signed in as) are left out; logins nobody is listed for, and teams whose members your `gh` login cannot read, are named in the command's output and not asked; and when nobody is left, the command refuses. In the window the decision is listed under **Waiting on teammates** rather than as one for you, and the card over the session does not pop up for it; you can still answer or drop it there.

**Approval on GitHub.** When what a teammate must give is their own approval on GitHub, add `--on-github <URL>` to a decision asked with `--ask`: a pull request URL asks for an approving review at the commit the pull request has now, and a workflow run URL asks them to approve the deployments it waits on. They need no twapp. The card says where to approve, they approve on GitHub under their own login, and the window records the decision once GitHub shows that approval, a change request or a rejection by one of the people asked, matched by the `github:` login of their `people:` entry. It reads GitHub on the same schedule as the card's thread. An approval of an older commit does not count, and nothing is ever run under anyone else's login. A reply in the thread still answers it as any asked decision. `--on-github` refuses when nobody asked has a GitHub login listed, and names those who can answer only in Slack.

You can keep writing in the thread after an item is answered, for example to say why you pressed No. For 48 hours twapp reads your later replies (every two minutes in the first hour, then every ten), says in the thread that it picked them up, and passes them to the session as a note on that item. Every new item is a post of its own in the channel. With `follow_ups: approvals`, a session's approval request made within an hour of its approval card's answer, even while the approved command still runs, goes into that card's thread instead, and with `follow_ups: all` any item does; replies after it are then about the new item. The item stays as answered: a later reply changes no answer and approves nothing. When the session is not running, the thread says so, the reply is kept with the item (`twapp decision list --all`), and it is sent if the session is opened again within 30 days. A file without text is only announced to the session, with a link.

**Codex sessions.** Codex does not start a turn when a background command ends, so twapp sends your answer, how an approved command ended, or a blocker's update to the session's thread itself (`codex queue`) once its turn has ended, whether you answered in the window or in Slack. If Codex has not started on it within three minutes, the window says so, with **Send again**.

**Approval requests.** When a session needs your OK to run a command (push a tag, publish, merge, install), it asks with `twapp approval run`. The card shows the exact command, what it changes and the directory it runs in; for a long command it shows the first lines and links to the whole of it in the card's thread. Approve, and that command runs in the session, once, and the card then says how it ended. Deny, or reply in the thread with what to change (a reply that opens with `@Name` asks that person instead), and nothing runs; a reply never approves. A request ends after four hours, or when the session that asked stops. A command that seems to hold a password, token or key, has characters that do not show, or is too long even for the thread (about 11,000 characters) is only announced in Slack and is approved in the window. Anyone in the channel can read the cards, so keep the channel private. This is how an agent asks you, not a sandbox: a program running as you can still run a command without asking.

**Permission dialogs.** With `permission_dialogs: true`, a Claude Code permission dialog that waits more than about 20 seconds in a session is asked in Slack as well. The dialog stays in the session, and the first answer counts. It covers Bash commands, web fetches and searches, messages to agents and sessions, starting and stopping agents, workflows, skills, monitors, schedules and worktrees; the card shows the call's whole input. File edits stay in the session, since asking would post the file's contents, and so do connector (MCP) tools, since one can spend money, and questions Claude asks you. `twapp slack status` shows whether it is on for each route; only `true` turns it on. With `when: away` it is asked there only while you are away. twapp adds a `PermissionRequest` hook to the sessions it launches and leaves your Claude settings alone, so a running session takes it up when it is next started.

Every call goes through `slck --profile <profile>` (3.2.93 or later; 3.2.94 for buttons; 3.2.95 for pictures on the card), so tokens stay in slck's keychain entries. Only items raised after a route first appears are posted. A failing route is retried on a growing wait, up to 30 minutes, and shows as **failing** in the panel. A route stops, shown as **stopped**, until `twapp slack resume` or a change to the route, when:
- a call hangs, since it may be waiting on a keychain prompt (the route starts again by itself once another route on the same profile works, until six calls in a row have hung, about half an hour);
- a send may have posted without confirming it;
- a credential, channel or permission error comes three times in a row.

The window shows a note with **Try again** while a route is stopped. Other routes carry on. `twapp slack status [--json]` shows each route, its state, whether its cards carry buttons (and why not), its `follow_ups:` setting (and a value it ignored), its posts and its last error.

### Files

| File | Location | Purpose |
|------|----------|---------|
| `.twapp-session.json` | Session directory | Session metadata, harness conversation ids, fork ancestry |
| `.twapp-notes-{name}.json` | Session directory | Session notes |
| `.twapp-ticket.json` | Session directory | Linked ticket |
| `config.yaml` | `~/.config/twapp/` | Global configuration |
| `default-permissions.json` | `~/.config/twapp/` | Default Claude permissions |
| `hub.json` | `~/.config/twapp/` | Rail order, lanes, selection, last-viewed times |
| `run/hub.sock`, `run/ptyd.sock` | `~/.config/twapp/` | Sockets for the window and the terminal host |
| `summaries/` | `~/.local/state/twapp/` | Cached summaries |
| `twapp.log` | `~/Library/Logs/com.piekstra.twapp/` | The window's log: its connection to the terminal host, input that could not be delivered, terminals that attached again, page errors |
| `ptyd.log` | `~/.local/state/twapp/` | The terminal host's log: terminals started and exited, clients that fell behind |

## CLI reference

A command about a session acts on `--dir`, else on the session whose terminal runs it (`TWAPP_SESSION_KEY`, so an agent that moved into a worktree still reaches its own session), else on the session in the current directory. `close`, `suspend`, `wake`, `archive`, `unarchive` and `delete` act only on `--dir` or the current directory, and `resume` only on the current directory.

| Command | Description |
|---------|-------------|
| `twapp` | Open the window |
| `twapp work <ticket\|--name>` | Start a new session (`--provider`, `--model`, `--background`, `-s` to fork, `--quick` for a quick task, `--brief` for the agent's first message, `--effort` to name the larger effort it shares with the session that started it, or its own with `--separate` or outside a session, `--separate` so it is not listed under it) |
| `twapp done --summary <text>`, `twapp done --undo` | Mark a quick task done, so the window archives it once its turn ends; or clear the mark |
| `twapp resume [--fork]` | Open or fork the session in the current directory |
| `twapp disk [--need <GB>] [--json]` | Show free disk space, the thresholds the window warns at (`disk.warn_below`) and holds waking at (`restart.min_free_disk`), and the last pass of the disk guard if one is installed. Exit 1 when free space is under the warning threshold, or writing `--need` GB would take it there |
| `twapp status [--json]` | Show the open sessions by lane, their state, memory, blocked time and name suggestions |
| `twapp progress "<what it does>" [--match <regex>] [--total <n>] -- <command>` | Run a command and show how far it is in the window, read from the lines it prints (`8,500 of 22,303`, `[3/12]`, `42%`) or with `--match`. Its output and exit code pass through, and a signal to stop reaches it |
| `twapp sessions` | List every session on disk |
| `twapp rename <name>`, `twapp rename --suggested` | Rename the session, or take the window's suggestion |
| `twapp lane [priority\|background\|blocked\|parked]` | Show or set the session's lane |
| `twapp suspend [--force]` | Stop the session's agent to free its memory; it stays in the window with its asks and blockers |
| `twapp wake --last-active [--dry-run] [--json]` | Wake every session whose agent the last restart of the Mac stopped, or list them and how far waking them is |
| `twapp remote-control list [--json]` | Show which running Claude sessions have Remote Control on, or lost it and how |
| `twapp remote-control restore [--dir <dir>...] [--dry-run] [--timeout <s>] [--json]` | Turn Remote Control back on in the idle sessions that lost it when you signed in to another Claude account |
| `twapp wake [--background]` | Start a suspended, closed or archived session's agent in the window, resuming its conversation, and print its message address |
| `twapp close` | Stop the session and remove it from the window; its files stay |
| `twapp blocker add\|list\|show\|note\|update\|check\|seen\|resolve\|remove` | What the session waits on outside itself |
| `twapp install-skill` | Install the twapp skills for agents |
| `twapp yaks [--json]`, `twapp yaks --all [--days N]` | The session's main effort and tangents, or tangents across all sessions |
| `twapp journal [day\|period] [--paragraph]` | Read a concise bullet recap, or its paragraph overview, for a day, week, month, or year |
| `twapp effort [name\|--clear]` | Show or set the larger effort the session belongs to; a change also goes to the sessions under it that share it |
| `twapp ungroup` | List the session in its own lane instead of under the session that started it |
| `twapp group --under <dir>` | List the session under another session |
| `twapp group --backfill [--yes]` | Find the session that started each older session in Claude's transcripts, and with `--yes` list them under it |
| `twapp delete [--everything] --yes` | Delete the session (without `--yes`, says what it would delete) |
| `twapp set-session <id>` | Change the session's conversation id |
| `twapp note add\|list\|remove` | Session notes |
| `twapp ticket link\|create\|refresh` | Link or create a ticket |
| `twapp permissions list\|add\|remove\|sync` | Default Claude permissions |
| `twapp models list\|refresh` | Models known for a harness |
| `twapp install-gui <path>` | Install or update the app bundle |
| `twapp setup-cert` | Create the local signing certificate, used when there is no Apple Development certificate |
| `twapp dev-reload` | Rebuild twapp from source and restart the window |
| `twapp completions <shell>` | Shell completions for zsh, bash or fish |

The Journal tab shows concise bullets by default. Switch to **Paragraph** for the written overview, or expand **By effort** and **Recorded activity** for the details. Older entries work without regeneration. The CLI uses bullets too; `twapp journal --paragraph` selects the paragraph version. Newly written Markdown entries keep both summary forms.

### Model selection

`--model` is passed to the harness unchanged: `--model` for Claude and Antigravity, `-c model='…'` for Codex.

```bash
twapp work ABC-1234 --model sonnet
twapp models list                      # NAME / TIER / DESCRIPTION
twapp models list --provider codex --format json
twapp models refresh                   # Claude only; needs ANTHROPIC_API_KEY
```

## Updating

twapp checks for a new release when it starts, and again when you bring the window to the front if a day has passed since the last check. A newer release shows as a dot on the version at the bottom of the sidebar, an **Update** button in the status line and a dot at the end of the thin bar when the sidebar is collapsed, and an entry in `⌘K`. Any of them opens the release notes and **Update & Restart**. Sessions keep running across the restart.

## How it works

The window is one Tauri process. Terminals belong to `twapp ptyd`, a headless host with no web view that the window starts on demand and that exits once it has no terminals and no window. The CLI hands sessions to the window over a local socket. [docs/architecture.md](docs/architecture.md) describes the processes, the state signals, summaries and the socket protocols.

## Development

```bash
npm ci
npm run tauri dev           # run the app with hot reload
npm test                    # frontend tests
cd src-tauri && cargo test  # backend tests
npx tsc --noEmit            # type check
npm run tauri build         # release build
```

CI derives the version from `version.txt` (major.minor) plus the run number. See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)
