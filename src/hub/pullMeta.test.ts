import { describe, expect, it } from "vitest";
import { condensed, isNoneValue, linkRefs as link, pullMeta } from "./pullMeta";

const gh = (fullName: string, n: string) => `https://github.com/${fullName}/pull/${n}`;
const linkRefs = (text: string, repo: string) => link(text, repo, gh);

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
    const meta = pullMeta(body);
    expect(meta.fields).toEqual([
      { key: null, value: "[ABC-12](https://tracker.example/browse/ABC-12)" , none: false },
      { key: "Ran", value: "the tests, all pass" , none: false },
      { key: "Requires-Deployed", value: "Service.Api#671" , none: false },
      { key: "Model", value: "Some Model (1M context, high effort) in Some Harness" , none: false },
    ]);
    expect(meta.rest).toBe("Does the thing.\n\n[ABC-12]: https://tracker.example/browse/ABC-12");
  });

  it("leaves fields in the middle, prose and code alone", () => {
    const body = ["Note: this sits mid-way.", "", "A paragraph of prose.", "", "```", "Key: in code", "```"].join("\n");
    expect(pullMeta(body)).toEqual({ fields: [], rest: body });
  });

  it("stops at a paragraph that is not all fields, or a long value", () => {
    const long = `Ran: ${"x".repeat(130)}`;
    const body = ["Intro.", "", long, "", "Mixed: yes", "and a sentence", "", "Model: M"].join("\n");
    const meta = pullMeta(body);
    expect(meta.fields).toEqual([{ key: "Model", value: "M" , none: false }]);
    expect(meta.rest).toBe(["Intro.", "", long, "", "Mixed: yes", "and a sentence"].join("\n"));
  });

  it("reads past a hidden marker and resolves reference links in any value", () => {
    const body = ["Change.", "", "<!-- twapp-session: 1234 -->", "Ticket: [ABC-9] and [the spec][s]", "Model: M", "", "[abc-9]: https://t.example/ABC-9", "[s]: https://docs.example/spec"].join("\n");
    expect(pullMeta(body).fields).toEqual([
      { key: "Ticket", value: "[ABC-9](https://t.example/ABC-9) and [the spec](https://docs.example/spec)" , none: false },
      { key: "Model", value: "M" , none: false },
    ]);
  });

  it("reads text with CRLF line ends", () => {
    const meta = pullMeta("## [ABC-1](https://t/ABC-1)\r\n\r\nText.\r\n\r\nRequires-Deployed: none\r\n");
    expect(meta.fields).toEqual([
      { key: null, value: "[ABC-1](https://t/ABC-1)", none: false },
      { key: "Requires-Deployed", value: "none", none: true },
    ]);
    expect(meta.rest).toBe("Text.");
  });

  it("leaves the text as written when nothing is taken, and code's blank lines always", () => {
    const code = ["    indented code", "", "```", "a", "", "", "b", "```"].join("\n");
    expect(pullMeta(code).rest).toBe(code);
    expect(pullMeta(`${code}\n\nModel: M`).rest).toBe(code);
  });

  it("leaves indented lines: code and a list item's paragraph", () => {
    for (const body of ["Log:\n\n    Status: 200\n    Took: 3ms", "1. Click X.\n\n   Expected: the chip shows."]) {
      expect(pullMeta(body)).toEqual({ fields: [], rest: body });
    }
  });

  it("does not take a URL or a heading with words besides the link", () => {
    const body = "## Fix for [ABC-1](https://x)\n\nhttps://example.com: see";
    expect(pullMeta(body).fields).toEqual([]);
  });

});

describe("linkRefs", () => {
  it("links owner/repo#n and repo#n, not anchors in URLs or existing links", () => {
    expect(linkRefs("o/r#3, svc#4", "acme/w")).toBe("[o/r#3](https://github.com/o/r/pull/3), [svc#4](https://github.com/acme/svc/pull/4)");
    expect(linkRefs("[o/r#3](https://github.com/o/r/pull/3) https://x.dev/a#5", "acme/w")).toBe("[o/r#3](https://github.com/o/r/pull/3) https://x.dev/a#5");
  });

  it("leaves references inside link text, code spans and autolinks", () => {
    for (const text of ["[deploy of o/r#3](https://ci.example/run/9)", "`make o/r#3`", "``a o/r#3 b``", "<https://x.dev/o/r#3>"]) {
      expect(linkRefs(text, "acme/w")).toBe(text);
    }
    expect(linkRefs("`o/r#1` then o/r#2", "acme/w")).toBe("`o/r#1` then [o/r#2](https://github.com/o/r/pull/2)");
  });

  it("leaves capitalized words like PR#12 or C#7 as written", () => {
    expect(linkRefs("PR#12, GH#3, C#7", "acme/w")).toBe("PR#12, GH#3, C#7");
    expect(linkRefs("Service.Api#4", "acme/w")).toBe("[Service.Api#4](https://github.com/acme/Service.Api/pull/4)");
  });

  it("uses the forge's address", () => {
    expect(link("o/r#3", "acme/w", (f, n) => `https://git.example.com/${f}/-/merge_requests/${n}`)).toBe("[o/r#3](https://git.example.com/o/r/-/merge_requests/3)");
  });
});

describe("isNoneValue", () => {
  it("knows the words for nothing", () => {
    for (const v of ["none", "None.", "N/A", "-", "—", "[none](https://x)"]) expect(isNoneValue(v)).toBe(true);
    for (const v of ["o/r#3", "nonexistent", "none yet"]) expect(isNoneValue(v)).toBe(false);
  });
});

describe("condensed", () => {
  it("splits a model line", () => {
    expect(condensed("Model", "Claude Opus 5.5 (200K context, medium effort) in Claude Code.")).toEqual({
      main: "Claude Opus 5.5",
      details: ["200K context", "medium effort", "Claude Code"],
    });
    expect(condensed("model", "gpt-x (high)")).toEqual({ main: "gpt-x", details: ["high"] });
  });
  it("leaves other fields and anything Markdown renders alone", () => {
    expect(condensed("Risk", "Low (UI only)")).toBeNull();
    expect(condensed(null, "Some Model (high)")).toBeNull();
    expect(condensed("Model", "https://example.com/x (staging)")).toBeNull();
    expect(condensed("Model", "**Big** (high)")).toBeNull();
    expect(condensed("Model", "A &amp; B (high)")).toBeNull();
    expect(condensed("Model", "[M](https://x) (see)")).toBeNull();
    expect(condensed("Model", "www.example.com (staging)")).toBeNull();
    expect(condensed("Model", "ops@example.com (on call)")).toBeNull();
    expect(condensed("Model", "A \\(B\\) (high)")).toBeNull();
    expect(condensed("Model", "none")).toBeNull();
  });
});
