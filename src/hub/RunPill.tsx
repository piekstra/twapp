import { useEffect, useRef, useState } from "react";
import type { Run } from "./api";
import { isRunning, lastWords, pillRuns, runLabel, runSpan, runStateLabel } from "./runs";

/** Re-renders every `every` ms while `on`, for times that count up. */
function useTick(on: boolean, every: number) {
  const [, setTick] = useState(0);
  useEffect(() => {
    if (!on) return;
    const id = setInterval(() => setTick((t) => t + 1), every);
    return () => clearInterval(id);
  }, [on, every]);
}

function tone(run: Run): string {
  switch (run.state) {
    case "running":
      return run.waiting ? "waiting" : "working";
    case "failed":
      return "error";
    case "done":
      return "done";
    case "stopped":
      return "quiet";
  }
}

/** One run: what it is, how it stands, its command and what it last said. */
export function RunRow({ run, outputs, now }: { run: Run; outputs?: Record<string, string>; now: number }) {
  const words = lastWords(run, outputs);
  const kind = run.kind === "monitor" ? "monitor" : run.kind === "program" ? "shell tab" : run.background ? "background" : null;
  // A program says how far it is or what it waits on; show that while it runs.
  const told = isRunning(run) && (run.waiting || run.progress != null);
  return (
    <li className={`run-row tone-${tone(run)}`}>
      <span className="run-dot" aria-hidden="true" />
      <span className="run-label" title={runLabel(run)}>
        {runLabel(run)}
      </span>
      <span className="run-meta">
        {isRunning(run) && !told ? runSpan(run, now) : `${runStateLabel(run)} · ${runSpan(run, now)}`}
      </span>
      {(kind || run.description) && (
        <span className="run-detail">
          {kind && <span className="run-kind">{kind}</span>}
          {run.description && (
            <code className="run-command" title={run.command}>
              {run.command}
            </code>
          )}
        </span>
      )}
      {words && (
        <code className="run-words" title={words}>
          {words}
        </code>
      )}
    </li>
  );
}

/**
 * The status pill over the terminal's top-right corner: a capsule naming the
 * run that matters most, which opens in place into every run the pill holds.
 * It shows while a run is going or ended in the last few minutes.
 */
export default function RunPill({
  runs,
  outputs,
  onLeave,
}: {
  runs: Run[] | undefined;
  outputs?: Record<string, string>;
  /** Give the keyboard back to the terminal. */
  onLeave: () => void;
}) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const now = Date.now();
  const shown = pillRuns(runs, now);
  const running = shown.some(isRunning);
  // Seconds while something runs; otherwise often enough to drop ended runs.
  useTick(shown.length > 0, running ? 1000 : 15000);

  // A run that ends, or starts waiting on the user, is said once to a
  // screen reader, not every tick.
  const [said, setSaid] = useState("");
  const states = useRef(new Map<string, string>());
  useEffect(() => {
    const key = (r: Run) => (isRunning(r) && r.waiting ? `waiting:${r.waiting}` : r.state);
    const changed = (runs ?? []).filter((r) => {
      const before = states.current.get(r.id);
      if (before === undefined) return isRunning(r) && !!r.waiting;
      return before !== key(r) && (before === "running" || before.startsWith("waiting:")) && (!isRunning(r) || !!r.waiting);
    });
    states.current = new Map((runs ?? []).map((r) => [r.id, key(r)]));
    if (changed.length > 0) setSaid(changed.map((r) => `${runLabel(r)}: ${runStateLabel(r)}`).join(". "));
  }, [runs]);
  // Cleared once said, so nothing repeats it later.
  useEffect(() => {
    if (!said) return;
    const id = setTimeout(() => setSaid(""), 5000);
    return () => clearTimeout(id);
  }, [said]);
  // Whether the keyboard is on the pill, kept while it is mounted: once it
  // goes away its element is gone too.
  const focused = useRef(false);

  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", away);
    return () => document.removeEventListener("mousedown", away);
  }, [open]);
  const empty = shown.length === 0;
  useEffect(() => {
    if (!empty) return;
    setOpen(false);
    // The pill went away under the keyboard.
    if (focused.current) {
      focused.current = false;
      onLeave();
    }
  }, [empty]);

  const close = () => {
    setOpen(false);
    onLeave();
  };

  // One status line for the pill's whole life, so a screen reader hears each
  // end once whether the pill shows or not.
  const status = (
    <span className="sr-only" role="status">
      {said}
    </span>
  );
  if (empty) return status;
  const lead = shown[0];
  const others = shown.length - 1;
  const runningCount = shown.filter(isRunning).length;
  return (
    <>
      {status}
      <div
        ref={ref}
        className={`run-pill tone-${tone(lead)}${open ? " open" : ""}`}
        onFocus={() => (focused.current = true)}
        onBlur={(e) => {
          if (!e.currentTarget.contains(e.relatedTarget as Node | null)) focused.current = false;
        }}
        onKeyDown={(e) => {
          // Escape here closes the card; it never reaches the terminal.
          if (e.key === "Escape" && open) {
            e.stopPropagation();
            close();
          }
        }}
      >
        <button
          className="run-pill-head"
          onClick={() => (open ? close() : setOpen(true))}
          aria-expanded={open}
          aria-label={[runLabel(lead), runStateLabel(lead), others > 0 && `${others} more`, runSpan(lead, now)].filter(Boolean).join(", ")}
          title={runningCount > 0 ? `${runningCount} command${runningCount === 1 ? "" : "s"} running` : "Commands that ended just now"}
        >
          <span className="run-dot" aria-hidden="true" />
          <span className="run-pill-label">{runLabel(lead)}</span>
          {others > 0 && <span className="run-pill-more">+{others}</span>}
          <span className="run-pill-time">{isRunning(lead) && !lead.waiting ? runSpan(lead, now) : runStateLabel(lead)}</span>
        </button>
        <div className={`run-pill-bar${isRunning(lead) && !lead.waiting ? " moving" : ""}`} aria-hidden="true" />
        {open && (
          <ul className="run-list run-pill-card">
            {shown.map((r) => (
              <RunRow key={r.id} run={r} outputs={outputs} now={now} />
            ))}
          </ul>
        )}
      </div>
    </>
  );
}

/** The Running section of the session panel: every run the session lists,
 * running ones first, then those that ended in the last half hour. */
export function RunsSection({ runs, outputs }: { runs: Run[] | undefined; outputs?: Record<string, string> }) {
  const [open, setOpen] = useState(true);
  const list = runs ?? [];
  const running = list.filter(isRunning).length;
  useTick(running > 0 && open, 1000);
  if (list.length === 0) return null;
  const now = Date.now();
  return (
    <section className={`runs-card${open ? "" : " collapsed"}`}>
      <button className="runs-head" onClick={() => setOpen(!open)} aria-expanded={open}>
        <svg className={`section-chevron${open ? " open" : ""}`} width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <path d="M3.5 2l3 3-3 3" />
        </svg>
        <span className="eyebrow">Running</span>
        <span className="runs-count">{running > 0 ? `${running} running` : `${list.length} ended lately`}</span>
      </button>
      {open && (
        <ul className="run-list">
          {list.map((r) => (
            <RunRow key={r.id} run={r} outputs={outputs} now={now} />
          ))}
        </ul>
      )}
    </section>
  );
}
