import type { AskKind, FollowupSize, SessionView } from "./api";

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

/**
 * The button that starts a follow-up, by the size its agent recorded, as
 * `hub_ask_start_session` starts it: a quick task, a session, or an effort of
 * its own.
 */
export function followupStart(size: FollowupSize | null | undefined): { label: string; title: string } {
  switch (size) {
    case "quick":
      return { label: "Start a quick task", title: "Start a quick task with this follow-up in its prompt, for you to review and send; it archives itself once done" };
    case "effort":
      return { label: "Start an effort", title: "Start a session as an effort of its own, with this follow-up in its prompt for you to review and send; its agent may start sessions for parts of it" };
    default:
      return { label: "Start a session", title: "Start a new session with this follow-up in its prompt, for you to review and send" };
  }
}
