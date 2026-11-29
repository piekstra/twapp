import { expect, it } from "vitest";
import type { SessionView } from "./api";
import { hiddenFromList, listedSessions } from "./railFilter";

const session = (key: string, lane: SessionView["lane"] | undefined, state: string, attention = false) =>
  ({ key, lane, attention, status: { state } }) as unknown as SessionView;

const sessions = [
  session("/a", "priority", "working"),
  session("/b", "priority", "suspended"),
  session("/c", "background", "suspended"),
  session("/d", "background", "your_turn"),
  session("/e", undefined, "suspended"),
];

it("hides only stopped sessions in the lanes that hide them", () => {
  expect(sessions.filter((s) => hiddenFromList(s, ["priority"], null)).map((s) => s.key)).toEqual(["/b"]);
  // A session with no lane is in Background.
  expect(sessions.filter((s) => hiddenFromList(s, ["background"], null)).map((s) => s.key)).toEqual(["/c", "/e"]);
  expect(sessions.filter((s) => hiddenFromList(s, [], null))).toEqual([]);
});

it("keeps the selected session listed even when it is stopped", () => {
  expect(hiddenFromList(sessions[1], ["priority"], "/b")).toBe(false);
});

it("keeps a stopped session that needs the user listed", () => {
  expect(hiddenFromList(session("/f", "priority", "suspended", true), ["priority"], null)).toBe(false);
});

it("lists what the shortcuts count: no folded lanes, no hidden rows", () => {
  expect(listedSessions(sessions, [], ["priority", "background"], null).map((s) => s.key)).toEqual(["/a", "/d"]);
  expect(listedSessions(sessions, ["priority"], ["background"], "/c").map((s) => s.key)).toEqual(["/c", "/d"]);
});
