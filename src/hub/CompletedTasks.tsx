import { useRef, useState } from "react";
import { sinceLabel, type CompletedTask } from "./api";
import Linkify from "./Linkify";

/** How far back the sidebar lists completed quick tasks. */
const SHOWN_DAYS = 7;
const SHOWN_MAX = 10;
const FOLD_KEY = "twapp-done-folded";

/** The quick tasks the sidebar lists: archived in the last week, newest first. */
export function recentlyCompleted(tasks: CompletedTask[], now: number): CompletedTask[] {
  const cutoff = now - SHOWN_DAYS * 24 * 3600 * 1000;
  return tasks.filter((t) => Date.parse(t.archived_at) >= cutoff).slice(0, SHOWN_MAX);
}

/** A quick task's mark: a bolt while it works, a check once marked done. */
export function QuickMark({ done }: { done: boolean }) {
  return (
    <span
      className={`quick-mark${done ? " done" : ""}`}
      title={done ? "Quick task, done: archived when you leave it" : "Quick task: archives itself when the work is done"}
      aria-label={done ? "Quick task, done" : "Quick task"}
      role="img"
    >
      <svg width="10" height="10" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        {done ? <path d="M3 8.5l3.2 3L13 4.5" /> : <path d="M9 1.5L3.5 9H8l-1 5.5L12.5 7H8z" />}
      </svg>
    </span>
  );
}

/**
 * Quick tasks the window archived once done, listed under the lanes so a
 * task that leaves the list can still be found, read and reopened.
 */
export default function CompletedTasks({
  tasks,
  now,
  onReopen,
}: {
  tasks: CompletedTask[];
  now: number;
  onReopen: (key: string) => Promise<void>;
}) {
  const [folded, setFolded] = useState(() => {
    try {
      return localStorage.getItem(FOLD_KEY) === "1";
    } catch {
      return false;
    }
  });
  const [open, setOpen] = useState<string | null>(null);
  const [reopening, setReopening] = useState<string | null>(null);
  const [error, setError] = useState<{ key: string; message: string } | null>(null);
  const headRef = useRef<HTMLButtonElement>(null);
  const shown = recentlyCompleted(tasks, now);
  if (shown.length === 0) return null;

  const toggle = () =>
    setFolded((prev) => {
      try {
        localStorage.setItem(FOLD_KEY, prev ? "0" : "1");
      } catch {
        // Folding still works for this visit.
      }
      return !prev;
    });
  const reopen = async (key: string) => {
    setReopening(key);
    setError(null);
    try {
      await onReopen(key);
      // The row and its button go with the task; the window shows the
      // reopened session, and focus that fell with the row goes to Done.
      requestAnimationFrame(() => {
        if (document.activeElement === document.body) headRef.current?.focus();
      });
    } catch (e) {
      setError({ key, message: String(e) });
    } finally {
      setReopening(null);
    }
  };

  return (
    <div className="lane lane-done">
      <div className="lane-head-row">
        <button className="lane-head" onClick={toggle} aria-expanded={!folded} ref={headRef}>
          <svg className={`section-chevron${folded ? "" : " open"}`} width="9" height="9" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
            <path d="M3.5 2l3 3-3 3" />
          </svg>
          <span className="lane-title" title="Quick tasks archived once done, from the last week">
            Done
          </span>
          <span className="count">{shown.length}</span>
        </button>
      </div>
      {!folded &&
        shown.map((t) => {
          const expanded = open === t.key;
          return (
            <div key={t.key} className={`done-row${expanded ? " expanded" : ""}`}>
              <button
                className="done-row-head"
                onClick={() => setOpen(expanded ? null : t.key)}
                aria-expanded={expanded}
                title={expanded ? undefined : t.summary}
              >
                <QuickMark done />
                <span className="done-name">{t.name}</span>
                <span className="rail-since">{sinceLabel(t.archived_at, now)}</span>
              </button>
              <div className={`done-summary${expanded ? "" : " one-line"}`}>{expanded ? <Linkify text={t.summary} /> : t.summary}</div>
              {expanded && t.archive_error && (
                <div className="done-copy-failed">
                  Its conversation was not copied ({t.archive_error}). Reopen resumes it while the harness still keeps it.
                </div>
              )}
              {expanded && (
                <div className="done-actions">
                  <button className="button ghost small" onClick={() => reopen(t.key)} disabled={reopening !== null || !!t.copying}>
                    {reopening === t.key ? "Reopening..." : "Reopen"}
                  </button>
                  <span className="done-hint">
                    {t.copying ? "Saving its conversation; Reopen is ready once it is saved." : "Starts its agent again on the same conversation."}
                  </span>
                </div>
              )}
              {error?.key === t.key && (
                <div className="inline-error" role="alert">
                  {error.message}
                </div>
              )}
            </div>
          );
        })}
    </div>
  );
}
