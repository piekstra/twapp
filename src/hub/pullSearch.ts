import type { Pull } from "./api";

/** The text a search looks in, lowercased: a pull request's reference
 * (`repo#number`, so `#268` finds one), title, branch, author, state, review
 * state and description. */
export function pullSearchText(pull: Pull, body: string | undefined): string {
  const info = pull.info;
  return [`${pull.repo}#${pull.number}`, info?.title, info?.head, info?.author, info?.state, info?.review?.replace("_", " "), body]
    .filter(Boolean)
    .join("\n")
    .toLowerCase();
}

/** Whether a pull request's search text holds every word of the query,
 * ignoring case. An empty query matches all. */
export function searchMatches(text: string, query: string): boolean {
  return query
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((w) => text.includes(w));
}

export function pullMatches(pull: Pull, body: string | undefined, query: string): boolean {
  return searchMatches(pullSearchText(pull, body), query);
}
