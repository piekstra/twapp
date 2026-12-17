import { useEffect, useRef, useState } from "react";
import { type FeedDetail, type Run } from "./api";
import CopyButton from "./CopyButton";
import EyeIcon from "./EyeIcon";
import { FeedLink } from "./Linkify";
import {
  FEED_STAGES,
  announceChanges,
  childStage,
  feedConditionLabel,
  feedProgram,
  feedStages,
  isRunning,
  isWatcher,
  lastWords,
  pillRuns,
  runLabel,
  runSpan,
  runStateLabel,
  sinceClock,
  watchedLabel,
  watchers,
  workRuns,
  runningWork,
  panelListsRuns,
  type Stage,
} from "./runs";
import { commandLabel } from "./commandLabel";

/** Re-renders every `every` ms while `on`, for times that count up. */
function useTick(on: boolean, every: number) {
  const [, setTick] = useState(0);
  useEffect(() => {
    if (!on) return;
    const id = setInterval(() => setTick((t) => t + 1), every);
    return () => clearInterval(id);
  }, [on, every]);
}

function tone(run: Run, now: number): string {
  switch (run.state) {
    case "running":
      if (isWatcher(run, now)) return "quiet";
      return run.waiting ? "waiting" : "working";
    case "failed":
      return "error";
    case "done":
      return "done";
    case "stopped":
      return "quiet";
  }
}

function StageRow({ stage }: { stage: Stage }) {
  const { record } = stage;
  return (
    <li className={`feed-stage tone-${stage.tone}`} style={stage.depth > 0 ? { paddingLeft: stage.depth * 12 } : undefined}>
      <span className="feed-glyph" aria-hidden="true">
        {stage.glyph}
      </span>
      <span className="feed-stage-label" title={stage.label}>
        <span className="sr-only">{stage.said}: </span>
        {stage.label}
      </span>
      {record.msg && (
        <span className="feed-stage-msg" title={record.msg}>
          {record.msg}
        </span>
      )}
      {record.progress != null && <span className="feed-stage-progress">{record.progress}%</span>}
    </li>
  );
}


/** What a program reports in its status feed about a run: its stages, what
 * would unblock it, where to look, its warnings, and the runs it started. */
function FeedView({ feed, program }: { feed: FeedDetail; program: boolean }) {
  const stages = feedStages(feed);
  const condition = feedConditionLabel(feed);
  const notes = feed.notes.filter((n) => n.level !== "info");
  return (
    <div className="feed">
      {(program || condition) && (
        <div className="feed-head">
          {program && <span className="run-kind">{feedProgram(feed)}</span>}
          {condition && <span className="feed-condition">{condition}</span>}
        </div>
      )}
      {stages.length > 0 && (
        <ul className="feed-stages">
          {stages.slice(0, FEED_STAGES).map((s) => (
            <StageRow key={s.record.id} stage={s} />
          ))}
          {stages.length > FEED_STAGES && <li className="feed-more">{stages.length - FEED_STAGES} more</li>}
        </ul>
      )}
      {feed.actions.length > 0 && (
        <ul className="feed-actions">
          {feed.actions.map((a) => (
            <li key={`${a.record}:${a.label}`} className="feed-action">
              {a.url ? <FeedLink url={a.url} label={a.label} /> : <span className="feed-action-label">{a.label}</span>}
              {a.command && (
                <>
                  <code className="feed-command">{a.command}</code>
                  <CopyButton text={a.command} label={a.label} />
                </>
              )}
            </li>
          ))}
        </ul>
      )}
      {feed.links.length > 0 && (
        <div className="feed-links">
          {feed.links.map((l) => (
            <FeedLink key={`${l.record}:${l.rel}:${l.label}`} url={l.url} label={l.label} />
          ))}
        </div>
      )}
      {notes.map((n, i) => (
        <div key={i} className={`feed-note tone-${n.level === "error" ? "error" : "waiting"}`}>
          <span className="feed-glyph" aria-hidden="true">
            !
          </span>
          <span className="feed-note-msg">
            <span className="sr-only">{n.level === "error" ? "Error" : "Warning"}: </span>
            {n.msg}
          </span>
        </div>
      ))}
      {feed.children.map((c) => (
        <div key={c.run} className="feed-child">
          <ul className="feed-stages">
            <StageRow stage={childStage(c)} />
          </ul>
          <FeedView feed={c} program={false} />
        </div>
      ))}
    </div>
  );
}

/** One run: what it is, how it stands, its command and what it last said;
 * with `detail`, what its program reports in a status feed. */
