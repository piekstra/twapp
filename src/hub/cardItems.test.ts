import { beforeEach, expect, it, vi } from "vitest";
import type { Ask, SessionView } from "./api";
import { askWhere } from "./api";
import { cardIndex, cardItems, checkLine, isDue, isOlder, loadAside, saveAside } from "./cardItems";

const NOW = Date.parse("2026-12-28T12:00:00Z");
const ask = (id: string, kind: Ask["kind"], minutes: number, more: Partial<Ask> = {}): Ask =>
  ({ id, kind, title: id, status: "open", created_at: new Date(NOW - minutes * 60_000).toISOString(), ...more });
const session = (key: string, asks: Ask[], dialogs: Ask[] = []) => ({ key, name: key, asks, dialogs, status: { state: "your_turn" } }) as unknown as SessionView;
const ids = (sessions: SessionView[], aside: string[] = [], viewing: string | null = null) =>
  cardItems(sessions, new Set(aside), viewing, NOW).map((i) => i.id);

it("shows what waits on the user, approvals first, oldest first", () => {
  const sessions = [
    session("a", [ask("d-new", "decision", 1), ask("f", "followup", 90), ask("act", "action", 50)]),
    session("b", [ask("d-old", "decision", 30), ask("appr", "approval", 2), ask("later", "action", 60, { after: "after PR 12 merges" })]),
  ];
  expect(ids(sessions)).toEqual(["b:appr", "b:d-old", "a:d-new", "a:act"]);
  expect(ids(sessions, ["b:appr"])).toEqual(["b:d-old", "a:d-new", "a:act", "b:appr"]);
});

it("leaves an expired approval out", () => {
  const until = (minutes: number) => ({ expires_at: new Date(NOW + minutes * 60_000).toISOString() });
  expect(ids([session("a", [ask("over", "approval", 5, until(-1)), ask("live", "approval", 5, until(1))])])).toEqual(["a:live"]);
});

it("leaves a permission dialog to the session on screen", () => {
  const sessions = [session("a", [], [ask("dialog", "approval", 1, { dialog: true })])];
  expect(ids(sessions, [], "b")).toEqual(["a:dialog"]);
  expect(ids(sessions, [], "a")).toEqual([]);
});

it("takes an action as due from its date on, and not when its words name none", () => {
  expect(isDue(null, NOW)).toBe(true);
  expect(isDue(" ", NOW)).toBe(true);
  expect(isDue("2026-12-28T11:59:00Z", NOW)).toBe(true);
  expect(isDue("2026-12-28T12:01:00Z", NOW)).toBe(false);
  expect(isDue("2026-12-20", NOW)).toBe(true);
  expect(isDue("2027-01-04 09:00", NOW)).toBe(false);
  expect(isDue("after PR 495 merges", NOW)).toBe(false);
  expect(isDue("2026-13-45", NOW)).toBe(false);
});

it("sets apart what was asked over a week ago or by a suspended session", () => {
  const day = 24 * 60;
  const older = (s: SessionView) => cardItems([s], new Set(), null, NOW).map((i) => isOlder(i, NOW));
  expect(older(session("a", [ask("d", "decision", 6 * day)]))).toEqual([false]);
  expect(older(session("a", [ask("d", "decision", 8 * day)]))).toEqual([true]);
  expect(older(session("a", [ask("d", "decision", 40 * day, { updated_at: new Date(NOW - 60_000).toISOString() })]))).toEqual([false]);
  const suspended = (d: Ask) => ({ ...session("a", [d]), status: { state: "suspended" } }) as unknown as SessionView;
  expect(older(suspended(ask("d", "decision", 1)))).toEqual([true]);
  const stands = (minutes: number) => ({ stands_at: new Date(NOW - minutes * 60_000).toISOString() });
  expect(older(suspended(ask("d", "decision", 40 * day, stands(5))))).toEqual([false]);
  expect(older(suspended(ask("d", "decision", 40 * day, stands(8 * day))))).toEqual([true]);
});

