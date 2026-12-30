<!-- instructions: 49c159576d6d -->
# Changes to twapp's instructions

What changed in the twapp skill and in the session context twapp starts every agent with, newest first. The window tells each running session about the entries it has not heard of, once, when its agent is idle.

Add an entry, one line under a dated heading, for every change an agent should act on. A wording fix only updates the digest on the first line; `cargo test` says when it is out of date. A heading is its entry's id, which the window keeps for each session: never reword or remove one.

## 2026-12-30: relays start sessions
- A relay that finds no session holding an ask from a colleague in the user's own workspace (by their account: not a guest, outside member, bot or app) starts a Claude session for it (`twapp work --separate --background --provider claude` with a brief in its own words), sends it the ask with SendMessage, and records a follow-up instead for anyone else, or while three such sessions have unsettled threads.
- A relay checks an answer for secrets, settings and file contents beyond what the ask needs before posting it.

## 2026-12-30: questions to others in a card's thread
- A reply of the user's in a card's Slack thread that opens with a mention of someone is them asking that person, not an answer or a denial: the item stays open until the user answers.

## 2026-12-30: follow-ups in the card's thread
- A decision or approval made within an hour of your previous one on that route being answered (anywhere) or its approved command ending goes into that card's Slack thread, and replies after it belong to the new item.

## 2026-12-30: reminders in Slack
- twapp reminds the user of a decision still open in Slack in its own thread, with a mention, on its own. When the work cannot go on without the answer, `twapp decision bump <id>` posts that reminder at once; use it once, not on a loop.

## 2026-12-30: Slack cards
- On a Slack card a long context shows only its first paragraph, with the rest in the card's thread: open the context with the point.
- Name pull requests, tickets, compare and run URLs in full in `--changes` and context, since Slack shows each as a short link, and attach a picture to an approval with `approval run --attach` when it explains the change better than text.
- While an approved command runs, the stages of programs that write a status feed show on its card: run such a command directly, not inside a script that drops `STATUS_FEED_DIR`.

## 2026-12-30: ask a teammate
- `twapp decision add ... --ask <name>` asks a teammate listed under your Slack route's `people:` instead of the user, for a consent question in their area. Their answer covers only that question and is never the user's go-ahead; never ask a teammate for what the user's own instructions reserve to the user.

## 2026-12-30: changes reach running sessions
- A message saying twapp's instructions changed lists what changed: read the twapp skill again and follow it from then on.

## 2026-12-30: wait for every decision
- Follow every `twapp decision add` at once with `twapp decision wait <id>` in the background (or use `add --wait`), and act on the answer in the same turn.

## 2026-12-29: actions handed back
- "Do this yourself, you have my go-ahead: ..." means the user handed an action back: do that step and its exact command, nothing else the action said.

## 2026-12-28: old asks checked
- When the window asks whether your old asks still stand, run `keep <id>` or `drop <id> --note "<why>"` for each, and do nothing else in that turn.

## 2026-12-28: the card over the session
- Decisions and actions show on a card over the session. With `when: away` they go to Slack only while the user is away, so never tell the user an item is in Slack.

## 2026-12-25: later replies in Slack
- A reply in an answered card's Slack thread reaches you as a note on that item: the answer stands, and the note reopens nothing and approves no command.

## 2026-12-19: free disk
- Before work that writes gigabytes, run `twapp disk --need <GB>`, and act on a low-disk message by stopping large writes and removing rebuildable output.
