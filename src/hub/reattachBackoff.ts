import { GAP_TIMEOUT_MS } from "./outputChannel";

/** A lost message this long after the last one starts the count of lost messages over. */
export const GAP_QUIET_MS = 10 * 60_000;
/** The longest a terminal that keeps losing messages waits before attaching again. */
export const MAX_REATTACH_DELAY_MS = 5 * 60_000;

/** Lost messages in a row on one terminal, and when the last one was. */
export type GapRun = { count: number; at: number };

/**
 * When to attach again after a lost message at `now`: at once for the first,
 * then 5 s, 10 s and so on up to five minutes for each one that follows
 * within `GAP_QUIET_MS` of the last, so a delivery that keeps failing cannot
 * replay in a loop.
 */
export function nextReattach(previous: GapRun, now: number): { run: GapRun; delayMs: number } {
  const count = now - previous.at < GAP_QUIET_MS ? previous.count + 1 : 1;
  const delayMs = count === 1 ? 0 : Math.min(GAP_TIMEOUT_MS * 2 ** (count - 2), MAX_REATTACH_DELAY_MS);
  return { run: { count, at: now }, delayMs };
}
