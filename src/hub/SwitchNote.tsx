import { useEffect, useState } from "react";
import type { SessionView } from "./api";

/** How long the note stays when the pointer is not on it. */
export const SWITCH_NOTE_MS = 6000;

/** A move to another session that the user did not make in the list, such as
 * the card's answer going to the session it came from. */
export interface Switch {
  to: string;
  from: string | null;
  /** Counts moves, so a second one restarts the note and its flash. */
  n: number;
}

/**
 * Says, above the card, which session the window moved to, with a way back,
 * so a move made by the card is seen as one. The window also tints the
 * terminal's edge in that session's color for a moment (`.switch-edge`) and
 * says the move on its own status line.
 */
export default function SwitchNote({ move, sessions, onBack, onDone }: {
  move: Switch;
  sessions: SessionView[];
  onBack: (key: string) => void;
  /** `refocus` when the user closed it, so the keyboard goes back to the terminal. */
  onDone: (refocus?: boolean) => void;
}) {
  // Held while the pointer is on it or the keyboard is in it.
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const held = hovered || focused;
  useEffect(() => {
    if (held) return;
    const timer = setTimeout(() => onDone(), SWITCH_NOTE_MS);
    return () => clearTimeout(timer);
  }, [move.n, held, onDone]);

  const to = sessions.find((s) => s.key === move.to);
  const from = sessions.find((s) => s.key === move.from && s.key !== move.to);
  if (!to) return null;
  return (
      <div
        key={move.n}
        className="switch-note"
        onMouseEnter={() => setHovered(true)}
        onMouseLeave={() => setHovered(false)}
        onFocus={() => setFocused(true)}
        onBlur={(e) => {
          if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setFocused(false);
        }}
        onMouseDown={(e) => e.preventDefault()}
      >
        <span className="switch-note-dot" style={{ background: to.color }} />
        <span className="switch-note-text">
          Now in <strong>{to.name}</strong>
        </span>
        {from && (
          <button className="button ghost small" onClick={() => onBack(from.key)} aria-label={`Back to ${from.name}`} title={`Back to ${from.name} (⌘[)`}>
            Back <kbd>⌘[</kbd>
          </button>
        )}
        <button className="icon-button" onClick={() => onDone(true)} aria-label="Close">×</button>
      </div>
  );
}
