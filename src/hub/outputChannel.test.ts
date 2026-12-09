import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { Channel, SERIALIZE_TO_IPC_FN } from "@tauri-apps/api/core";
import { CHECKED_AGAINST, OutputChannel } from "./outputChannel";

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
    // What invoke itself calls when it sends the argument.
    expect(channel[SERIALIZE_TO_IPC_FN]()).toBe(tauri[SERIALIZE_TO_IPC_FN]().replace(String(tauri.id), String(channel.id)));
  });

  it("was checked against the Tauri versions the app pins", () => {
    const root = new URL("../../", import.meta.url);
    const pkg = JSON.parse(readFileSync(new URL("package.json", root), "utf8"));
    const cargo = readFileSync(new URL("src-tauri/Cargo.toml", root), "utf8");
    expect(pkg.dependencies["@tauri-apps/api"]).toBe(CHECKED_AGAINST.tauriApi);
    expect(cargo).toContain(`tauri = { version = "${CHECKED_AGAINST.tauri}"`);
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
