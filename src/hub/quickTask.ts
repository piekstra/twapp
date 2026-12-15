import type { AskKind, SessionView } from "./api";

const ASK_NOUNS: [AskKind, string][] = [
  ["decision", "decision"],
  ["approval", "approval"],
  ["action", "action"],
  ["followup", "follow-up"],
];

/**
 * What keeps a quick task marked done in the window even when the user is not
 * on it ("2 follow-ups"), as the backend's `quick::waiting` decides it. Null
 * when nothing does.
 */
export function keptOpenBy({ asks = [], blockers = [] }: Pick<SessionView, "asks" | "blockers">): string | null {
  const counts: [number, string][] = [
    ...ASK_NOUNS.map(([kind, noun]): [number, string] => [asks.filter((a) => a.kind === kind).length, noun]),
    [blockers.length, "blocker"],
  ];
  const parts = counts.filter(([n]) => n > 0).map(([n, noun]) => `${n} ${noun}${n > 1 ? "s" : ""}`);
  return parts.length ? parts.join(", ") : null;
}
