import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { AskRow, KIND_NAMES } from "./AskList";
import { ARM_MS, cardIndex, cardItems, checkLine, isOlder, loadAside, saveAside } from "./cardItems";
import { hubApi, type AskCheckView, type SessionView } from "./api";

/** Asks the card to open and take the keyboard. */
export const OPEN_ASKS_EVENT = "twapp:open-asks";

/** Whether a click came from the mouse or trackpad. One from the keyboard
 * cannot be meant for something else: a new item takes the focus off the
 * button that had it. */
const byPointer = (e: React.MouseEvent) => e.detail > 0;

/** Whether `token` has been on screen for `ARM_MS`. */
function useArmed(token: string | null): boolean {
  const [armed, setArmed] = useState<string | null>(null);
  useEffect(() => {
    setArmed(null);
    if (token === null) return;
    const timer = setTimeout(() => setArmed(token), ARM_MS);
    return () => clearTimeout(timer);
  }, [token]);
  return token !== null && armed === token;
}

/** The check of old asks: how far it is, or how it ended. */
function CheckLine({ check }: { check: AskCheckView }) {
  return (
    <div className="ask-check">
      <div className="ask-check-line">
        <span className="ask-check-text">{checkLine(check)}</span>
        {check.running ? (
          <button className="button ghost small" onClick={() => hubApi.checkAsksStop().catch(console.error)} title="Ask no further session; the one being asked finishes">Stop</button>
        ) : (
          <button className="button ghost small" aria-label="Close the result" onClick={() => hubApi.checkAsksDismiss().catch(console.error)}>Close</button>
        )}
      </div>
      {!check.running && check.failed.map((f) => (
        <div key={f.key} className="ask-note">{f.name}: {f.error}</div>
      ))}
    </div>
  );
}

/**
 * What waits on the user, over whichever session is open: one item at a time,
 * with a way through the others. It appears when something new waits, and
 * Later folds it to a count. It takes the keyboard only from `⌘⇧A` or a click
 * into its text field.
 */
