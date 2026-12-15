import { expect, it } from "vitest";
import { sleepLoop } from "./waits";

const started_at = "2099-01-01T14:55:00Z";
const wait = (command: string) => sleepLoop({ command, started_at });
const until = (command: string) => {
  const at = wait(command)?.until;
  return at == null ? at : new Date(at).toISOString();
};

it("finds the time a sleep loop waits for", () => {
  expect(until('until [ "$(date -u +%H%M)" -ge 1518 ]; do sleep 20; done; ./check')).toBe("2099-01-01T15:18:00.000Z");
  expect(until('cd /work && while [ $(date -u +%H%M) -lt 1518 ]; do sleep 5; done')).toBe("2099-01-01T15:18:00.000Z");
  expect(until("until [[ $(date +%s) -ge 4070963880 ]]\ndo sleep 30\ndone\n./check")).toBe("2099-01-01T15:18:00.000Z");
  const local = new Date(started_at);
  local.setHours(9, 5, 0, 0);
  expect(until("until [ $(date +%H%M) -ge 0905 ]; do sleep 5; done")).toBe(local.toISOString());
});

it("takes a time of day as on the day the command began, as the shell does", () => {
  const late = sleepLoop({ command: "until [ $(date -u +%H%M) -ge 0005 ]; do sleep 5; done", started_at: "2099-01-01T23:50:00Z" });
  expect(new Date(late!.until!).toISOString()).toBe("2099-01-01T00:05:00.000Z");
});

it("leaves out a loop that waits for something else, or not at all", () => {
  expect(until('until [ "$(gh run view 7 --json status -q .status)" = completed ]; do sleep 30; done')).toBeNull();
  expect(until("while [ $(date -u +%H%M) -ge 1518 ]; do sleep 5; done"), "ends when the time is not past").toBeNull();
  expect(until("until [ $(date -u +%H%M) -ge 2575 ]; do sleep 5; done")).toBeNull();
  expect(wait("while :; do ./step; sleep 5; done"), "does work between its sleeps").toBeNull();
  expect(wait("npm test")).toBeNull();
});

it("says what is checked and what comes after", () => {
  expect(wait("R=a; until grep -q Done out.log; do sleep 2; done && ./deploy\n./verify")).toEqual({ until: null, condition: "grep -q Done out.log", then: "./deploy\n./verify" });
});
