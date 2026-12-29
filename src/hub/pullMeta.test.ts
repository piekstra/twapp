import { describe, expect, it } from "vitest";
import { linkRefs, pullMeta } from "./pullMeta";

describe("pullMeta", () => {
  it("takes trailer lines at the end, past link definitions", () => {
    const body = [
      "## [ABC-12]",
      "",
      "Does the thing.",
      "",
      "Ran: the tests, all pass.",
      "",
      "Requires-Deployed: Service.Api#671",
      "",
      "[ABC-12]: https://tracker.example/browse/ABC-12",
      "Model: Some Model (1M context, high effort) in Some Harness.",
    ].join("\n");
    const meta = pullMeta(body, "acme/widgets");
    expect(meta.fields).toEqual([
      { key: null, value: "[ABC-12](https://tracker.example/browse/ABC-12)" },
      { key: "Ran", value: "the tests, all pass" },
      { key: "Requires-Deployed", value: "[Service.Api#671](https://github.com/acme/Service.Api/pull/671)" },
      { key: "Model", value: "Some Model (1M context, high effort) in Some Harness" },
    ]);
    expect(meta.rest).toBe("Does the thing.\n\n[ABC-12]: https://tracker.example/browse/ABC-12");
  });

  it("leaves fields in the middle, prose and code alone", () => {
    const body = ["Note: this sits mid-way.", "", "A paragraph of prose.", "", "```", "Key: in code", "```"].join("\n");
    expect(pullMeta(body, "acme/widgets")).toEqual({ fields: [], rest: body });
  });

  it("stops at a paragraph that is not all fields, or a long value", () => {
    const long = `Ran: ${"x".repeat(130)}`;
    const body = ["Intro.", "", long, "", "Mixed: yes", "and a sentence", "", "Model: M"].join("\n");
    const meta = pullMeta(body, "acme/widgets");
    expect(meta.fields).toEqual([{ key: "Model", value: "M" }]);
    expect(meta.rest).toBe(["Intro.", "", long, "", "Mixed: yes", "and a sentence"].join("\n"));
  });

  it("does not take a URL or a heading with words besides the link", () => {
    const body = "## Fix for [ABC-1](https://x)\n\nhttps://example.com: see";
    expect(pullMeta(body, "acme/widgets").fields).toEqual([]);
  });

  it("links references only on GitHub", () => {
    expect(pullMeta("Requires: o/r#3", "acme/widgets", "GitLab").fields[0].value).toBe("o/r#3");
  });
});

describe("linkRefs", () => {
  it("links owner/repo#n and repo#n, not anchors in URLs or existing links", () => {
    expect(linkRefs("o/r#3, svc#4", "acme/w")).toBe("[o/r#3](https://github.com/o/r/pull/3), [svc#4](https://github.com/acme/svc/pull/4)");
    expect(linkRefs("[o/r#3](https://github.com/o/r/pull/3) https://x.dev/a#5", "acme/w")).toBe("[o/r#3](https://github.com/o/r/pull/3) https://x.dev/a#5");
  });
});
