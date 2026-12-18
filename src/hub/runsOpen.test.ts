import { afterEach, describe, expect, it, vi } from "vitest";
import { loadRunsOpen, saveRunsOpen } from "./runsOpen";

function stubStorage() {
  const items = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => items.get(k) ?? null,
    setItem: (k: string, v: string) => void items.set(k, v),
  });
  return items;
}

afterEach(() => vi.unstubAllGlobals());

describe("runsOpen", () => {
  it("starts folded", () => {
    stubStorage();
    expect(loadRunsOpen()).toBe(false);
  });
  it("keeps what was saved", () => {
    const items = stubStorage();
    saveRunsOpen(true);
    expect(items.get("twapp-runs-open")).toBe("1");
    expect(loadRunsOpen()).toBe(true);
    saveRunsOpen(false);
    expect(loadRunsOpen()).toBe(false);
  });
  it("reads folded when storage throws", () => {
    vi.stubGlobal("localStorage", {
      getItem: () => {
        throw new Error("denied");
      },
      setItem: () => {
        throw new Error("denied");
      },
    });
    expect(loadRunsOpen()).toBe(false);
    expect(() => saveRunsOpen(true)).not.toThrow();
  });
});
