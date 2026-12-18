import { describe, expect, it } from "vitest";
import { hunkTail, parsePatch } from "./pullDiff";

describe("parsePatch", () => {
  it("numbers added, removed and unchanged lines from each hunk's start", () => {
    const lines = parsePatch("@@ -10,3 +10,4 @@ fn get() {\n keep\n-old\n+new\n+more\n end\n\\ No newline at end of file\n@@ -40 +41 @@\n-x\n+y");
    expect(lines.map((l) => [l.kind, l.old ?? null, l.new ?? null, l.text])).toEqual([
      ["hunk", null, null, "@@ -10,3 +10,4 @@ fn get() {"],
      ["ctx", 10, 10, "keep"],
      ["del", 11, null, "old"],
      ["add", null, 11, "new"],
      ["add", null, 12, "more"],
      ["ctx", 12, 13, "end"],
      ["note", null, null, "No newline at end of file"],
      ["hunk", null, null, "@@ -40 +41 @@"],
      ["del", 40, null, "x"],
      ["add", null, 41, "y"],
    ]);
  });

  it("drops the empty line a trailing newline leaves", () => {
    expect(parsePatch("@@ -1 +1 @@\n a\n").map((l) => l.kind)).toEqual(["hunk", "ctx"]);
  });
});

describe("hunkTail", () => {
  it("keeps the last code lines a thread was written on", () => {
    expect(hunkTail("@@ -1,2 +1,5 @@\n a\n+b\n+c\n+d\n+e", 2).map((l) => l.text)).toEqual(["d", "e"]);
  });
});
