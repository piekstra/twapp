import type { FeedDetail, FeedRecord, Run } from "./api";

/** How long an ended run stays in the status pill. The panel lists it for
 * the half hour the backend keeps it. */
export const PILL_FRESH_MS = 3 * 60_000;

export function runLabel(run: Run): string {
  return run.description || run.command.split("\n")[0] || "command";
}

export function isRunning(run: Run): boolean {
  return run.state === "running";
}

/** The runs the status pill shows, the one it leads with first: running ones
 * (those waiting on the user first) newest first, then those that ended in
 * the last few minutes, failures first. */
export function pillRuns(runs: Run[] | undefined, now: number): Run[] {
  const list = runs ?? [];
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

/** Stages the Running section shows per feed at most. */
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

/** The host a feed's URL opens, or null when it is not an http(s) URL and
 * must not be opened. The program picks the label, so the host is shown
 * beside it. */
export function linkHost(url: string): string | null {
  try {
    const u = new URL(url);
    return u.protocol === "https:" || u.protocol === "http:" ? u.host : null;
  } catch {
    return null;
  }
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
