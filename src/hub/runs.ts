import type { FeedDetail, FeedRecord, Run } from "./api";
import { commandLabel, stripSetup } from "./commandLabel";
import { clockLabel, sleepLoop } from "./waits";

/** How long an ended run stays in the status pill. The panel lists it for
 * the half hour the backend keeps it. */
export const PILL_FRESH_MS = 3 * 60_000;

/** The agent's description, else what a sleep loop waits for or goes on to
 * do, else the command without its setup. */
export function runLabel(run: Run, now: number): string {
  if (run.description) return run.description;
  const loop = sleepLoop(run);
  if (loop && isRunning(run)) {
    if (loop.until == null) return `Wait until ${loop.condition}`;
    if (now < loop.until) return `Wait until ${clockLabel(loop.until, now)}`;
  }
  return commandLabel(loop?.then || run.command);
}

/** Whether a run sleeps until a time that has not come. After it, whatever
 * the command goes on to do is work. */
function waitsForTime(run: Run, now: number): boolean {
  const until = sleepLoop(run)?.until;
  return until != null && now < until;
}

export function isRunning(run: Run): boolean {
  return run.state === "running";
}

/** Commands that only wait for something to happen. */
const WAITING_COMMAND = /^(?:twapp (?:decision|action|blocker) wait|twapp (?:decision|action) add\b.*\s--wait\b|slck (?:--profile \S+ )?watch (?:wait|listen))\b/;
const WAITING_WORDS = /^(?:wait(?:ing)? for|watch(?:ing)?)\b(?!.*\buntil\b)/i;

/**
 * Whether a run waits for something to happen rather than working towards an
 * end: a monitor, a known waiting command, or a background command whose
 * description says so and names no end ("until"), or one that sleeps until a
 * time, which nothing can hurry or fail. A run that reports progress, or waits on the user, is
 * work whatever it is called. How long it has run says nothing: a build may
 * be long too.
 */
export function isWatcher(run: Run, now: number): boolean {
  if (run.waiting || run.progress != null || run.feed) return false;
  if (run.kind === "monitor") return true;
  return run.kind === "shell" && run.background && (WAITING_COMMAND.test(stripSetup(run.command)) || WAITING_WORDS.test(run.description ?? "") || (isRunning(run) && waitsForTime(run, now)));
}

/** The watchers running now. */
export function watchers(runs: Run[] | undefined, now: number): Run[] {
  return (runs ?? []).filter((r) => isRunning(r) && isWatcher(r, now));
}

/** The runs shown as work: all but watchers, and a watcher that failed. One
 * that ended otherwise clears quietly: what it waited for came, and the
 * agent took it up. */
export function workRuns(runs: Run[] | undefined, now: number): Run[] {
  return (runs ?? []).filter((r) => r.state === "failed" || !isWatcher(r, now));
}

/** What a watcher waits for: its label without "Wait for the next". */
export function watchedLabel(run: Run, now: number): string {
  return runLabel(run, now).replace(/^wait (?=until )/i, "").replace(/^(?:wait(?:ing)? for|watch(?:ing)?(?: for)?)\s+(?:the (?:next )?)?/i, "") || runLabel(run, now);
}

/** "since 7:35 AM", with the day when that was not today; "watching" when
 * its start is not known. */
export function sinceClock(run: Run, now: number): string {
  const at = new Date(run.started_at);
  if (Number.isNaN(at.getTime())) return "watching";
  const time = at.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  if (at.toDateString() === new Date(now).toDateString()) return `since ${time}`;
  return `since ${at.toLocaleDateString([], { month: "short", day: "numeric" })}, ${time}`;
}

/** The runs the status pill shows, the one it leads with first: running ones
 * (those waiting on the user first) newest first, then those that ended in
 * the last few minutes, failures first. Watchers are not among them. */
export function pillRuns(runs: Run[] | undefined, now: number): Run[] {
  const list = workRuns(runs, now);
  const running = list
    .filter(isRunning)
    .sort((a, b) => Number(!!b.waiting) - Number(!!a.waiting) || b.started_at.localeCompare(a.started_at));
  const fresh = list
    .filter((r) => !isRunning(r) && now - Date.parse(r.ended_at ?? r.started_at) < PILL_FRESH_MS)
    .sort((a, b) => Number(b.state === "failed") - Number(a.state === "failed") || (b.ended_at ?? "").localeCompare(a.ended_at ?? ""));
  return [...running, ...fresh];
}

/** "45s", "6m 12s", "1h 4m". */
export function spanLabel(ms: number): string {
  const secs = Math.max(0, Math.floor(ms / 1000));
  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);
  if (mins < 60) return secs % 60 ? `${mins}m ${secs % 60}s` : `${mins}m`;
  const hours = Math.floor(mins / 60);
  return mins % 60 ? `${hours}h ${mins % 60}m` : `${hours}h`;
}

/** How long a run has run, or ran. */
export function runSpan(run: Run, now: number): string {
  const start = Date.parse(run.started_at);
  const end = run.ended_at ? Date.parse(run.ended_at) : now;
  if (Number.isNaN(start) || Number.isNaN(end)) return "";
  return spanLabel(end - start);
}

const WAITING: Record<string, string> = {
  permission: "waits on your approval",
  question: "waits on your answer",
  auth: "waits on a login",
};

