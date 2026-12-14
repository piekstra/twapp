import { expect, it } from "vitest";
import type { Run } from "./api";
import { PILL_FRESH_MS, announceChanges, lastWords, pillRuns, runLabel, runSpan, runStateLabel, spanLabel } from "./runs";

const now = Date.parse("2099-01-01T09:20:00Z");

function run(over: Partial<Run>): Run {
  return {
    id: "t",
    task_id: null,
    kind: "shell",
    description: null,
    command: "npm test",
    background: false,
    started_at: "2099-01-01T09:00:00Z",
    ended_at: null,
    state: "running",
    exit_code: null,
    output_path: null,
    last_event: null,
    ...over,
  };
}

it("leads the pill with the newest running run, then fresh failures, then other fresh ends", () => {
  const runs = [
    run({ id: "old-done", state: "done", ended_at: "2099-01-01T09:10:00Z" }),
    run({ id: "fresh-done", state: "done", ended_at: "2099-01-01T09:19:30Z" }),
    run({ id: "fresh-failed", state: "failed", exit_code: 1, ended_at: "2099-01-01T09:18:00Z" }),
    run({ id: "early", started_at: "2099-01-01T09:01:00Z" }),
    run({ id: "late", started_at: "2099-01-01T09:15:00Z" }),
  ];
  expect(pillRuns(runs, now).map((r) => r.id)).toEqual(["late", "early", "fresh-failed", "fresh-done"]);
  expect(pillRuns(undefined, now)).toEqual([]);
  // Once the last one is older than the pill's window, nothing is left.
  expect(pillRuns([runs[1]], Date.parse("2099-01-01T09:19:30Z") + PILL_FRESH_MS)).toEqual([]);
});

it("labels a run by its description, else its command's first line", () => {
  expect(runLabel(run({ description: "Run the unit tests" }))).toBe("Run the unit tests");
  expect(runLabel(run({ command: "set -e\nmake" }))).toBe("set -e");
});

it("says how long a run ran and how it ended", () => {
  expect(spanLabel(45_000)).toBe("45s");
  expect(spanLabel(372_000)).toBe("6m 12s");
  expect(spanLabel(3_840_000)).toBe("1h 4m");
  expect(runSpan(run({}), now)).toBe("20m");
  expect(runSpan(run({ state: "done", ended_at: "2099-01-01T09:02:30Z" }), now)).toBe("2m 30s");
  expect(runStateLabel(run({ background: true }))).toBe("running");
  expect(runStateLabel(run({ state: "failed", exit_code: 2 }))).toBe("exit 2");
  expect(runStateLabel(run({ kind: "monitor", state: "done" }))).toBe("ended");
  expect(runStateLabel(run({ state: "stopped" }))).toBe("stopped");
});

it("prefers a monitor's latest event over the output file's last line", () => {
  expect(lastWords(run({ last_event: "apply finished" }), { t: "tail" })).toBe("apply finished");
  expect(lastWords(run({}), { t: "tail" })).toBe("tail");
  expect(lastWords(run({}), undefined)).toBeNull();
});

it("says what a program in a shell tab reports", () => {
  expect(runStateLabel(run({ kind: "program", waiting: "permission" }))).toBe("waits on your approval");
  expect(runStateLabel(run({ kind: "program", waiting: "input" }))).toBe("waits on you");
  expect(runStateLabel(run({ kind: "program", progress: 40 }))).toBe("40%");
  expect(runStateLabel(run({ kind: "program" }))).toBe("running");
  expect(runStateLabel(run({ kind: "program", state: "failed" }))).toBe("error");
  expect(lastWords(run({ kind: "program", last_event: "Fixing gh" }), undefined)).toBe("Fixing gh");
});

it("leads the pill with a run that waits on the user", () => {
  const runs = [
    run({ id: "newer", started_at: "2099-01-01T09:19:00Z" }),
    run({ id: "waiting", kind: "program", waiting: "permission", started_at: "2099-01-01T09:00:00Z" }),
  ];
  expect(pillRuns(runs, now).map((r) => r.id)).toEqual(["waiting", "newer"]);
});

it("tells a screen reader when a run ends or starts waiting, once", () => {
  const ids = (said: Run[]) => said.map((r) => r.id);
  const working = run({ id: "p", kind: "program" });
  const waiting = run({ id: "p", kind: "program", waiting: "permission" });
  // First seen waiting: said; first seen working: not.
  let step = announceChanges(new Map(), [waiting]);
  expect(ids(step.said)).toEqual(["p"]);
  expect(ids(announceChanges(new Map(), [working]).said)).toEqual([]);
  // Unchanged: not said again. Back to work: silent. Waiting again: said.
  step = announceChanges(step.next, [waiting]);
  expect(ids(step.said)).toEqual([]);
  step = announceChanges(step.next, [working]);
  expect(ids(step.said)).toEqual([]);
  step = announceChanges(step.next, [waiting]);
  expect(ids(step.said)).toEqual(["p"]);
  // Waiting, then failed: said.
  step = announceChanges(step.next, [run({ id: "p", kind: "program", state: "failed", ended_at: "2099-01-01T09:19:00Z" })]);
  expect(ids(step.said)).toEqual(["p"]);
});
