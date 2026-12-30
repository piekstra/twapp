import { isAskedOfTeammate, type Ask, type AskCheckView, type SessionView } from "./api";

/** One item the card over the session shows. */
export interface CardItem {
  id: string;
  /** Changes when the agent changes the item, so a click aimed at what it said before does nothing. */
  version: string;
  ask: Ask;
  session: SessionView;
}

/** How long a card, or the next item on it, ignores clicks after it appears. */
export const ARM_MS = 1000;

const DATE = /^\d{4}-\d{2}-\d{2}(?:[T ]\d{2}:\d{2}(?::\d{2})?(?:Z|[+-]\d{2}:?\d{2})?)?$/;

/** Whether an action can be done now. `after` is the agent's words: a date
 * or time ("2027-01-04 09:00", local unless it names a zone) says when, and
 * anything else ("after PR 495 merges") cannot be told, so it stays in the
 * list. */
export function isDue(after: string | null | undefined, now: number): boolean {
  const text = after?.trim();
  if (!text) return true;
  if (!DATE.test(text)) return false;
  // A date alone would be read as midnight UTC.
  const at = Date.parse(text.length === 10 ? `${text}T00:00` : text.replace(" ", "T"));
  return !Number.isNaN(at) && at <= now;
}

function waits(ask: Ask, now: number): boolean {
  if (ask.kind === "approval") return !ask.expires_at || Date.parse(ask.expires_at) > now;
  // A decision asked of a teammate waits on them: the list shows it.
  return (ask.kind === "decision" && !isAskedOfTeammate(ask)) || (ask.kind === "action" && isDue(ask.after, now));
}

const RANK = { approval: 0, decision: 1, action: 2, followup: 3 } as const;

/** What waits on the user now: approvals, decisions and actions that are due,
 * those not set aside first, then by kind, oldest first. A permission dialog
 * is left out in the session on screen (`viewing`), which shows it itself. */
export function cardItems(sessions: SessionView[], aside: ReadonlySet<string>, viewing: string | null, now: number): CardItem[] {
  const items = sessions.flatMap((session) =>
    [...(session.asks ?? []), ...(session.key === viewing ? [] : session.dialogs ?? [])]
      .filter((ask) => waits(ask, now))
      .map((ask) => ({ id: `${session.key}:${ask.id}`, version: ask.updated_at ?? ask.created_at, ask, session })),
  );
  const rank = (i: CardItem) => (aside.has(i.id) ? 10 : 0) + RANK[i.ask.kind];
  return items.sort((a, b) => rank(a) - rank(b) || a.ask.created_at.localeCompare(b.ask.created_at));
}

/** Days after which an item no longer pops up. */
const OLD_DAYS = 7;

/** Whether an item may have been overtaken: it was last raised over a week
 * ago, or its session is suspended. It does not pop up, and stays open until
 * someone answers or drops it. One its session said still stands (`twapp
 * decision keep`) counts as raised then, suspended or not. */
export function isOlder(item: CardItem, now: number): boolean {
  const recent = (at: string | null | undefined) => !!at && now - Date.parse(at) <= OLD_DAYS * 86_400_000;
  if (recent(item.ask.stands_at)) return false;
  return item.session.status.state === "suspended" || !recent(item.version);
}

/** How the check of old asks stands, in a line. */
export function checkLine(check: AskCheckView): string {
  if (check.running) {
    const at = `Checking ${Math.min(check.done + 1, check.total)} of ${check.total}`;
    if (check.current) return `${at}: ${check.current}`;
    return check.hold ? `${at}: ${check.hold}` : `${at}: waiting for a session to finish its turn`;
  }
  const parts = [
    check.closed > 0 && `${check.closed} settled`,
    check.kept > 0 && `${check.kept} still stand${check.kept === 1 ? "s" : ""}`,
    check.failed.length > 0 && `${check.failed.length} session${check.failed.length === 1 ? "" : "s"} did not answer`,
  ].filter(Boolean);
  const what = `${check.stopped ? "Stopped after" : "Checked"} ${check.done} session${check.done === 1 ? "" : "s"}`;
  return parts.length ? `${what}: ${parts.join(", ")}` : what;
}

/** Where the card stands after its items changed: on the same item, or, once
 * that has gone, on the one that took its place. */
export function cardIndex(items: CardItem[], shown: string | null, index: number): number {
  const at = items.findIndex((i) => i.id === shown);
  return at >= 0 ? at : Math.min(Math.max(index, 0), Math.max(items.length - 1, 0));
}

/** Items the user put off with Later: `{ version: 1, ids: [...] }`. */
const KEY = "twapp-asks-aside";

export function loadAside(): Set<string> {
  try {
    const parsed = JSON.parse(localStorage.getItem(KEY) ?? "null");
    if (parsed?.version !== 1 || !Array.isArray(parsed.ids)) return new Set();
    return new Set(parsed.ids.filter((id: unknown): id is string => typeof id === "string"));
  } catch {
    return new Set();
  }
}

export function saveAside(ids: ReadonlySet<string>) {
  try {
    localStorage.setItem(KEY, JSON.stringify({ version: 1, ids: [...ids] }));
  } catch {
    // Without storage they are put off for this run only.
  }
}
