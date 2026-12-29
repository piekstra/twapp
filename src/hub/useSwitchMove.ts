import { useCallback, useEffect, useRef, useState } from "react";
import type { SessionView } from "./api";
import { moveStands, moveTo, type Switch } from "./switchMove";

/**
 * The moves the card makes to another session: which one stands, the session
 * it went to, and what the note's buttons do. Back is `⌘[`'s own, so the two
 * never differ.
 */
export function useSwitchMove({ selected, showingTerminal, sessions, selectSession, focus, previous, goBack }: {
  selected: string | null;
  showingTerminal: boolean;
  sessions: SessionView[];
  selectSession: (key: string) => void;
  /** Gives the keyboard back to the terminal. */
  focus: () => void;
  /** Where `⌘[` goes, and going there: the note's Back is the same. */
  previous: SessionView | null;
  goBack: () => void;
}) {
  const [moved, setMoved] = useState<Switch | null>(null);
  const selectedNow = useRef(selected);
  selectedNow.current = selected;

  const moveFromCard = useCallback(
    (key: string) => {
      // The selection now: an answer reaches here only after its request
      // returns, by which time the user may have gone elsewhere.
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
  const moveBack = useCallback(() => {
    goBack();
    focus();
  }, [goBack, focus]);

  const target = moved ? sessions.find((s) => s.key === moved.to) ?? null : null;
  const from = moved ? previous : null;
  return { moved, target, from, moveFromCard, endMove, moveBack };
}
