import { describe, expect, it } from "vitest";
import { diskTitle, gb, guardText } from "./DiskNote";
import type { DiskState } from "./api";

const GB = 1_000_000_000;
const disk = (over: Partial<DiskState> = {}): DiskState => ({
  free_bytes: 66 * GB,
  total_bytes: 995 * GB,
  warn_below_bytes: 80 * GB,
  min_free_bytes: 40 * GB,
  level: "low",
  guard: null,
  ...over,
});

describe("disk reading", () => {
  it("rounds to whole GB", () => {
    expect(gb(65.6 * GB)).toBe("66 GB");
  });

  it("names both thresholds", () => {
    expect(diskTitle(disk(), 0)).toBe(
      "66 GB free of 995 GB.\nSessions at work are told below 80 GB; none is woken after a restart below 40 GB.",
    );
  });

  it("says when the guard ran and what it removed", () => {
    const d = disk({ guard: { at: 1000, freed_kib: 3_906_250, removed: 2 } });
    expect(guardText(d, (1000 + 600) * 1000)).toBe("The disk guard last ran 10 min ago and removed 2 items, 4 GB.");
    expect(guardText(d, (1000 + 3 * 3600) * 1000)).toBe("The disk guard last ran 3 h ago and removed 2 items, 4 GB.");
    expect(guardText(disk(), 0)).toBeNull();
  });
});
