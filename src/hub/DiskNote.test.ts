import { describe, expect, it } from "vitest";
import { diskTitle, dismissAt, footerText, gb, guardText, keptDismissal, noteShown } from "./DiskNote";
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

describe("the note's dismissal", () => {
  it("lasts through hovering and a fall back to the dismissed level", () => {
    let dismissed = dismissAt(null, "low");
    expect(noteShown(disk({ free_bytes: 79 * GB }), dismissed)).toBe(false);
    // Back to 80 GB, the note's level is ok: the dismissal is kept.
    dismissed = keptDismissal(dismissed, disk({ free_bytes: 80 * GB, level: "ok" }))!;
    expect(dismissed).toBe("low");
    expect(noteShown(disk({ free_bytes: 79 * GB }), dismissed)).toBe(false);
  });

  it("shows a worse level, and keeps the worst dismissed", () => {
    expect(noteShown(disk({ level: "critical", free_bytes: 30 * GB }), "low")).toBe(true);
    const dismissed = dismissAt(dismissAt(null, "low"), "critical");
    expect(dismissAt(dismissed, "low")).toBe("critical");
    expect(noteShown(disk(), dismissed)).toBe(false);
  });

  it("clears once space is back with room to spare", () => {
    expect(keptDismissal("critical", disk({ free_bytes: 84 * GB, level: "ok" }))).toBe("critical");
    expect(keptDismissal("critical", disk({ free_bytes: 85 * GB, level: "ok" }))).toBeNull();
    expect(noteShown(disk(), null)).toBe(true);
  });

  it("names the level in the footer's words", () => {
    expect(footerText(disk())).toBe("66 GB free · low");
    expect(footerText(disk({ free_bytes: 200 * GB, level: "ok" }))).toBe("200 GB free");
  });
});
