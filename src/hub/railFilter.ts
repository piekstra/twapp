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

/** Each listed session's group: the key of the starter it is listed under, or its own. */
export function groupsOf(rows: Map<Lane, ListRow[]>): Map<string, string> {
  const groups = new Map<string, string>();
  for (const laneRows of rows.values()) for (const r of laneRows) groups.set(r.session.key, r.under?.root ?? r.session.key);
  return groups;
}

/** Where a drop lands: before the row of `key`, or after it, in `lane`. */
export interface Drop {
  key: string;
  lane: Lane;
  after: boolean;
}

/**
 * Where dragging the session `dragKey` onto the row of `overKey` lands, or
 * null when that row is no target. Within the dragged session's own group it
 * goes next to a row of the same lane, after it when dragged down so the
 * group's end can be reached, or just after its starter when dropped on it,
 * and keeps its lane; nested rows follow lane order, so a row of another lane
 * is no target, nor is a starter's own group. From outside, a drop on a group
 * lands before its starter.
 */
export function dropTarget(rows: Map<Lane, ListRow[]>, sessions: SessionView[], dragKey: string, overKey: string): Drop | null {
  const groups = groupsOf(rows);
  const laneOf = (key: string): Lane => sessions.find((s) => s.key === key)?.lane ?? "background";
  const group = groups.get(overKey) ?? overKey;
  if ((groups.get(dragKey) ?? dragKey) !== group) return { key: group, lane: laneOf(group), after: false };
  if (dragKey === group || dragKey === overKey || laneOf(overKey) !== laneOf(dragKey)) return null;
  const order = [...rows.values()].flat().map((r) => r.session.key);
  return { key: overKey, lane: laneOf(dragKey), after: overKey === group || order.indexOf(dragKey) < order.indexOf(overKey) };
}

/** Whether a drop takes a nested row out of its group: onto a lane's empty
 * space (`targetKey` null) or next to a row of another group. */
export function leavesGroup(rows: Map<Lane, ListRow[]>, dragKey: string, targetKey: string | null): boolean {
  const groups = groupsOf(rows);
  const group = groups.get(dragKey);
  if (!group || group === dragKey) return false;
  return targetKey === null || (groups.get(targetKey) ?? targetKey) !== group;
}

/** Whether a session is listed under another in the list as shown. */
export function isNested(sessions: SessionView[], hideStoppedLanes: Lane[], selected: string | null, key: string): boolean {
  const group = groupsOf(laneRows(sessions, hideStoppedLanes, selected)).get(key);
  return !!group && group !== key;
}

/** The sessions the list shows, in its order, leaving out folded lanes.
 * `⌘1` to `⌘9` count these. */
export function listedSessions(sessions: SessionView[], folded: Lane[], hideStoppedLanes: Lane[], selected: string | null) {
  const rows = laneRows(sessions, hideStoppedLanes, selected);
  return LANES.filter(({ lane }) => !folded.includes(lane)).flatMap(({ lane }) => rows.get(lane)!.map((r) => r.session));
}
