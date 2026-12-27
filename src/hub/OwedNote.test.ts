import { describe, expect, it } from "vitest";
import { owedText } from "./OwedNote";

describe("what a Codex session misses", () => {
  it("counts the messages", () => {
    const owed = { count: 1, since: "2026-12-27T00:54:14Z", text: "Decision on: Publish it?", why: "" };
    expect(owedText(owed)).toBe("A message has not reached");
    expect(owedText({ ...owed, count: 3 })).toBe("3 messages have not reached");
  });
});
