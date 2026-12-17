import type { SessionView } from "./api";

/** The effort the panel shows above a session's name: its own, else the one
 * its links give it, unless that only repeats the session's own name (a
 * group named after its first session). */
export function shownEffort(session: SessionView, linked: string | null | undefined): string | null {
  return session.effort?.name ?? (linked && linked !== session.name ? linked : null);
}

export type EffortSave = { kind: "none" } | { kind: "set"; name: string | null } | { kind: "linked" };

/** What saving the effort editor does: nothing when unchanged; set or clear
 * the session's own; or, for clearing one it only takes from its links,
 * nothing but saying it can be renamed and not removed here. */
export function effortSave(draft: string, shown: string | null, own: boolean): EffortSave {
  const name = draft.trim();
  if (name === (shown ?? "")) return { kind: "none" };
  if (!name && !own) return { kind: "linked" };
  return { kind: "set", name: name || null };
}
