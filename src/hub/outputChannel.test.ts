import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Channel } from "@tauri-apps/api/core";
import { GAP_QUIET_MS, MAX_REATTACH_DELAY_MS, nextReattach, OutputChannel } from "./outputChannel";

// Stands in for Tauri's page-side callback registry; `send` delivers what the
// backend's channel would: `{ index, message }`, then `{ index, end: true }`.
let callbacks: Map<number, (delivery: unknown) => void>;
const send = (channel: OutputChannel, delivery: unknown) => callbacks.get(channel.id)?.(delivery);

beforeEach(() => {
  vi.useFakeTimers();
  callbacks = new Map();
  let next = 0;
  vi.stubGlobal("window", {
    __TAURI_INTERNALS__: {
      transformCallback: (cb: (delivery: unknown) => void) => {
        callbacks.set(++next, cb);
        return next;
      },
      unregisterCallback: (id: number) => callbacks.delete(id),
    },
  });
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function open(gapMs = 5000) {
  const got: unknown[] = [];
  const gaps: Array<[number, number]> = [];
  const channel = new OutputChannel((m) => got.push(m), (missing, waiting) => gaps.push([missing, waiting]), gapMs);
  return { channel, got, gaps };
}

describe("OutputChannel", () => {
  it("passes to the backend as Tauri's own Channel does", () => {
    const { channel } = open();
    const tauri = new Channel();
    expect(JSON.stringify({ channel })).toBe(JSON.stringify({ channel: tauri }).replace(String(tauri.id), String(channel.id)));
    expect(JSON.stringify({ channel })).toBe(`{"channel":"__CHANNEL__:${channel.id}"}`);
  });

  it("delivers a delivery of unknown shape as it comes, and says so once", () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const { channel, got, gaps } = open();
    send(channel, { position: 0, payload: "a" });
    send(channel, { position: 1, message: "b" });
    vi.advanceTimersByTime(10_000);
    expect(got).toEqual([{ position: 0, payload: "a" }, "b"]);
    expect(gaps).toEqual([]);
    expect(error).toHaveBeenCalledTimes(1);
  });

  it("delivers in the order sent, holding a message that arrives early", () => {
    const { channel, got, gaps } = open();
    send(channel, { index: 0, message: "a" });
    send(channel, { index: 2, message: "c" });
    expect(got).toEqual(["a"]);
    send(channel, { index: 1, message: "b" });
    expect(got).toEqual(["a", "b", "c"]);
    vi.advanceTimersByTime(10_000);
    expect(gaps).toEqual([]);
  });

  it("reports a message that never arrives and drops what comes after", () => {
    const { channel, got, gaps } = open();
    send(channel, { index: 0, message: "a" });
    send(channel, { index: 2, message: "c" });
    send(channel, { index: 3, message: "d" });
    vi.advanceTimersByTime(4_999);
    expect(gaps).toEqual([]);
    vi.advanceTimersByTime(1);
    expect(gaps).toEqual([[1, 2]]);
    send(channel, { index: 1, message: "b" });
    send(channel, { index: 4, message: "e" });
    expect(got).toEqual(["a"]);
  });

  it("gives a gap that moves on its own full wait", () => {
    const { channel, got, gaps } = open();
    send(channel, { index: 1, message: "b" });
    send(channel, { index: 3, message: "d" });
    vi.advanceTimersByTime(4_000);
    send(channel, { index: 0, message: "a" });
    expect(got).toEqual(["a", "b"]);
    vi.advanceTimersByTime(5_999);
    expect(gaps).toEqual([]);
    vi.advanceTimersByTime(1);
    expect(gaps).toEqual([[2, 1]]);
  });

  it("unregisters once every message before the end mark is delivered", () => {
    const { channel, got } = open();
    send(channel, { index: 0, message: "a" });
    send(channel, { index: 2, end: true });
    expect(callbacks.has(channel.id)).toBe(true);
    send(channel, { index: 1, message: "b" });
    expect(got).toEqual(["a", "b"]);
    expect(callbacks.has(channel.id)).toBe(false);
  });

  it("delivers nothing once closed, and unregisters at the end mark", () => {
    const { channel, got, gaps } = open();
    channel.close();
    send(channel, { index: 0, message: "a" });
    send(channel, { index: 2, message: "c" });
    vi.advanceTimersByTime(10_000);
    expect(got).toEqual([]);
    expect(gaps).toEqual([]);
    send(channel, { index: 3, end: true });
    expect(callbacks.has(channel.id)).toBe(false);
  });
});

describe("nextReattach", () => {
  const minute = 60_000;

  it("attaches at once after the first lost message, then waits longer each time", () => {
    let run = { count: 0, at: 0 };
    const delays: number[] = [];
    let now = 100 * minute;
    for (let i = 0; i < 9; i++) {
      const next = nextReattach(run, now);
      delays.push(next.delayMs);
      run = next.run;
      now += minute;
    }
    expect(delays).toEqual([0, 5_000, 10_000, 20_000, 40_000, 80_000, 160_000, MAX_REATTACH_DELAY_MS, MAX_REATTACH_DELAY_MS]);
    expect(run.count).toBe(9);
  });

  it("starts the count over after a quiet stretch", () => {
    const first = nextReattach({ count: 0, at: 0 }, 100 * minute);
    const second = nextReattach(first.run, 100 * minute + GAP_QUIET_MS - 1);
    expect(second.delayMs).toBe(5_000);
    const later = nextReattach(second.run, second.run.at + GAP_QUIET_MS);
    expect(later).toEqual({ run: { count: 1, at: second.run.at + GAP_QUIET_MS }, delayMs: 0 });
  });
});
