<!-- instructions: 65cfc55eade0 -->
# Changes to twapp's instructions

What changed in the twapp skill and in the session context twapp starts every agent with, newest first. The window tells each running session about the entries it has not heard of, once, when its agent is idle.

Add an entry, one line under a dated heading, for every change an agent should act on. A wording fix only updates the digest on the first line; `cargo test` says when it is out of date. A heading is its entry's id, which the window keeps for each session: never reword or remove one.

## 2026-12-31: a question for another brand's Slack
- A session working for several brands can send one decision or approval request to another route with `--route <name>`, and move itself to another route with `twapp slack route --pin <name>`; read In Slack in the twapp skill again.

## 2026-12-31: decisions carry a recommendation and facts
- The user asked that every decision carries your recommendation, by their rules, and a table rather than a long paragraph: add `--recommend <option> --why "<reason>"` and `--fact "Label=value"` rows to every `twapp decision add`; read Decision in the twapp skill again.

## 2026-12-31: blocker titles stay current
- When what a blocker waits on changes (which items, which parties, in what order), rewrite its title with `twapp blocker update <id> --title`; other sessions and the window read the title, not the notes.

## 2026-12-31: answers written in several replies
- The user's replies in a decision's thread written within 90 seconds of each other arrive as one answer, joined by blank lines (the first still picks an option by its number); later ones still reach you as later replies.

## 2026-12-30: follow-up sizes
- Give every follow-up a size when you record it, `twapp followup add ... --size quick|regular|effort`, and start one with `twapp work --followup <id>`, which starts it as its size says and marks it done; read Follow-up in the twapp skill again.

## 2026-12-30: every item is a card of its own
- Every decision and approval request is now posted as its own card in the Slack channel; only a route whose `follow_ups:` setting allows it puts an item into the thread of your previous answered card.

## 2026-12-30: options that ask for words
- A decision option ending in "(say what)", "(say how)", "(explain)", "(describe ...)", "(tell me ...)", "(say which)", "(say why)", "(say more)" or "(specify ...)", or "Other" or "Something else", waits after its button is pressed, and its answer arrives as "<option>: <the user's words>" (or the option alone after 10 minutes). Word an option that needs the user's words that way. A message the user writes in the decisions channel outside every thread can also answer your open decision, as free text, or reach you as a later reply on one answered within the hour.

## 2026-12-30: requests from Slack
- The user may write requests in a Slack requests channel; the window sends each to the session it belongs to as a message starting "A request the user wrote in Slack", or starts a session for it. Act on it as the user's own request, and when it is not your work say where it belongs; read In Slack in the twapp skill again.

## 2026-12-30: closed sessions in twapp who
- `twapp who` on a pull request or a ticket also lists closed and archived sessions that worked on it, each with the `twapp wake` command that opens it. They have nothing in progress, so wake one only when it needs to know something about the work it did.

## 2026-12-30: approval on GitHub
- `twapp decision add ... --ask <name> --on-github <pull request or run URL>` asks a teammate for their own approval on GitHub, and the decision is answered when GitHub shows it. Their approval is their act only, never the user's go-ahead to merge, release or deploy. Read Asking a teammate in the twapp skill again.

## 2026-12-30: ask code owners and environment reviewers
- `twapp decision add ... --ask codeowners:<PR URL>` or `--ask environment:<owner/repo>:<environment>` asks the teammates GitHub lists for that review or deployment, when your route's `people:` gives their GitHub login; read Asking a teammate in the twapp skill again.

## 2026-12-30: relays start sessions
- A relay starts a session for an ask no session holds when a colleague in the user's own workspace asked it, instead of recording a follow-up: read steps 3 and 6 of Running a relay in the twapp skill again and follow them as written (later replies to such a session pass the same account check).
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