it("says how the check of old asks goes and ended", () => {
  const check = { running: true, stopped: false, total: 9, done: 2, current: "Clock face", hold: null, closed: 1, kept: 2, failed: [] };
  expect(checkLine(check)).toBe("Checking 3 of 9: Clock face");
  expect(checkLine({ ...check, current: null, hold: "waiting for disk space: 39 GB free, the next starts at 40 GB" })).toBe("Checking 3 of 9: waiting for disk space: 39 GB free, the next starts at 40 GB");
  expect(checkLine({ ...check, current: null })).toBe("Checking 3 of 9: waiting for a session to finish its turn");
  const failed = [{ key: "a", name: "A", error: "it waits on a prompt" }];
  expect(checkLine({ ...check, running: false, done: 9, kept: 1, closed: 8, failed })).toBe("Checked 9 sessions: 8 settled, 1 still stands, 1 session did not answer");
  expect(checkLine({ ...check, running: false, stopped: true, done: 1, closed: 0, kept: 0 })).toBe("Stopped after 1 session");
});

it("stays on its item as others come and go, and takes the next when it leaves", () => {
  const items = cardItems([session("a", [ask("1", "decision", 3), ask("2", "decision", 2), ask("3", "decision", 1)])], new Set(), null, NOW);
  expect(cardIndex(items, "a:2", 0)).toBe(1);
  expect(cardIndex(items, "a:gone", 1)).toBe(1);
  expect(cardIndex(items.slice(0, 1), "a:3", 2)).toBe(0);
  expect(cardIndex([], "a:3", 2)).toBe(0);
});

it("says where an ask went", () => {
  const slack = { route: "dev", label: "Studio #decisions", state: "ok" as const, error: null };
  const decision = ask("d", "decision", 1);
  expect(askWhere(decision, null)?.text).toBe("Asked only in this window");
  expect(askWhere(decision, { ...slack, route: null, label: null, state: "none" })?.text).toBe("Asked only in this window");
  expect(askWhere(decision, slack)).toBeNull();
  expect(askWhere(decision, { ...slack, held: ["d"] })?.text).toBe("Asked only here for now; goes to Slack (Studio #decisions) when you are away");
  expect(askWhere(decision, { ...slack, posted: { d: "https://example.slack.com/p1" } })).toEqual({ text: "Also in Slack: Studio #decisions", link: "https://example.slack.com/p1" });
  expect(askWhere(decision, { ...slack, posted: { d: null } })).toEqual({ text: "Also in Slack: Studio #decisions", link: undefined });
  expect(askWhere(ask("a", "action", 1), slack)).toBeNull();
  // An item that names another route than its session's (`--route`).
  const elsewhere = { ...slack, labels: { d: "Example Co #decisions" }, posted: { d: "https://example.slack.com/p2" } };
  expect(askWhere(decision, elsewhere)).toEqual({ text: "Also in Slack: Example Co #decisions", link: "https://example.slack.com/p2" });
  const unrouted = { route: null, label: null, state: "none" as const, error: null, labels: { d: "Example Co #decisions" }, held: ["d"] };
  expect(askWhere(decision, { ...slack, missing: { d: "gone" } })?.text).toBe("Not in Slack: it names route gone, which config.yaml does not have");
  expect(askWhere(decision, unrouted)?.text).toBe("Asked only here for now; goes to Slack (Example Co #decisions) when you are away");
});

const store = new Map<string, string>();
beforeEach(() => {
  store.clear();
  vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => store.set(k, v) });
});

it("keeps what was put off, and starts afresh from anything unreadable", () => {
  saveAside(new Set(["a:1"]));
  expect(loadAside()).toEqual(new Set(["a:1"]));
  for (const bad of ["nonsense", "null", '{"version":2,"ids":["a:1"]}', '{"version":1,"ids":"a:1"}']) {
    store.set("twapp-asks-aside", bad);
    expect(loadAside()).toEqual(new Set());
  }
});

it("leaves a decision asked of a teammate out of the card", () => {
  const asked = ask("teammate", "decision", 5, { asked: [{ id: "U0DANA0001", name: "Dana" }] });
  expect(ids([session("a", [asked, ask("mine", "decision", 1)])])).toEqual(["a:mine"]);
});

it("says a decision asked of a teammate is in Slack, not also there", () => {
  const asked = ask("teammate", "decision", 5, { asked: [{ id: "U0DANA0001", name: "Dana" }] });
  const route = { route: "team", label: "Team #decisions", state: "ok", error: null, posted: { teammate: "https://example.slack.com/p1" } };
  expect(askWhere(asked, route as never)).toEqual({ text: "In Slack: Team #decisions", link: "https://example.slack.com/p1" });
});
