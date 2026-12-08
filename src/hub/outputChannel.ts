import { SERIALIZE_TO_IPC_FN, transformCallback } from "@tauri-apps/api/core";

/** How long later output may wait on a message that has not arrived before the terminal gives up on it. */
export const GAP_TIMEOUT_MS = 5000;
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

type TauriWindow = Window & { __TAURI_INTERNALS__?: { unregisterCallback?: (id: number) => void } };

/** What Tauri's backend sends a channel: each message with its place in the order, then an end mark. */
type Delivery = { index: number; message: unknown } | { index: number; end: true };

/**
 * The receiving end of a terminal's output channel, in place of Tauri's
 * `Channel`. It speaks Tauri's channel protocol (the delivery shape, the
 * `__CHANNEL__:<id>` argument and the callback registry), which is not public
 * API: `tauri` in `src-tauri/Cargo.toml` and `@tauri-apps/api` in
 * `package.json` are pinned to exact versions for this. Tauri numbers every message and delivers in that order, and its
 * `Channel` holds all later output until a missing message arrives. A large
 * message is fetched by the page in a second request that the backend
 * answers only once, so a fetch that fails after that answer loses the
 * message, and the terminal showed nothing more while its keys still went out.
 * This receiver keeps the same order but reports a gap that outlasts
 * `gapMs`, so the terminal can attach again and replay what it missed.
 */
function isDelivery(value: unknown): value is Delivery {
  if (typeof value !== "object" || value === null) return false;
  const v = value as Record<string, unknown>;
  return typeof v.index === "number" && ("message" in v || v.end === true);
}

export class OutputChannel {
  readonly id: number;
  private next = 0;
  private pending = new Map<number, unknown>();
  private gapTimer: ReturnType<typeof setTimeout> | null = null;
  private closed = false;
  private endAt: number | null = null;
  private warned = false;

  constructor(
    private readonly onMessage: (message: unknown) => void,
    private readonly onGap: (missing: number, waiting: number) => void,
    private readonly gapMs = GAP_TIMEOUT_MS,
  ) {
    this.id = transformCallback((delivery: Delivery) => this.receive(delivery));
  }

  private receive(delivery: Delivery) {
    if (!isDelivery(delivery)) {
      // A shape this receiver does not know: deliver as it comes rather than
      // treat every message as out of order.
      if (!this.warned) {
        this.warned = true;
        // The shape only: the content is terminal output, which may hold secrets.
        const shape = typeof delivery === "object" && delivery ? Object.keys(delivery).join(",") : typeof delivery;
        console.error(`terminal output arrived in an unknown shape (${shape}); delivering it unordered`);
      }
      if (!this.closed) this.onMessage((delivery as { message?: unknown })?.message ?? delivery);
      return;
    }
    if ("end" in delivery) {
      // The backend dropped the channel after sending `index` messages.
      this.endAt = delivery.index;
      if (this.closed || this.next >= this.endAt) this.finish();
      return;
    }
    if (this.closed || delivery.index < this.next) return;
    if (delivery.index !== this.next) {
      this.pending.set(delivery.index, delivery.message);
      if (!this.gapTimer) this.armTimer();
      return;
    }
    this.onMessage(delivery.message);
    this.next += 1;
    while (this.pending.has(this.next)) {
      const message = this.pending.get(this.next);
      this.pending.delete(this.next);
      this.onMessage(message);
      this.next += 1;
    }
    if (this.pending.size === 0) this.clearTimer();
    if (this.endAt !== null && this.next >= this.endAt) this.finish();
  }

  private finish() {
    this.close();
    (window as TauriWindow).__TAURI_INTERNALS__?.unregisterCallback?.(this.id);
  }

  private armTimer() {
    const waitingFor = this.next;
    this.gapTimer = setTimeout(() => this.giveUp(waitingFor), this.gapMs);
  }

  /** Called `gapMs` after a gap opened at `waitingFor`. A gap that moved on
   * since (a slow message that did arrive) gets its own full wait. */
  private giveUp(waitingFor: number) {
    this.gapTimer = null;
    if (this.closed || this.pending.size === 0) return;
    if (this.next !== waitingFor) {
      this.armTimer();
      return;
    }
    const waiting = this.pending.size;
    const missing = this.next;
    this.close();
    this.onGap(missing, waiting);
  }

  /** Stop delivering: later messages are dropped. */
  close() {
    this.closed = true;
    this.pending.clear();
    this.clearTimer();
  }

  private clearTimer() {
    if (this.gapTimer) clearTimeout(this.gapTimer);
    this.gapTimer = null;
  }

  [SERIALIZE_TO_IPC_FN]() {
    return `__CHANNEL__:${this.id}`;
  }

  toJSON() {
    return `__CHANNEL__:${this.id}`;
  }
}
