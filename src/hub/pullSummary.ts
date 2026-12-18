import type { PullThread, PullView } from "./api";

/** A thread automation started, or the forge hides, is read only on request. */
export function quietThread(t: PullThread): boolean {
  return (t.comments[0]?.from ?? "person") !== "person";
}

/**
 * A description or comment as text to read: its pictures taken out (the view
 * shows them as a gallery, from the forge's own copies), and its hidden
 * comments and empty runs of lines dropped.
 */
export function withoutPictures(markdown: string): string {
  // Until none is left, since taking one out can join the pieces of another;
  // an unclosed one hides the rest, as it does on the forge.
  let text = markdown;
  for (let before = ""; before !== text; ) {
    before = text;
    text = text.replace(/<!--[\s\S]*?(-->|$)/g, "");
  }
  return text
    .replace(/<picture\b[\s\S]*?<\/picture>/gi, "")
    .replace(/<img\b[^>]*>/gi, "")
    // A linked image, then a bare one.
    .replace(/\[!\[[^\]]*\]\([^)]*\)\]\([^)]*\)/g, "")
    .replace(/!\[[^\]]*\]\([^)]*\)/g, "")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

/** One thing about where the pull request stands, for the overview's first line. */
export interface Standing {
  tone: "bad" | "wait" | "good" | "quiet";
  text: string;
  /** The tab that has the detail. */
  tab?: "conversation" | "checks";
}

/** Where the pull request stands, what needs someone first. */
export function standing(view: PullView): Standing[] {
  const out: Standing[] = [];
  const live = view.state === "open" || view.state === "draft";
  const failing = view.checks.filter((c) => c.state === "failure");
  const pending = view.checks.filter((c) => c.state === "pending");
  const open = view.threads.filter((t) => !t.resolved && !quietThread(t)).length;
  const automated = view.threads.filter((t) => !t.resolved && quietThread(t)).length;
  if (live && view.conflicts) out.push({ tone: "bad", text: `Conflicts with ${view.base}` });
  if (failing.length > 0) {
    const names = failing.slice(0, 3).map((c) => c.name).join(", ");
    out.push({ tone: "bad", text: `${failing.length} failing: ${names}${failing.length > 3 ? ", …" : ""}`, tab: "checks" });
  }
  if (live && view.review === "changes_requested") out.push({ tone: "bad", text: "Changes requested", tab: "conversation" });
  if (open > 0) out.push({ tone: live ? "wait" : "quiet", text: `${open} open thread${open === 1 ? "" : "s"}`, tab: "conversation" });
  if (automated > 0) out.push({ tone: "quiet", text: `${automated} open from automation`, tab: "conversation" });
  if (pending.length > 0) out.push({ tone: "wait", text: `${pending.length} check${pending.length === 1 ? "" : "s"} running`, tab: "checks" });
  if (live && view.review === "review_required") out.push({ tone: "wait", text: "Waiting on review", tab: "conversation" });
  if (view.review === "approved") out.push({ tone: "good", text: "Approved", tab: "conversation" });
  if (view.checks.length > 0 && failing.length === 0 && pending.length === 0) out.push({ tone: "good", text: "Checks pass", tab: "checks" });
  return out;
}
