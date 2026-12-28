---
name: twapp-switch-login
description: Move the Claude sessions in the twapp window to another Claude login, and get the ones that stopped on a usage limit working again. Use when the user signs in to another Claude account, says sessions are stuck on a weekly or 5-hour limit or waiting on its reset, or asks to switch, bump, wake or unstick the other sessions after a login change.
---

# Switching every session to another Claude login

A login belongs to the Claude config directory, which every session twapp starts shares. One sign-in therefore moves all of them: running sessions use it from their next request, and suspended ones when they start. What is left is finding the sessions that stopped on the old login's limit and restarting their work.

## 1. The sign-in is the user's

If the login has not changed yet, run `twapp remote-control list` first and keep what it prints: the sessions marked "on" lose Remote Control with the change, and step 5 checks them against it.

The user runs `/login` in one session. Do not repeat it in the others, and never read, copy or print a credential.

- `claude auth status` names the account. If it is not the one the user means, stop and say so.
- A session whose process has its own login settings keeps its own login. Look for the names only, never the values:

  ```bash
  for p in $(pgrep -x claude); do ps eww -o command= -p "$p" | tr ' ' '\n' \
      | grep -oE '^(CLAUDE_CONFIG_DIR|CLAUDE_CODE_OAUTH_TOKEN|ANTHROPIC_API_KEY|ANTHROPIC_AUTH_TOKEN|CLAUDE_CODE_USE_[A-Z]+)=' | sed "s/^/$p /"; done
  ```

  No output means none does. Tell the user about any that does; changing it is theirs.

## 2. Find the sessions that stopped

```bash
python3 -I ~/.claude/skills/twapp-switch-login/stopped.py
```

It only reads. It prints JSON: `stopped` lists each session running in the window whose last reply is a usage-limit error, and `unchecked` gives the name and `dir` of each session it could not read, with why. An unchecked session may be stopped too: look at it with `twapp status` before you count it out. For each stopped session:

| Field | Meaning |
|---|---|
| `needs` | `message`: it is idle, and a message restarts it. `relaunch`: the limit dialog is open in its terminal, and messages queue behind that. |
| `dir` | The session directory, for `--dir` |
| `stopped_at` | When the limit stopped it |
| `background` | Process ids of commands it still runs in the background, which end with its agent |
| `queued` | Messages and task results waiting in its queue, which are lost with its agent |

Leave every other session alone. One that finished its turn, is working, or waits on a question or a permission prompt did not stop on the limit. A message to it spends a turn for nothing, and a relaunch loses the prompt.

## 3. Prove the login reached running sessions

Pick one idle session that does not need restarting, preferably one under the same effort as yours. Ask it with SendMessage to answer "active" and do nothing else. Its answer shows that a running process picked up the login without a relaunch. If it answers with a limit error, check step 1 before touching more sessions.

## 4. Restart the stopped ones

**`message`:** send the brief below.

**`relaunch`:** never type into the dialog. Its choices include ones that cost money. For each session, one at a time:

1. Look at what `background` and `queued` hold. If a background command does something that must not be cut off (an upload, a migration, a release), ask the user to press Esc in that terminal instead, and send the brief.
2. Stop and start its agent. The conversation, lane, effort, asks and blockers stay:

   ```bash
   twapp suspend --dir <dir> --force
   twapp wake --dir <dir> --background
   ```

   If `twapp remote-control list` showed that session as "lost to a login change" before this, note it: a relaunched session gets Remote Control back only when step 5 names it.

   `wake` prints the session's new message address. `--force` is needed because an open dialog counts as a prompt; use it only on a session that `stopped.py` lists.
3. Send the brief to the new address.

A twapp without `suspend` and `wake`: note the lane and effort from `twapp status --json`, run `twapp close --dir <dir>`, then `twapp resume` inside that directory, then `twapp lane` and `twapp effort` with `--dir`. `resume` switches the window to that session; run `twapp resume` in your own directory to switch it back.

**Your own subagents** that failed on the limit continue from where they stopped when you send their ids a message.

### The brief

- The limit no longer applies: the user signed in to another account, and no `/login` is needed.
- For a relaunched session: that it was relaunched and why, its new address, which background commands ended, and each queued item, in full or by where to find it.
- Where it stopped, and that it should check what finished meanwhile before repeating it.
- A request for one line of status.

Do not name the account in it; sessions post to pull requests and chats.

## 5. Check, then report

Run `stopped.py` again until `stopped` is empty and you have looked at everything in `unchecked`. `twapp status` can show a relaunched session as errored until its first reply.

Then turn Remote Control back on where the login change ended it. Claude Code does not reconnect it by itself:

```bash
twapp remote-control restore --dry-run    # which sessions, and which would be skipped and why
twapp remote-control restore
twapp remote-control restore --dir <dir>  # a session step 4 relaunched that had it on
```

- It opens a session to the claude.ai account signed in now, so run it only when that is the account the user means (step 1).
- It types `/remote-control` in one session at a time, and only where a login change ended Remote Control, the turn has ended, no dialog is open and nothing is typed at the prompt. It leaves alone a session where the user turned Remote Control off or never had it on. Name with `--dir` only a session that had it on before the change.
- Each session ends as connected, skipped or not confirmed. Run it again later for one skipped because it was busy. Never answer a dialog it reports, and never type `/remote-control` into a session yourself: tell the user which terminal to look at.
- A session on the first list and not among these was connected, skipped or never lost it: check it with `twapp remote-control list`.
- Old links stop working. The new ones belong to the new account, so the user finds the sessions in the Claude app or on claude.ai/code signed in to that account. Do not print or pass on a link.

Tell the user which sessions were restarted and how, which were proven to use the login and which only share it, what each relaunch ended or lost, which have Remote Control again and which do not and why, and which sessions still wait on them for something else.

## What else changes with the account

- Remote Control disconnects, and its links stop working for good. Step 5 turns it back on; the new links belong to the new account.
- claude.ai connectors come from the account. A session may lose some, or reach a different mailbox or drive through them: check which account a connector acts as before using it.
- Instructions that come with the account, such as commit attribution, can differ. Each session follows the ones it is given now.
