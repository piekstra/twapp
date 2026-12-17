import { describe, expect, it } from "vitest";
import { effortSave, shownEffort } from "./effort";
import type { SessionView } from "./api";

const session = (over: Partial<SessionView>) => ({ name: "Cutover", effort: null, ...over }) as SessionView;

describe("the panel's effort", () => {
  it("shows the session's own, else a linked one that is not just its name", () => {
    expect(shownEffort(session({ effort: { name: "Own", source: "user" } }), "Linked")).toBe("Own");
    expect(shownEffort(session({}), "Linked")).toBe("Linked");
    expect(shownEffort(session({}), "Cutover")).toBeNull();
    expect(shownEffort(session({}), null)).toBeNull();
  });

  it("saves only a change, and does not clear one that comes from links", () => {
    expect(effortSave(" Own ", "Own", true)).toEqual({ kind: "none" });
    // Opening a linked one and leaving it records nothing.
    expect(effortSave("Linked", "Linked", false)).toEqual({ kind: "none" });
    expect(effortSave("New", "Own", true)).toEqual({ kind: "set", name: "New" });
    expect(effortSave("", "Own", true)).toEqual({ kind: "set", name: null });
    expect(effortSave("", "Linked", false)).toEqual({ kind: "linked" });
    expect(effortSave("Other", "Linked", false)).toEqual({ kind: "set", name: "Other" });
  });
});
