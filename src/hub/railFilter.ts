import { LANES, type Lane, type SessionView } from "./api";

/** A session left out of the list: stopped, in a lane whose stopped sessions
 * are hidden. The selected session always shows, so the list never loses the
 * row of the terminal on screen, and so does one that needs the user (an
 * unseen blocker update reaches a stopped session too). */
export function hiddenFromList(s: SessionView, hideStoppedLanes: Lane[], selected: string | null): boolean {
  return (
    s.status.state === "suspended" &&
    !s.attention &&
    s.key !== selected &&
    hideStoppedLanes.includes(s.lane ?? "background")
  );
}

/** One row of the list. `under` is set on a session listed under the session
 * that started it: that session's key, and whether this is the group's last row. */
export interface ListRow {
  session: SessionView;
  under?: { root: string; last: boolean };
}

/**
 * The rows each lane shows, in list order. A session another session started
 * (`started_by`, followed up to the top-most starter the list shows) is
 * listed right under that starter, whatever its own lane, so one effort reads
 * in one place; with no starter shown it is listed in its own lane. A loop of
 * starters lists each session on its own.
 */
export function laneRows(sessions: SessionView[], hideStoppedLanes: Lane[], selected: string | null): Map<Lane, ListRow[]> {
  const byKey = new Map(sessions.map((s) => [s.key, s]));
  const shown = sessions.filter((s) => !hiddenFromList(s, hideStoppedLanes, selected));
  const isShown = new Set(shown.map((s) => s.key));
  const rootOf = (s: SessionView): string | null => {
    const seen = new Set([s.key]);
    let root: string | null = null;
    for (let at = s.started_by ? byKey.get(s.started_by) : undefined; at; at = at.started_by ? byKey.get(at.started_by) : undefined) {
      if (seen.has(at.key)) return null;
      seen.add(at.key);
      if (isShown.has(at.key)) root = at.key;
    }
    return root;
  };
  const nested = new Map<string, SessionView[]>();
  const top = new Map<Lane, SessionView[]>(LANES.map(({ lane }) => [lane, []]));
  for (const s of shown) {
    const root = rootOf(s);
    if (root) nested.set(root, [...(nested.get(root) ?? []), s]);
    else top.get(s.lane ?? "background")!.push(s);
  }
  const rows = new Map<Lane, ListRow[]>();
  for (const [lane, roots] of top) {
    rows.set(
      lane,
      roots.flatMap((r) => {
        const kids = nested.get(r.key) ?? [];
        return [{ session: r }, ...kids.map((k, i) => ({ session: k, under: { root: r.key, last: i === kids.length - 1 } }))];
      }),
    );
  }
  return rows;
}

/** The sessions the list shows, in its order, leaving out folded lanes.
 * `⌘1` to `⌘9` count these. */
export function listedSessions(sessions: SessionView[], folded: Lane[], hideStoppedLanes: Lane[], selected: string | null) {
  const rows = laneRows(sessions, hideStoppedLanes, selected);
  return LANES.filter(({ lane }) => !folded.includes(lane)).flatMap(({ lane }) => rows.get(lane)!.map((r) => r.session));
}
