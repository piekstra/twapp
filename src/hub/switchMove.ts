/** A move to another session that the user did not make in the list, such as
 * the card's answer going to the session it came from. */
export interface Switch {
  to: string;
  from: string | null;
  /** Counts moves, so a second one restarts the note and its flash. */
  n: number;
}

/** The move the card makes to `key` from `selected`; none when it is already there. */
export function moveTo(prev: Switch | null, key: string, selected: string | null): Switch | null {
  if (key === selected) return prev;
  return { to: key, from: selected, n: (prev?.n ?? 0) + 1 };
}

/** Whether the note on a move still stands: the user is still on that
 * session's terminal, having gone nowhere else since. */
export function moveStands(move: Switch | null, selected: string | null, showingTerminal: boolean): boolean {
  return move !== null && showingTerminal && selected === move.to;
}
