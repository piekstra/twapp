import { describe, expect, it } from "vitest";
import fixture from "../../scripts/fixtures/pull-view.json";
import type { PullView } from "./api";
import { standing, withoutPictures } from "./pullSummary";

const view = fixture as PullView;

describe("withoutPictures", () => {
  it("takes pictures and hidden comments out and leaves the text", () => {
    const body = [
      "## Change",
      "",
      "Keeps pages.",
      "",
      "![Change map](https://github.com/user-attachments/assets/1)",
      "[![build](https://img.shields.io/badge/x)](https://ci)",
      '<img width="600" alt="Before" src="https://example.com/a.png">',
      "<picture><source srcset='x'><img src='y'></picture>",
      "",
      "",
      "<!-- twapp-session: 1 -->",
      "See [the docs](https://example.com/docs).",
    ].join("\n");
    expect(withoutPictures(body)).toBe("## Change\n\nKeeps pages.\n\nSee [the docs](https://example.com/docs).");
  });
});

describe("standing", () => {
  it("puts what needs someone first", () => {
    expect(standing(view).map((s) => [s.tone, s.text])).toEqual([
      ["bad", "1 failing: test"],
      ["bad", "Changes requested"],
      ["wait", "1 open thread"],
      ["quiet", "1 open from automation"],
      ["wait", "1 check running"],
    ]);
  });

  it("says a clean, approved one is ready", () => {
    const clean: PullView = { ...view, review: "approved", threads: [], checks: view.checks.map((c) => ({ ...c, state: "success" as const })) };
    expect(standing(clean).map((s) => s.text)).toEqual(["Approved", "Checks pass"]);
  });

  it("names a conflict while it is open, and no longer once merged", () => {
    expect(standing({ ...view, conflicts: true })[0].text).toBe("Conflicts with main");
    expect(standing({ ...view, state: "merged", conflicts: true, review: "changes_requested" }).map((s) => s.text)).not.toContain("Conflicts with main");
  });
});

describe("withoutPictures and hidden comments", () => {
  it("leaves no comment opener behind, nested or unclosed", () => {
    expect(withoutPictures("a <!<!-- x -->-- y --> b")).toBe("a  b");
    expect(withoutPictures("a\n<!-- never closed\nb")).toBe("a");
  });
});
