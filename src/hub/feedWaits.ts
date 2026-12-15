import type { FeedDetail, SessionView } from "./api";
import { feedProgram } from "./runs";

/** An action a running program asks the user for through its status feed. */
export interface FeedWait {
  key: string;
  label: string;
  /** The program asking, with its version. */
  program: string;
  /** What its run is for. */
  title: string | null;
  /** Why it waits, from the blocked record. */
  msg: string | null;
  command: string | null;
  url: string | null;
}

/** What the programs a session's agent runs wait on the user for, with the
 * runs they started. The feed keeps an action only while its record is
 * blocked, so an item goes when the program moves on. One whose command the
 * agent also recorded as an open item is left to that item. */
export function feedWaits(session: SessionView): FeedWait[] {
  const asked = new Set((session.asks ?? []).map((a) => a.command).filter(Boolean));
  const of = (feed: FeedDetail): FeedWait[] => [
    ...feed.actions
      .filter((a) => !a.command || !asked.has(a.command))
      .map((a) => ({
        key: `${feed.run}:${a.record ?? ""}:${a.label}`,
        label: a.label,
        program: feedProgram(feed),
        title: feed.title,
        msg: (a.record ? feed.records.find((r) => r.id === a.record) : feed.root)?.msg ?? null,
        command: a.command,
        url: a.url,
      })),
    ...feed.children.flatMap(of),
  ];
  return (session.status.runs ?? []).flatMap((r) => (r.feed ? of(r.feed) : []));
}

export function feedWaitsOf(sessions: SessionView[]) {
  return sessions.flatMap((session) => feedWaits(session).map((wait) => ({ wait, session })));
}

/** A session's waiting programs in one line, for the rail. */
export function feedWaitSummary(waits: FeedWait[]): string | null {
  if (waits.length === 0) return null;
  return waits.length === 1 ? `${waits[0].program} waits: ${waits[0].label}` : `${waits.length} programs wait on you`;
}