export default function AskCard({ sessions, check, viewing, now, onSelect, onPreview, onLeave, note }: {
  sessions: SessionView[];
  check: AskCheckView | null;
  /** The session whose agent is on screen. */
  viewing: string | null;
  now: number;
  onSelect: (key: string) => void;
  onPreview: (path: string, session: string) => void;
  /** Give the keyboard back to the terminal. */
  onLeave: () => void;
  /** Shown under the card, in the same corner, so the card does not move. */
  note?: React.ReactNode;
}) {
  const [aside, setAside] = useState(loadAside);
  const [opened, setOpened] = useState(false);
  const [at, setAt] = useState<{ id: string | null; index: number }>({ id: null, index: 0 });
  const ref = useRef<HTMLDivElement>(null);
  const all = cardItems(sessions, aside, viewing, now);
  const current = all.filter((i) => !isOlder(i, now));
  const older = all.filter((i) => isOlder(i, now));
  const fresh = current.filter((i) => !aside.has(i.id));
  // Going through the older ones, which happens only when asked for.
  const [browsing, setBrowsing] = useState(false);
  const inOlder = browsing && older.length > 0;
  const items = inOlder ? older : current;
  const shown = items.length > 0 && (inOlder || opened || fresh.length > 0);
  const index = cardIndex(items, at.id, at.index);
  const item = shown ? items[index] : undefined;
  const token = item ? `${item.id} ${item.version}` : null;
  const cardArmed = useArmed(shown ? "card" : null);
  const itemArmed = useArmed(token);

  // Keeps its place when the list changes under it; opens on what is new.
  useEffect(() => {
    setAt((a) => (item ? (a.id === item.id && a.index === index ? a : { id: item.id, index }) : a.id === null && a.index === 0 ? a : { id: null, index: 0 }));
  }, [item?.id, index]);

  // The keyboard was in the card when its item changed or the card went: the
  // focused element went with it. It stays on the card while there is one,
  // and goes back to the terminal only after the user's own act here, so a
  // half-typed answer to an item answered elsewhere is not typed there.
  const focused = useRef(false);
  const acted = useRef(false);
  useEffect(() => {
    if (!focused.current) return;
    if (token) {
      if (!ref.current?.contains(document.activeElement)) ref.current?.focus();
    } else {
      focused.current = false;
      if (acted.current) onLeave();
    }
    acted.current = false;
  }, [token]);

  const [wanted, setWanted] = useState(0);
  const onlyOlder = useRef(false);
  onlyOlder.current = current.length === 0;
  useEffect(() => {
    const open = () => {
      if (onlyOlder.current) setBrowsing(true);
      else setOpened(true);
      setWanted((n) => n + 1);
    };
    window.addEventListener(OPEN_ASKS_EVENT, open);
    return () => window.removeEventListener(OPEN_ASKS_EVENT, open);
  }, []);
  // Before the card is painted: the next key must not go to the terminal.
  useLayoutEffect(() => {
    if (wanted) ref.current?.focus();
  }, [wanted]);

  // Said once when something new waits; never by moving the focus.
  const [said, setSaid] = useState("");
  const known = useRef<Set<string>>(new Set());
  const ids = fresh.map((i) => i.id).join("\n");
  useEffect(() => {
    const news = fresh.filter((i) => !known.current.has(i.id));
    known.current = new Set(fresh.map((i) => i.id));
    if (news.length > 0) setSaid(news.length === 1 ? `${news[0].session.name} asks: ${news[0].ask.title}` : `${news.length} items wait for you`);
  }, [ids]);
  useEffect(() => {
    if (!said) return;
    const timer = setTimeout(() => setSaid(""), 5000);
    return () => clearTimeout(timer);
  }, [said]);

  const browse = (on: boolean) => {
    setBrowsing(on);
    setAt({ id: null, index: 0 });
  };
  const later = () => {
    acted.current = true;
    if (inOlder) {
      browse(false);
      return;
    }
    const all = new Set(items.map((i) => i.id));
    setAside(all);
    saveAside(all);
    setOpened(false);
  };
  const move = (by: number) => {
    const next = (index + by + items.length) % items.length;
    setAt({ id: items[next].id, index: next });
  };

  const [checkError, setCheckError] = useState<string | null>(null);
  const checkSessions = new Set(older.map((i) => i.session.key)).size;
  const startCheck = () => {
    setCheckError(null);
    hubApi.checkAsks(older.map((i) => ({ key: i.session.key, id: i.ask.id }))).catch((e) => setCheckError(String(e)));
  };

  // One pair of status lines for the card's whole life, whatever shows, so a
  // screen reader hears each change, and only the words.
  const status = (
    <>
      <span className="sr-only" role="status">{said}</span>
      <span className="sr-only" role="status">{check ? checkLine(check) : ""}</span>
    </>
  );
  if (!item) {
    return (
      <div className="ask-corner">
        {status}
        {items.length > 0 && <button className="ask-count" onMouseDown={(e) => e.preventDefault()} onClick={() => setOpened(true)} title="Show what waits on you (⌘⇧A)">
          {items.length} waiting on you
        </button>}
        {check && <div className="ask-card"><CheckLine check={check} /></div>}
        {note}
      </div>
    );
  }
  return (
    <div className="ask-corner">
      {status}
      <div
        ref={ref}
        className="ask-card"
        role="region"
        aria-label="Waiting on you"
        tabIndex={-1}
        onFocus={() => (focused.current = true)}
        onBlur={(e) => {
          // Null when the focused element was removed: the effect above decides.
          if (e.relatedTarget && !e.currentTarget.contains(e.relatedTarget as Node)) focused.current = false;
        }}
        onMouseDown={(e) => {
          // A press on the card leaves the keyboard in the terminal, except
          // in a text field and on text, which may be selected to copy.
          if (!(e.target as HTMLElement).closest("input, code, .ask-context, .ask-title")) e.preventDefault();
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            focused.current = false;
            onLeave();
          } else if ((e.key === "ArrowLeft" || e.key === "ArrowRight") && !(e.target instanceof HTMLInputElement)) {
            e.preventDefault();
            move(e.key === "ArrowLeft" ? -1 : 1);
          }
        }}
      >
        <div
          className="ask-card-head"
          onClickCapture={(e) => {
            if (!cardArmed && byPointer(e)) e.stopPropagation();
          }}
        >
          <span className="ask-card-from">
            <span className="ask-card-dot" style={{ background: item.session.color }} />
            <button className="link-button" onClick={() => onSelect(item.session.key)} title="Go to the session">{item.session.name}</button>
          </span>
          {items.length > 1 && (
            <span className="ask-card-steps">
              <button className="icon-button" onClick={() => move(-1)} aria-label="Previous">‹</button>
              <span>{index + 1} of {items.length}{inOlder ? " older" : ""}</span>
              <button className="icon-button" onClick={() => move(1)} aria-label="Next">›</button>
            </span>
          )}
          <button className="button ghost small" onClick={later} title={inOlder ? "Close the older ones; they stay open" : "Fold this to a count; it opens again when something new waits"}>
            {inOlder ? "Close" : "Later"}
          </button>
        </div>
        <div
          className={`ask-card-body${itemArmed ? "" : " arming"}`}
          onClickCapture={(e) => {
            if (itemArmed || !byPointer(e)) acted.current = true;
            else {
              e.preventDefault();
              e.stopPropagation();
            }
          }}
        >
          <div className="ask-card-kind">{item.ask.dialog ? "Permission" : KIND_NAMES[item.ask.kind]}</div>
          <AskRow key={token!} ask={item.ask} session={item.session} now={now} onSelect={onSelect} onPreview={onPreview} onAct={() => (acted.current = true)} compact />
          {inOlder && <div className="ask-note ask-card-older">Asked a while ago, or by a session that is suspended: it may be settled already.</div>}
          {inOlder && !check?.running && (
            <div className="ask-check-start">
              <button className="button small" onClick={startCheck} aria-describedby="ask-check-what" title="Asks each session, one at a time, whether its items still stand. It drops them with a reason, or says that they stand, which brings them back to the card. Suspended sessions are woken for it and suspended again.">
                Check these
              </button>
              <span className="ask-note" id="ask-check-what">{checkSessions === 1 ? "Asks its session, for one turn" : `Asks ${checkSessions} sessions, one turn each`}</span>
            </div>
          )}
          {checkError && <div className="blocker-error" role="alert">{checkError}</div>}
          {!inOlder && older.length > 0 && (
            <button className="link-button ask-card-older" onClick={() => browse(true)} title="Asked over a week ago, or by a suspended session">
              {older.length} older
            </button>
          )}
        </div>
        {check && <CheckLine check={check} />}
      </div>
      {note}
    </div>
  );
}
