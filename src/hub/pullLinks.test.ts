import { describe, expect, it } from "vitest";
import { pullUrl, ticketUrl } from "./pullLinks";

describe("pullUrl", () => {
  it("names a pull request with or without a tab or anchor after it", () => {
    expect(pullUrl("https://github.com/acme/web/pull/12")).toBe("https://github.com/acme/web/pull/12");
    expect(pullUrl("https://github.com/../web/pull/1")).toBeNull();
    expect(pullUrl("https://github.com/acme/./pull/1")).toBeNull();
    expect(pullUrl("https://github.com/acme/web.js/pull/12/files#diff-1")).toBe("https://github.com/acme/web.js/pull/12");
    expect(pullUrl("https://github.com/acme/web/pull/12#issuecomment-4")).toBe("https://github.com/acme/web/pull/12");
  });

  it("leaves other links alone", () => {
    expect(pullUrl("https://github.com/acme/web/issues/12")).toBeNull();
    expect(pullUrl("https://github.com/acme/web/pull/12abc")).toBeNull();
    expect(pullUrl("https://github.com/acme/web/pulls")).toBeNull();
    expect(pullUrl("https://example.com/acme/web/pull/12")).toBeNull();
  });
});

describe("ticketUrl", () => {
  it("takes GitHub issues and Jira issue pages", () => {
    expect(ticketUrl("https://github.com/o/r/issues/12")).toBe(true);
    expect(ticketUrl("https://github.com/o/r/issues/12#issuecomment-3")).toBe(true);
    expect(ticketUrl("https://www.github.com/o/r/issues/12")).toBe(true);
    expect(ticketUrl("https://EXAMPLE.atlassian.net/jira/software/c/projects/ABC/boards/1?selectedIssue=ABC-9")).toBe(true);
    expect(ticketUrl("https://example.atlassian.net/browse/ABC-7")).toBe(true);
    // Every link ticket::preview_ref takes, from its test.
    expect(ticketUrl("https://example.atlassian.net/browse/abc-7?x=1")).toBe(true);
    expect(ticketUrl("https://other.atlassian.net/browse/ABC-7")).toBe(true);
    expect(ticketUrl("https://jira.example.com/jira/browse/abc-7?focusedCommentId=1")).toBe(true);
    expect(ticketUrl("https://example.atlassian.net/jira/software/c/projects/ABC/boards/1?selectedIssue=ABC-9")).toBe(true);
  });
  it("leaves other links to the browser", () => {
    expect(ticketUrl("https://github.com/o/r/pull/12")).toBe(false);
    expect(ticketUrl("https://github.com/o/issues/pull/5")).toBe(false);
    expect(ticketUrl("https://github.com/o/r/issues")).toBe(false);
    expect(ticketUrl("https://example.com/browse/catalog")).toBe(false);
    expect(ticketUrl("https://example.atlassian.net/jira/software/c/projects/ABC/boards/1")).toBe(false);
  });
});
