import type { Run } from "./api";

/** A shell loop that does nothing but sleep until something holds. */
export interface SleepLoop {
  /** The clock time it waits for, when that is all it waits for. */
  until: number | null;
  /** What it checks, as the command has it. */
  condition: string;
  /** What the command goes on to do, or "". */
  then: string;
}

const LOOP = /(?:^|[;&\n]\s*)(until|while)\s+(.+?)\s*[;\n]\s*do\s+sleep\s+[\d.]+[smh]?\s*;?\s*done\b\s*(?:&&|;|\n)?\s*/s;
const CLOCK = /^(!\s*)?\[\[?\s*"?\$\(\s*(?:TZ=UTC\s+)?date\s+(-u\s+)?["']?\+(%H%M|%H%M%S|%s)["']?\s*\)"?\s+-(ge|gt|lt|le)\s+"?(\d+)"?\s*\]\]?$/;

/** The sleep loop a command waits in, or null when it has none. */
export function sleepLoop(run: Pick<Run, "command" | "started_at">): SleepLoop | null {
  const loop = LOOP.exec(run.command);
  if (!loop) return null;
  const [all, word, condition] = loop;
  const then = run.command.slice(loop.index + all.length).trim();
  return { until: clockTime(word, condition, run), condition, then };
}

function clockTime(word: string, condition: string, run: Pick<Run, "command" | "started_at">): number | null {
  const m = CLOCK.exec(condition);
  if (!m) return null;
  const [, not, utcFlag, format, op, digits] = m;
  const utc = !!utcFlag || /TZ=UTC/.test(condition);
  // It must end when the time comes: until it is past, or while it is not.
  const past = (op === "ge" || op === "gt") !== !!not;
  if (past !== (word === "until")) return null;
  if (format === "%s") return Number(digits) * 1000;
  const at = new Date(run.started_at);
  if (Number.isNaN(at.getTime())) return null;
  // A clock without a date is compared as a number, so it means the day the
  // command began: at 23:50 the shell takes 0005 for long past, not tomorrow.
  const full = digits.padStart(format === "%H%M" ? 4 : 6, "0");
  const [h, min, s] = [full.slice(0, 2), full.slice(2, 4), full.slice(4, 6) || "0"].map(Number);
  if (h > 23 || min > 59 || s > 59) return null;
  return utc ? at.setUTCHours(h, min, s, 0) : at.setHours(h, min, s, 0);
}

/** "11:18 AM", with the day when that is not today. */
export function clockLabel(at: number, now: number): string {
  const d = new Date(at);
  const time = d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  if (d.toDateString() === new Date(now).toDateString()) return time;
  return `${d.toLocaleDateString([], { month: "short", day: "numeric" })}, ${time}`;
}