/** The run's state in words: "running", "exit 1", "stopped". */
export function runStateLabel(run: Run): string {
  switch (run.state) {
    case "running":
      if (run.waiting) return WAITING[run.waiting] ?? "waits on you";
      if (run.progress != null) return `${run.progress}%`;
      return run.background || run.kind === "program" ? "running" : "running now";
    case "done":
      return run.kind === "monitor" ? "ended" : "done";
    case "failed":
      if (run.kind === "program") return "error";
      return run.exit_code === null ? "failed" : `exit ${run.exit_code}`;
    case "stopped":
      return "stopped";
  }
}

/** What a run most recently said: a monitor's latest event, else the last
 * line its output file holds, when that was read. */
export function lastWords(run: Run, outputs: Record<string, string> | undefined): string | null {
  return run.last_event ?? outputs?.[run.id] ?? null;
}

/** How a run stands for announcing: its state, or what it waits on. */
function heard(run: Run): string {
  return isRunning(run) && run.waiting ? `waiting:${run.waiting}` : run.state;
}

/**
 * The runs a screen reader is told about since the last reading, and the
 * reading to keep: a run that ended, and one that started waiting on the
 * user (including one first seen waiting). A run that goes back to work,
 * or does not change, is not said again.
 */
export function announceChanges(prev: Map<string, string>, runs: Run[]): { said: Run[]; next: Map<string, string> } {
  const said = runs.filter((r) => {
    const before = prev.get(r.id);
    if (before === undefined) return isRunning(r) && !!r.waiting;
    const wasLive = before === "running" || before.startsWith("waiting:");
    return wasLive && before !== heard(r) && (!isRunning(r) || !!r.waiting);
  });
  return { said, next: new Map(runs.map((r) => [r.id, heard(r)])) };
}

/** Stages a run in the details shows per feed at most. */
export const FEED_STAGES = 12;

const STAGE_GLYPH: Record<FeedRecord["state"], string> = {
  working: "●",
  blocked: "◆",
  done: "✓",
  error: "✕",
  idle: "○",
};

const STAGE_TONE: Record<FeedRecord["state"], string> = {
  working: "working",
  blocked: "waiting",
  done: "done",
  error: "error",
  idle: "quiet",
};

const STAGE_WORDS: Record<FeedRecord["state"], string> = {
  working: "working",
  blocked: "waits on you",
  done: "done",
  error: "failed",
  idle: "stopped",
};

export interface Stage {
  record: FeedRecord;
  /** How far under the shallowest record it sits. */
  depth: number;
  label: string;
  glyph: string;
  tone: string;
  /** Its state in words, for a screen reader. */
  said: string;
}

/** A record as a stage: its glyph and tone by state, and its title or the
 * last part of its id as its label. */
export function stage(record: FeedRecord, depth = 0): Stage {
  const blocked = record.state === "blocked" && record.kind ? WAITING[record.kind] : undefined;
  return {
    record,
    depth,
    label: record.title ?? record.id?.split("/").pop() ?? "",
    glyph: STAGE_GLYPH[record.state] ?? "○",
    tone: STAGE_TONE[record.state] ?? "quiet",
    said: blocked ?? STAGE_WORDS[record.state] ?? record.state,
  };
}

/** A feed's records as stages, in the order the backend sends them (each
 * under its parent), indented by their place in the id. */
export function feedStages(feed: FeedDetail): Stage[] {
  const depth = (r: FeedRecord) => (r.id ?? "").split("/").length;
  const top = Math.min(...feed.records.map(depth));
  return feed.records.map((r) => stage(r, depth(r) - top));
}

/** The program a feed came from, with its version. */
export function feedProgram(feed: FeedDetail): string {
  return feed.version ? `${feed.app} ${feed.version}` : feed.app;
}

/** What the feed's condition says about its run, when its state alone does
 * not: it stopped without reporting how it ended, or cannot be checked. */
export function feedConditionLabel(feed: FeedDetail): string | null {
  switch (feed.condition) {
    case "lost":
      return "stopped without reporting how it ended";
    case "unknown":
      return "ran where it cannot be checked from here";
    default:
      return null;
  }
}

/** A run a feed run started, as one stage: its root record, or how it
 * ended. */
export function childStage(feed: FeedDetail): Stage {
  const state = feed.root?.state ?? (feed.end?.state as FeedRecord["state"] | undefined) ?? (feed.condition === "running" ? "working" : "idle");
  return stage({
    id: null,
    title: feed.title ?? feed.app,
    state,
    kind: feed.root?.kind ?? feed.end?.kind ?? null,
    progress: feed.root?.progress ?? null,
    msg: feed.root?.msg ?? feed.end?.msg ?? null,
  });
}

/** The runs the details' Running section lists: work going now. */
export function runningWork(runs: Run[] | undefined, now: number): Run[] {
  return workRuns(runs, now).filter(isRunning);
}

/** Whether the details' Running section shows the runs open: it is open, the
 * sidebar is shown, and something runs (with nothing running it is not drawn).
 * The status pill hides its capsule then, since the section lists the same. */
export function panelListsRuns(runs: Run[] | undefined, now: number, sectionOpen: boolean, sidebarShown: boolean): boolean {
  return sectionOpen && sidebarShown && runningWork(runs, now).length > 0;
}