export function RunRow({ run, outputs, now, detail = false }: { run: Run; outputs?: Record<string, string>; now: number; detail?: boolean }) {
  const words = lastWords(run, outputs);
  const label = runLabel(run, now);
  // The command is shown too when the label was not taken from it.
  const named = label !== commandLabel(run.command);
  const kind =
    run.kind === "monitor" ? "monitor" : run.kind === "program" ? "shell tab" : run.kind === "feed" ? "status feed" : run.background ? "background" : null;
  // A program says how far it is or what it waits on; show that while it runs.
  const told = isRunning(run) && (run.waiting || run.progress != null);
  return (
    <li className={`run-row tone-${tone(run, now)}`}>
      <span className="run-dot" aria-hidden="true" />
      <span className="run-label" title={named ? label : run.command}>
        {label}
      </span>
      <span className="run-meta">
        {isRunning(run) && isWatcher(run, now) ? sinceClock(run, now) : isRunning(run) && !told ? runSpan(run, now) : `${runStateLabel(run)} · ${runSpan(run, now)}`}
      </span>
      {(kind || named) && (
        <span className="run-detail">
          {kind && <span className="run-kind">{kind}</span>}
          {named && (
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
      {detail && run.feed && <FeedView feed={run.feed} program={run.kind !== "feed"} />}
    </li>
  );
}

/** The watchers in one line that opens into them; `after` sets it off from
 * the work above it. */
function Watchers({ watching, outputs, now, after }: { watching: Run[]; outputs?: Record<string, string>; now: number; after: boolean }) {
  const [open, setOpen] = useState(false);
  return (
    <div className={`watchers${after ? " after-runs" : ""}`}>
      <button className="watchers-head" onClick={() => setOpen(!open)} aria-expanded={open}>
        <EyeIcon />
        <span className="watchers-names" title={watching.map((r) => runLabel(r, now)).join("\n")}>
          Watching {watching.length}
          {!open && `: ${watching.map((r) => watchedLabel(r, now)).join(", ")}`}
        </span>
      </button>
      {open && (
        <ul className="run-list">
          {watching.map((r) => (
            <RunRow key={r.id} run={r} outputs={outputs} now={now} />
          ))}
        </ul>
      )}
    </div>
  );
}

/**
 * The status pill over the terminal's top-right corner: a capsule naming the
 * run that matters most, which opens in place into every run the pill holds.
 * It shows while a run is going or ended in the last few minutes. With only
 * watchers running it is a small eye and their number.
 */
export default function RunPill({
  runs,
  outputs,
  onLeave,
  sectionOpen,
  sidebarShown,
}: {
  runs: Run[] | undefined;
  outputs?: Record<string, string>;
  /** Give the keyboard back to the terminal. */
  onLeave: () => void;
  /** The details' Running section is open. */
  sectionOpen: boolean;
  /** The sidebar, with the details, is shown rather than thin. */
  sidebarShown: boolean;
}) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const now = Date.now();
  const shown = pillRuns(runs, now);
  const watching = watchers(runs, now);
  const running = shown.some(isRunning);
  // Seconds while something works; otherwise often enough to drop ended runs.
  useTick(shown.length > 0 || watching.length > 0, running ? 1000 : 15000);

  // A run that ends, or starts waiting on the user, is said once to a
  // screen reader, not every tick.
  const [said, setSaid] = useState("");
  const states = useRef(new Map<string, string>());
  useEffect(() => {
    const { said, next } = announceChanges(states.current, runs ?? []);
    states.current = next;
    // A watcher that ended well is not news: the agent took it up.
    const changed = workRuns(said, now);
    if (changed.length > 0) setSaid(changed.map((r) => `${runLabel(r, now)}: ${runStateLabel(r)}`).join(". "));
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
  // The open Running section lists the same runs while any runs, so the
  // capsule steps aside; its status line stays, so ends are still said.
  const inPanel = panelListsRuns(runs, now, sectionOpen, sidebarShown);
  const empty = (shown.length === 0 && watching.length === 0) || inPanel;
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
  const lead: Run | undefined = shown[0];
  // How far the lead says it is; a run that does not say has a still line.
  const known = lead && isRunning(lead) ? lead.progress : undefined;
  const watchingWords = `${watching.length} watching`;
  const others = shown.length - 1;
  const runningCount = shown.filter(isRunning).length;
  return (
    <>
      {status}
      <div
        ref={ref}
        className={`run-pill ${lead ? `tone-${tone(lead, now)}` : "tone-quiet watching"}${open ? " open" : ""}`}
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
          aria-label={lead ? [runLabel(lead, now), runStateLabel(lead), others > 0 && `${others} more`, runSpan(lead, now)].filter(Boolean).join(", ") : watchingWords}
          title={lead ? (runningCount > 0 ? `${runningCount} command${runningCount === 1 ? "" : "s"} running` : "Commands that ended just now") : `Watching: ${watching.map((r) => watchedLabel(r, now)).join(", ")}`}
        >
          {lead ? (
            <>
              <span className="run-dot" aria-hidden="true" />
              <span className="run-pill-label">{runLabel(lead, now)}</span>
              {others > 0 && <span className="run-pill-more">+{others}</span>}
              <span className="run-pill-time">{isRunning(lead) && !lead.waiting ? `${known != null ? `${known}% · ` : ""}${runSpan(lead, now)}` : runStateLabel(lead)}</span>
            </>
          ) : (
            <>
              <EyeIcon />
              <span>{open ? "Watching" : watching.length}</span>
            </>
          )}
        </button>
        {lead && known != null ? (
          <div className="run-pill-bar filling" aria-hidden="true">
            <span style={{ width: `${known}%` }} />
          </div>
        ) : (
          lead && <div className={`run-pill-bar${isRunning(lead) && !lead.waiting ? " running" : ""}`} aria-hidden="true" />
        )}
        {open && (
          <div className="run-pill-card">
            <ul className="run-list">
              {(lead ? shown : watching).map((r) => (
                <RunRow key={r.id} run={r} outputs={outputs} now={now} />
              ))}
            </ul>
            {lead && watching.length > 0 && <Watchers watching={watching} outputs={outputs} now={now} after />}
          </div>
        )}
      </div>
    </>
  );
}

/** What ended in the last half hour, in one line that opens into it. */
function EndedLately({ ended, outputs, now }: { ended: Run[]; outputs?: Record<string, string>; now: number }) {
  const [open, setOpen] = useState(false);
  const failed = ended.filter((r) => r.state === "failed").length;
  return (
    <div className="watchers">
      <button className="watchers-head" onClick={() => setOpen(!open)} aria-expanded={open}>
        <svg className="eye-icon" width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.1" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <circle cx="6" cy="6" r="4.6" />
          <path d="M6 3.4V6l1.7 1.2" />
        </svg>
        <span className="watchers-names">
          Ended lately {ended.length}
          {failed > 0 && <span className="ended-failed">, {failed} failed</span>}
        </span>
      </button>
      {open && (
        <ul className="run-list">
          {ended.map((r) => (
            <RunRow key={r.id} run={r} outputs={outputs} now={now} detail />
          ))}
        </ul>
      )}
    </div>
  );
}

/** The session panel's runs, each under what it is: Running holds only what
 * runs now (`runningWork`); what only watches, and what ended in the last half
 * hour, have a line of their own below it. Running is folded until opened, then
 * kept as the user left it: Hub holds `open`, which the pill reads too
 * (`panelListsRuns`). */
export function RunsSection({
  runs,
  outputs,
  open,
  onToggle,
}: {
  runs: Run[] | undefined;
  outputs?: Record<string, string>;
  open: boolean;
  onToggle: (open: boolean) => void;
}) {
  const now = Date.now();
  const toggle = () => onToggle(!open);
  const work = workRuns(runs, now);
  const running = runningWork(runs, now);
  const ended = work.filter((r) => !isRunning(r));
  const watching = watchers(runs, now);
  useTick(running.length > 0 && open, 1000);
  // A wait for a clock time becomes work when the time comes.
  useTick(watching.length > 0, 15000);
  return (
    <>
      {running.length > 0 && (
        <section className={`runs-card${open ? "" : " collapsed"}`}>
          <button className="runs-head" onClick={toggle} aria-expanded={open}>
            <svg className={`section-chevron${open ? " open" : ""}`} width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M3.5 2l3 3-3 3" />
            </svg>
            <span className="eyebrow">Running</span>
            <span className="runs-count">{running.length}</span>
          </button>
          {open && (
            <ul className="run-list">
              {running.map((r) => (
                <RunRow key={r.id} run={r} outputs={outputs} now={now} detail />
              ))}
            </ul>
          )}
        </section>
      )}
      {(watching.length > 0 || ended.length > 0) && (
        <div className="runs-quiet">
          {watching.length > 0 && <Watchers watching={watching} outputs={outputs} now={now} after={false} />}
          {ended.length > 0 && <EndedLately ended={ended} outputs={outputs} now={now} />}
        </div>
      )}
    </>
  );
}
