import { describe, expect, it } from "vitest";
import type { Pull } from "./api";
import { pullMatches } from "./pullSearch";

const pull: Pull = {
  url: "https://github.com/piekstra/twapp/pull/268",
  repo: "piekstra/twapp",
  number: 268,
  worked_on: true,
  first_seen: "2026-12-17T00:00:00Z",
  last_seen: "2026-12-17T00:00:00Z",
  mentions: 1,
  info: {
    title: "Show the jobs of a GitHub Actions run",
    state: "open",
    review: "review_required",
    head: "piekstra/github-run-progress",
    author: "piekstra",
    updated_at: "2026-12-17T00:00:00Z",
  },
};

describe("pullMatches", () => {
  it("matches everything on an empty query", () => {
    expect(pullMatches(pull, undefined, "  ")).toBe(true);
  });
  it("matches the number, repository and title, ignoring case", () => {
    expect(pullMatches(pull, undefined, "#268")).toBe(true);
    expect(pullMatches(pull, undefined, "twapp#268")).toBe(true);
    expect(pullMatches(pull, undefined, "GITHUB actions")).toBe(true);
    expect(pullMatches(pull, undefined, "#26")).toBe(true);
  });
  it("needs every word to match", () => {
    expect(pullMatches(pull, undefined, "actions merged")).toBe(false);
    expect(pullMatches(pull, undefined, "actions open")).toBe(true);
  });
  it("matches the branch, review state and description", () => {
    expect(pullMatches(pull, undefined, "run-progress")).toBe(true);
    expect(pullMatches(pull, undefined, "review required")).toBe(true);
    expect(pullMatches(pull, "Reads the run with gh api", "gh api")).toBe(true);
  });
  it("matches an unfetched pull request by its reference", () => {
    expect(pullMatches({ ...pull, info: null }, undefined, "268")).toBe(true);
    expect(pullMatches({ ...pull, info: null }, undefined, "actions")).toBe(false);
  });
});
