import { askedNames, isAskedOfTeammate, type Ask, type AskKind, type SessionView } from "./api";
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

/** What For you counts: programs waiting, each kind of item, and decisions
 * a session asked a teammate (`asked`), which wait on them, not the user. */
type Counted = AskKind | "wait" | "asked";

const NOUNS: [Counted, string, string][] = [
  ["wait", "waiting program", "waiting programs"],
  ["approval", "approval", "approvals"],
  ["decision", "decision", "decisions"],
  ["action", "action", "actions"],
  ["followup", "follow-up", "follow-ups"],
  ["asked", "waiting on a teammate", "waiting on teammates"],
];

function counts(ask: Ask, kind: Counted): boolean {
  if (kind === "asked") return isAskedOfTeammate(ask);
  return ask.kind === kind && !isAskedOfTeammate(ask);
}

/** How many of one kind there are. A decision asked of a teammate counts as `asked`, not as a decision. */
export function forYouCount(list: ForYou, kind: Counted): number {
  return kind === "wait" ? list.waits.length : list.asks.filter((a) => counts(a.ask, kind)).length;
}

/** "1 waiting program", "2 decisions", for the kinds asked for that have any. */
export function forYouParts(list: ForYou, kinds?: Counted[]): string[] {
  return NOUNS.filter(([kind]) => !kinds || kinds.includes(kind))
    .map(([kind, one, many]) => [forYouCount(list, kind), one, many] as const)
    .filter(([n]) => n > 0)
    .map(([n, one, many]) => `${n} ${n > 1 ? many : one}`);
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
  const named = (kind: Counted) => list.asks.find((a) => counts(a.ask, kind))!.ask;
  if (waits === 1 && approvals + decisions === 0) return `${list.waits[0].wait.program} waits: ${list.waits[0].wait.label}`;
  if (approvals === 1 && waits + decisions === 0) return `Approve: ${named("approval").title}`;
  if (decisions === 1 && waits + approvals + forYouCount(list, "action") === 0) return `Decide: ${named("decision").title}`;
  if (list.asks.length === 1 && waits === 0 && forYouCount(list, "asked") === 1) {
    const asked = named("asked");
    return `Waiting on ${askedNames(asked)}: ${asked.title}`;
  }
  const parts = forYouParts(list);
  return parts.length ? `For you: ${parts.join(" · ")}` : null;
}
