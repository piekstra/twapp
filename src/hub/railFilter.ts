import type { Lane, SessionView } from "./api";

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

/** The sessions the list shows, in its order: folded lanes and hidden rows
 * are left out. `⌘1` to `⌘9` count these. */
export function listedSessions(sessions: SessionView[], folded: Lane[], hideStoppedLanes: Lane[], selected: string | null) {
  return sessions.filter((s) => !folded.includes(s.lane ?? "background") && !hiddenFromList(s, hideStoppedLanes, selected));
}
