import type { Ask, AskKind, SessionView } from "./api";
import { feedWaits, type FeedWait } from "./feedWaits";

/** What waits on the user: programs an agent runs, and items it recorded. */
export interface ForYou {
  waits: { wait: FeedWait; session: SessionView }[];
  asks: { ask: Ask; session: SessionView }[];
  total: number;
}

export function forYou(sessions: SessionView[]): ForYou {
  const waits = sessions.flatMap((session) => feedWaits(session).map((wait) => ({ wait, session })));
  const asks = sessions.flatMap((session) => (session.asks ?? []).map((ask) => ({ ask, session })));
  return { waits, asks, total: waits.length + asks.length };
}

const NOUNS: [AskKind | "wait", string][] = [
  ["wait", "waiting program"],
  ["approval", "approval"],
  ["decision", "decision"],
  ["action", "action"],
  ["followup", "follow-up"],
];

/** How many of one kind there are. */
export function forYouCount(list: ForYou, kind: AskKind | "wait"): number {
  return kind === "wait" ? list.waits.length : list.asks.filter((a) => a.ask.kind === kind).length;
}

/** "1 waiting program", "2 decisions", for the kinds asked for that have any. */
export function forYouParts(list: ForYou, kinds?: (AskKind | "wait")[]): string[] {
  return NOUNS.filter(([kind]) => !kinds || kinds.includes(kind))
    .map(([kind, noun]) => [forYouCount(list, kind), noun] as const)
    .filter(([n]) => n > 0)
    .map(([n, noun]) => `${n} ${noun}${n > 1 ? "s" : ""}`);
}

/** Whether something waits for an answer: a program stopped at a command
 * for the user, an approval or a decision. */
export function forYouPressing(list: ForYou): boolean {
  return list.waits.some((w) => w.wait.command) || forYouCount(list, "approval") + forYouCount(list, "decision") > 0;
}

/** A session's For you items in one line, for its row. A single item that
 * stops work is named, and follow-ups beside it, or actions beside a program
 * or an approval, are left to the panel's count: naming what is stopped is
 * worth more. A decision beside an action is counted, as both need an answer
 * the user gives in their own time. */
export function forYouSummary(list: ForYou): string | null {
  const waits = list.waits.length;
  const approvals = forYouCount(list, "approval");
  const decisions = forYouCount(list, "decision");
  const named = (kind: AskKind) => list.asks.find((a) => a.ask.kind === kind)!.ask.title;
  if (waits === 1 && approvals + decisions === 0) return `${list.waits[0].wait.program} waits: ${list.waits[0].wait.label}`;
  if (approvals === 1 && waits + decisions === 0) return `Approve: ${named("approval")}`;
  if (decisions === 1 && waits + approvals + forYouCount(list, "action") === 0) return `Decide: ${named("decision")}`;
  const parts = forYouParts(list);
  return parts.length ? `For you: ${parts.join(" · ")}` : null;
}
