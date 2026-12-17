import type { Pull } from "./api";

/** Whether a pull request matches a search: every word of the query, ignoring
 * case, appears in its reference (`repo#number`, so `#268` finds one), title,
 * branch, author, state, review state or description. An empty query matches all. */
export function pullMatches(pull: Pull, body: string | undefined, query: string): boolean {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return true;
  const info = pull.info;
  const text = [
    `${pull.repo}#${pull.number}`,
    info?.title,
    info?.head,
    info?.author,
    info?.state,
    info?.review?.replace("_", " "),
    body,
  ]
    .filter(Boolean)
    .join("\n")
    .toLowerCase();
  return words.every((w) => text.includes(w));
}
