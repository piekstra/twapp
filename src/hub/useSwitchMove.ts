import { useCallback, useEffect, useRef, useState } from "react";
import type { SessionView } from "./api";
import { moveStands, moveTo, type Switch } from "./switchMove";

/**
 * The moves the card makes to another session: which one stands, the session
 * it went to, and what the note's buttons do. The selection is read when the
 * move happens, since an answer reaches here only after its request returns,
 * by which time the user may have gone elsewhere.
 */
export function useSwitchMove({ selected, showingTerminal, sessions, selectSession, focus }: {
  selected: string | null;
  showingTerminal: boolean;
  sessions: SessionView[];
  selectSession: (key: string) => void;
  /** Gives the keyboard back to the terminal. */
  focus: () => void;
}) {
  const [moved, setMoved] = useState<Switch | null>(null);
  const selectedNow = useRef(selected);
  selectedNow.current = selected;

  const moveFromCard = useCallback(
    (key: string) => {
      setMoved((m) => moveTo(m, key, selectedNow.current));
      selectSession(key);
    },
    [selectSession],
  );
  useEffect(() => {
    if (moved && !moveStands(moved, selected, showingTerminal)) setMoved(null);
  }, [selected, moved, showingTerminal]);

  // From the note's buttons, the keyboard goes back to the terminal rather
  // than to nothing when the note goes.
  const endMove = useCallback((refocus?: boolean) => {
    setMoved(null);
    if (refocus) focus();
  }, [focus]);
  const moveBack = useCallback((key: string) => {
    selectSession(key);
    focus();
  }, [selectSession, focus]);

  const target = moved ? sessions.find((s) => s.key === moved.to) ?? null : null;
  const from = moved ? sessions.find((s) => s.key === moved.from && s.key !== moved.to) ?? null : null;
  return { moved, target, from, moveFromCard, endMove, moveBack };
}
