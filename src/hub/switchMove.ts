import type { Switch } from "./SwitchNote";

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
