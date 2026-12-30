import { expect, it } from "vitest";
import type { SessionView } from "./api";
import { followupStart, keptOpenBy } from "./quickTask";

const ask = (kind: string) => ({ kind });
const waiting = (asks: unknown[], blockers: unknown[] = []) =>
  ({ asks, blockers }) as unknown as Pick<SessionView, "asks" | "blockers">;

it("names nothing when no ask or blocker is open", () => {
  expect(keptOpenBy(waiting([]))).toBeNull();
  expect(keptOpenBy({})).toBeNull();
});

it("counts each kind that keeps a done task in the window", () => {
  expect(keptOpenBy(waiting([ask("followup")]))).toBe("1 follow-up");
  expect(keptOpenBy(waiting([ask("followup"), ask("followup")]))).toBe("2 follow-ups");
  expect(keptOpenBy(waiting([], [{}]))).toBe("1 blocker");
  expect(keptOpenBy(waiting([ask("followup"), ask("decision"), ask("action"), ask("action")], [{}, {}]))).toBe(
    "1 decision, 2 actions, 1 follow-up, 2 blockers",
  );
});

it("names what starting a follow-up makes, by its size", () => {
  expect(followupStart("quick").label).toBe("Start a quick task");
  expect(followupStart("effort").label).toBe("Start an effort");
  expect(followupStart("regular").label).toBe("Start a session");
  expect(followupStart(undefined).label).toBe("Start a session");
});
