import { expect, it } from "vitest";
import type { Ask, FeedDetail, Run, SessionView } from "./api";
import { feedWaitSummary, feedWaits } from "./feedWaits";

function feed(over: Partial<FeedDetail>): FeedDetail {
  return {
    run: "r1", app: "shipit", version: "1.2.0", title: "release api", condition: "running", root: null,
    records: [], links: [], actions: [], notes: [], end: null, children: [], ...over,
  };
}

const gate = { id: "api/gate", title: "Gate", state: "blocked" as const, kind: "permission", progress: null, msg: "Waits on protection" };
const approve = { record: "api/gate", label: "Approve the apply", command: "shipit approve 1", url: null };

function session(feeds: FeedDetail[], asks: Partial<Ask>[] = []): SessionView {
  return { key: "/work/a", asks, status: { runs: feeds.map((f) => ({ id: f.run, feed: f }) as Run) } } as unknown as SessionView;
}

it("lists a blocked record's action with the program, its run and why it waits", () => {
  expect(feedWaits(session([feed({ records: [gate], actions: [approve] })]))).toEqual([
    { key: "r1:api/gate:Approve the apply", label: "Approve the apply", program: "shipit 1.2.0", title: "release api", msg: "Waits on protection", command: "shipit approve 1", url: null },
  ]);
});

it("lists what a run another run started waits on", () => {
  const child = feed({ run: "r2", app: "buildit", version: null, actions: [{ record: null, label: "Sign in", command: null, url: "https://id.example.com" }] });
  expect(feedWaits(session([feed({ children: [child] })])).map((w) => [w.program, w.label])).toEqual([["buildit", "Sign in"]]);
});

it("leaves a command the agent already recorded to that item", () => {
  const f = feed({ records: [gate], actions: [approve] });
  expect(feedWaits(session([f], [{ command: "shipit approve 1" }]))).toEqual([]);
  expect(feedWaits(session([f], [{ command: "other" }]))).toHaveLength(1);
});

it("has nothing for a feed with no action, or a session with no runs", () => {
  expect(feedWaits(session([feed({ records: [gate] })]))).toEqual([]);
  expect(feedWaits({ key: "k", status: {} } as unknown as SessionView)).toEqual([]);
});

it("sums the waits up in one line", () => {
  const one = feedWaits(session([feed({ records: [gate], actions: [approve] })]));
  expect(feedWaitSummary([])).toBeNull();
  expect(feedWaitSummary(one)).toBe("shipit 1.2.0 waits: Approve the apply");
  expect(feedWaitSummary([...one, ...one])).toBe("2 programs wait on you");
});
