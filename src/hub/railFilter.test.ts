import { expect, it } from "vitest";
import type { SessionView } from "./api";
import { hiddenFromList, laneRows, listedSessions } from "./railFilter";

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

const started = (key: string, lane: SessionView["lane"], by: string | null, state = "working") =>
  ({ ...session(key, lane, state), started_by: by }) as SessionView;

/** Each lane's rows as "key" or "  key" for a nested one, "  key." for the group's last. */
const shape = (list: SessionView[], hide: SessionView["lane"][] = [], selected: string | null = null) =>
  Object.fromEntries(
    [...laneRows(list, hide as never, selected)].map(([lane, rows]) => [
      lane,
      rows.map((r) => (r.under ? `  ${r.session.key}${r.under.last ? "." : ""}` : r.session.key)),
    ]),
  );

it("lists a session under the one that started it, whatever its own lane, in list order", () => {
  const list = [
    started("/cutover", "priority", null),
    started("/other", "priority", null),
    started("/fix", "priority", "/cutover"),
    started("/migrate", "background", "/cutover"),
    started("/scan", "background", null),
  ];
  expect(shape(list)).toEqual({
    priority: ["/cutover", "  /fix", "  /migrate.", "/other"],
    background: ["/scan"],
    blocked: [],
    parked: [],
  });
});

it("flattens a chain under its top-most starter", () => {
  const list = [started("/a", "priority", null), started("/b", "background", "/a"), started("/c", "parked", "/b")];
  expect(shape(list).priority).toEqual(["/a", "  /b", "  /c."]);
  expect(shape(list).parked).toEqual([]);
});

it("lists a session in its own lane when its starter is hidden or not in the window", () => {
  const list = [
    started("/a", "priority", null, "suspended"),
    started("/b", "background", "/a"),
    started("/c", "background", "/b"),
    started("/d", "blocked", "/gone"),
  ];
  // The hidden starter's children go to their own lanes; the next starter shown takes the chain.
  expect(shape(list, ["priority"])).toEqual({ priority: [], background: ["/b", "  /c."], blocked: ["/d"], parked: [] });
  // A hidden child is not listed under a shown starter either.
  expect(shape([started("/p", "priority", null), started("/q", "background", "/p", "suspended")], ["background"]).priority).toEqual(["/p"]);
});

it("lists each session of a loop of starters on its own", () => {
  const list = [started("/a", "priority", "/b"), started("/b", "priority", "/a"), started("/c", "priority", "/c")];
  expect(shape(list).priority).toEqual(["/a", "/b", "/c"]);
});

it("counts the shortcuts down the list as shown, nested rows included", () => {
  const list = [started("/a", "priority", null), started("/x", "background", null), started("/b", "background", "/a")];
  expect(listedSessions(list, [], [], null).map((s) => s.key)).toEqual(["/a", "/b", "/x"]);
  expect(listedSessions(list, ["priority"], [], null).map((s) => s.key)).toEqual(["/x"]);
});
