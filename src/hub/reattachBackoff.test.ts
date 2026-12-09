import { describe, expect, it } from "vitest";
import { GAP_QUIET_MS, MAX_REATTACH_DELAY_MS, nextReattach } from "./reattachBackoff";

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
