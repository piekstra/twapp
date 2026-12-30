import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeRaw from "rehype-raw";
import rehypeSanitize, { defaultSchema } from "rehype-sanitize";
import { openUrl } from "@tauri-apps/plugin-opener";
import { markdownComponents } from "../components/markdown";
import type { GalleryItem } from "../components/FilePreview/FilePreviewOverlay";
import { pullViewApi, sinceLabel, type Outcome, type PullEvent, type PullDeploy, type PullPicture, type PullThread, type PullView as View } from "./api";
import { hunkTail, type DiffLine } from "./pullDiff";
import { quietThread, standing, withoutPictures } from "./pullSummary";
import { condensed, linkRefs, pullMeta, type PullField } from "./pullMeta";
import { PULL_STATE } from "./SessionDetails";

type Tab = "overview" | "conversation" | "checks" | "commits";
const TABS: { key: Tab; label: string }[] = [
  { key: "overview", label: "Overview" },
  { key: "conversation", label: "Conversation" },
  { key: "checks", label: "Checks" },
  { key: "commits", label: "Commits" },
];

/** A description taller than this (pixels) starts folded in the overview. */
const FOLDED_HEIGHT = 320;
const LATEST_EVENTS = 4;
const OUTCOME_ORDER: Record<Outcome, number> = { failure: 0, pending: 1, success: 2, inactive: 3 };
const OUTCOME_MARK: Record<Outcome, string> = { failure: "✕", pending: "●", success: "✓", inactive: "○" };
const REVIEW_STATE = { approved: "approved", changes_requested: "requested changes", commented: "commented", dismissed: "review dismissed" } as const;

const REMARK = [remarkGfm];
/** What a chip's value may render as. */
const INLINE = ["a", "code", "em", "strong", "del"];
// Descriptions and comments carry HTML (details, tables, hidden comments);
// it renders through the sanitizer's GitHub rules, less pictures, which the
// view shows from the forge's own copies, so nothing loads from an author's
// server.
const SCHEMA = { ...defaultSchema, tagNames: (defaultSchema.tagNames ?? []).filter((t) => !["img", "picture", "source", "video"].includes(t)) };
// eslint-disable-next-line @typescript-eslint/no-explicit-any
const REHYPE: any = [rehypeRaw, [rehypeSanitize, SCHEMA]];

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Md = any;

interface Props {
  url: string;
  onClose: () => void;
  onPreview: (path: string) => void;
  onGallery: (items: GalleryItem[], index: number) => void;
}

/**
 * The review view: what a pull request changes and where it stands, without
 * opening the forge. Its overview has what needs someone, where it is
 * deployed, the description and the pictures posted on it; the other tabs
 * hold the conversation, checks and commits. Files and diffs, and acting on
 * it, are left to the forge.
 */
function PullView({ url, onClose, onPreview, onGallery }: Props) {
  const [view, setView] = useState<View | null>(null);
  // Times are shown against when the view was read, so a window tick does
  // not redraw it.
  const [readAt, setReadAt] = useState(() => Date.now());
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [tab, setTab] = useState<Tab>("overview");
  const panel = useRef<HTMLDivElement>(null);
  // A read that finishes after another began, or after the view closed, is dropped.
  const request = useRef(0);

  const load = useCallback(() => {
    const asked = ++request.current;
    setLoading(true);
    setError(null);
    pullViewApi
      .fetch(url)
      .then((v) => {
        if (asked !== request.current) return;
        setView(v);
        setReadAt(Date.now());
      })
      .catch((e) => asked === request.current && setError(String(e)))
      .finally(() => asked === request.current && setLoading(false));
  }, [url]);

  useEffect(() => {
    setView(null);
    setTab("overview");
    load();
    return () => {
      request.current++;
    };
  }, [load]);

  // Focus moves into the view, and back to where it was once it closes.
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    panel.current?.focus();
    return () => before?.focus?.();
  }, []);

  const md = useMemo(() => markdownComponents(onPreview), [onPreview]);
  // Parsed apart from the forge; references become links with GitHub's
  // address for a pull request. TODO: with a second forge, the adapter sends
  // that address with the view, so a second forge needs no change here.
  const meta = useMemo(() => {
    if (!view) return null;
    const parsed = pullMeta(withoutPictures(view.body));
    if (view.forge !== "GitHub") return parsed;
    const host = new URL(view.url).host;
    const href = (fullName: string, n: string) => `https://${host}/${fullName}/pull/${n}`;
    return { ...parsed, fields: parsed.fields.map((f) => ({ ...f, value: linkRefs(f.value, view.repo, href) })) };
  }, [view]);

  // On the window, since focus falls to the page when a picture opened from
  // the view closes; in the capture phase, to see whether a picture is open
  // above the view before the picture's own handler closes it. Escape is the
  // topmost layer's alone, so the dialog under the view (session details)
  // does not get it.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (document.querySelector(".file-preview-overlay:not(.pull-view-overlay)")) return;
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      } else if (e.key === "Tab" && panel.current && !panel.current.contains(document.activeElement)) {
        e.preventDefault();
        panel.current.focus();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (document.querySelector(".file-preview-overlay:not(.pull-view-overlay)")) return;
    if (e.key === "Tab" && panel.current) {
      // Keep Tab inside the view.
      const focusable = [
        ...panel.current.querySelectorAll<HTMLElement>("button:not([disabled]):not([tabindex='-1']), a[href], summary, [tabindex='0']"),
      ];
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (e.shiftKey && (document.activeElement === first || document.activeElement === panel.current)) {
        e.preventDefault();
        last?.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first?.focus();
      }
    }
  };

  const gallery = useCallback(
    (pictures: PullPicture[], index: number) =>
      onGallery(
        pictures.map((p, i) => ({ name: p.alt || `Picture ${i + 1}`, path: p.src, load: async () => ({ src: p.src }) })),
        index,
      ),
    [onGallery],
  );

  const failing = view?.checks.filter((c) => c.state === "failure").length ?? 0;
  const open = view?.threads.filter((t) => !t.resolved && !quietThread(t)).length ?? 0;
  const counts: Record<Tab, { count?: number; note?: string; bad?: boolean }> = {
    overview: {},
    // People's comments, reviews and threads; automation's fold.
    conversation: { count: view ? view.timeline.filter((e) => e.from === "person").length + view.threads.filter((t) => !quietThread(t)).length : undefined, note: open ? `${open} open` : undefined },
    checks: { count: view?.checks.length, note: failing ? `${failing} failing` : undefined, bad: true },
    commits: { count: view?.commit_count },
  };
  const tabKeys = (e: React.KeyboardEvent, i: number) => {
    const step = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
    if (!step) return;
    e.preventDefault();
    const next = TABS[(i + step + TABS.length) % TABS.length].key;
    setTab(next);
    document.getElementById(`pull-tab-${next}`)?.focus();
  };

  return (
    <div className="file-preview-overlay pull-view-overlay" onClick={onClose}>
      <div
        ref={panel}
        tabIndex={-1}
        className="file-preview-panel pull-view"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={onKeyDown}
        role="dialog"
        aria-modal="true"
        aria-labelledby="pull-view-title"
      >
        <div className="pull-view-head">
          <div className="pull-view-title-row">
            {view && <span className={`chip pull-state pull-state-${view.state}`}>{PULL_STATE[view.state]}</span>}
            <h2 id="pull-view-title" className="pull-view-title" title={view?.title}>
              {view?.title ?? (error ? "Could not read this pull request" : "Loading…")}
            </h2>
            <span className="spacer" />
            <span className="sr-only" role="status">
              {loading ? (view ? "Reading it again" : "Reading the pull request") : error ? "Could not read it" : ""}
            </span>
            <button className="button ghost small" disabled={loading} onClick={load} title="Read it again">
              {loading && view ? "Refreshing…" : "Refresh"}
            </button>
            <button className="button ghost small" onClick={() => openUrl(url).catch(console.error)}>
              Open on {view?.forge ?? "GitHub"}
            </button>
            <button className="file-preview-close" onClick={onClose} aria-label="Close">
              ✕
            </button>
          </div>
          {view && (
            <div className="pull-view-meta">
              <span className="pull-ref">
                {view.repo}#{view.number}
              </span>
              <span>
                <b>{view.author}</b> {view.state === "merged" ? "merged" : view.state === "closed" ? "wanted to merge" : "wants to merge"} <code>{view.head}</code> into{" "}
                <code>{view.base}</code>
              </span>
              <span className="pull-view-delta">
                {view.file_count} file{view.file_count === 1 ? "" : "s"} <span className="diff-add-count">+{view.additions}</span>{" "}
                <span className="diff-del-count">−{view.deletions}</span>
              </span>
              {view.labels.map((l) => (
                <span key={l} className="chip">
                  {l}
                </span>
              ))}
              <span className="pull-age" title={new Date(view.updated_at).toLocaleString()}>
                updated {sinceLabel(view.updated_at, readAt)} ago
              </span>
            </div>
          )}
          {meta && meta.fields.length > 0 && <Fields fields={meta.fields} md={md} />}
          {view && (
            <div className="pull-view-tabs" role="tablist" aria-label="Pull request">
              {TABS.map(({ key, label }, i) => {
                const c = counts[key];
                return (
                  <button
                    key={key}
                    id={`pull-tab-${key}`}
                    role="tab"
                    aria-selected={tab === key}
                    aria-controls="pull-view-panel"
                    tabIndex={tab === key ? 0 : -1}
                    className={`pull-view-tab${tab === key ? " active" : ""}`}
                    onClick={() => setTab(key)}
                    onKeyDown={(e) => tabKeys(e, i)}
                  >
                    {label}
                    {c.count !== undefined && <span className="pull-view-count">{c.count}</span>}
                    {c.note && <span className={`pull-view-tab-note${c.bad ? " bad" : ""}`}>{c.note}</span>}
                  </button>
                );
              })}
            </div>
          )}
        </div>
        {view && view.truncated.length > 0 && (
          <div className="file-preview-note">
            This shows {view.truncated.join("; ")}. The rest is on {view.forge}.
          </div>
        )}
        <div className="pull-view-body" id="pull-view-panel" role={view ? "tabpanel" : undefined} aria-labelledby={view ? `pull-tab-${tab}` : undefined}>
          {error && <div className="file-preview-error">{error}</div>}
          {!view && !error && <div className="file-preview-loading">Reading the pull request…</div>}
          {view && tab === "overview" && <Overview view={view} description={meta?.rest ?? ""} now={readAt} md={md} onTab={setTab} onGallery={gallery} />}
          {view && tab === "conversation" && <Conversation view={view} now={readAt} md={md} onGallery={gallery} />}
          {view && tab === "checks" && <Checks view={view} />}
          {view && tab === "commits" && <Commits view={view} now={readAt} />}
        </div>
      </div>
    </div>
  );
}

export default memo(PullView);

const Body = memo(function Body({ text, md }: { text: string; md: Md }) {
  const shown = withoutPictures(text);
  if (!shown) return null;
  return (
    <div className="pull-view-markdown">
      <Markdown remarkPlugins={REMARK} rehypePlugins={REHYPE} components={md}>
        {shown}
      </Markdown>
    </div>
  );
});

/** What the description says about itself (`pullMeta`): a chip each, the
 * value's links live, wrapping rather than cut off. */
const Fields = memo(function Fields({ fields, md }: { fields: PullField[]; md: Md }) {
  const inline = useMemo(() => ({ ...md, p: ({ children }: { children?: React.ReactNode }) => <>{children}</> }), [md]);
  return (
    <ul className="pull-view-fields" aria-label="About this pull request">
      {fields.map((f, i) => {
        const short = condensed(f.key, f.value);
        return (
          <li key={i} className={`chip pull-field${f.none ? " pull-field-none" : ""}`} title={short ? f.value : undefined}>
            {f.key && (
              <span className="pull-field-key">
                {f.key}
                <span className="sr-only">: </span>
              </span>
            )}
            {short ? (
              <span className="pull-field-value">
                {short.main}
                <span className="pull-field-details"> {short.details.join(" · ")}</span>
              </span>
            ) : (
              <span className="pull-field-value">
                {/* A value is one line of inline text: `-` or `1. x` is not a list, so a
                    mark that would start a block is escaped. */}
                <Markdown remarkPlugins={REMARK} rehypePlugins={REHYPE} components={inline} allowedElements={INLINE} unwrapDisallowed>
                  {f.value.replace(/^(\s*)([-+*#>]|\d+[.)])/, "$1\\$2")}
                </Markdown>
              </span>
            )}
          </li>
        );
      })}
    </ul>
  );
});

function Who({ author, at, now, children }: { author: string; at: string; now: number; children?: React.ReactNode }) {
  return (
    <div className="pull-view-who">
      <b>{author}</b>
      {children}
      <span className="pull-age" title={at ? new Date(at).toLocaleString() : undefined}>
        {at ? `${sinceLabel(at, now)} ago` : ""}
      </span>
    </div>
  );
}

/** Pictures as a gallery: large in the overview, small under a comment. */
function Pictures({ pictures, all, onGallery, now, small }: { pictures: PullPicture[]; all: PullPicture[]; onGallery: (p: PullPicture[], i: number) => void; now: number; small?: boolean }) {
  if (pictures.length === 0) return null;
  return (
    <div className={`pull-view-pictures${small ? " small" : ""}`}>
      {pictures.map((p) => (
        <figure key={p.src} className="pull-view-picture">
          <button className="pull-view-picture-open" onClick={() => onGallery(all, all.indexOf(p))} aria-label={`Open ${p.alt || "picture"}`}>
            <img src={p.src} alt={p.alt} loading="lazy" referrerPolicy="no-referrer" />
          </button>
          {!small && (
            <figcaption>
              {p.alt && <span className="pull-view-picture-alt">{p.alt}</span>}
              <span className="pull-view-dim">{p.author ? `${p.author}, ${sinceLabel(p.at, now)} ago` : "description"}</span>
            </figcaption>
          )}
        </figure>
      ))}
    </div>
  );
}

function Overview({ view, description, now, md, onTab, onGallery }: { view: View; description: string; now: number; md: Md; onTab: (t: Tab) => void; onGallery: (p: PullPicture[], i: number) => void }) {
  const items = standing(view);
  const body = useRef<HTMLDivElement>(null);
  const [expanded, setExpanded] = useState(false);
  const [tall, setTall] = useState(false);
  useEffect(() => {
    const el = body.current;
    if (el) setTall(el.scrollHeight > FOLDED_HEIGHT + 40);
  }, [description]);
  const latest = view.timeline.filter((e) => e.from === "person").slice(-LATEST_EVENTS).reverse();
  return (
    <div className="pull-view-overview">
      {items.length > 0 && (
        <ul className="pull-view-standing" aria-label="Where it stands">
          {items.map((s) => (
            <li key={s.text} className={`standing-${s.tone}`}>
              {s.tab ? (
                <button className="pull-view-link" onClick={() => onTab(s.tab!)}>
                  {s.text}
                </button>
              ) : (
                s.text
              )}
            </li>
          ))}
        </ul>
      )}
      {view.deploys.length > 0 && <Deploys deploys={view.deploys} now={now} merged={view.state === "merged"} />}
      <section className="pull-view-section" aria-label="Description">
        <div ref={body} className={`pull-view-summary${tall && !expanded ? " folded" : ""}`} style={tall && !expanded ? { maxHeight: FOLDED_HEIGHT } : undefined}>
          {description ? <Body text={description} md={md} /> : <div className="pull-view-empty">No description.</div>}
        </div>
        {tall && (
          <button className="button ghost small" onClick={() => setExpanded(!expanded)}>
            {expanded ? "Show less" : "Show all"}
          </button>
        )}
      </section>
      <Pictures pictures={view.pictures} all={view.pictures} onGallery={onGallery} now={now} />
      {latest.length > 0 && (
        <section className="pull-view-section" aria-label="Latest">
          <h3 className="pull-view-heading">Latest</h3>
          <ul className="pull-view-latest">
            {latest.map((e, i) => (
              <li key={i}>
                <button className="pull-view-link" onClick={() => onTab("conversation")}>
                  <b>{e.author}</b> {e.kind === "review" ? REVIEW_STATE[e.state] : "commented"}
                  {firstLine(e.body) && <span className="pull-view-dim">: {firstLine(e.body)}</span>}
                </button>
                <span className="pull-age">{sinceLabel(e.at, now)} ago</span>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

function firstLine(text: string): string {
  const line = withoutPictures(text)
    .split("\n")
    .map((l) => l.replace(/^[#>*\-\s]+/, "").trim())
    .find((l) => l.length > 0 && !l.startsWith("<"));
  return line ? (line.length > 140 ? `${line.slice(0, 140)}…` : line) : "";
}

/** Deployments shown before "Show more". */
const DEPLOYS_SHOWN = 5;

function Deploys({ deploys, now, merged }: { deploys: PullDeploy[]; now: number; merged: boolean }) {
  const [all, setAll] = useState(false);
  const shown = all ? deploys : deploys.slice(0, DEPLOYS_SHOWN);
  return (
    <section className="pull-view-section" aria-label="Deployments">
      <h3 className="pull-view-heading">Deployments</h3>
      <ul className="pull-view-deploys">
        {shown.map((d) => (
          <li key={`${d.preview}-${d.environment}`} className={`deploy-${d.state}`}>
            <span className="pull-view-check-mark" aria-hidden>
              {OUTCOME_MARK[d.state]}
            </span>
            <span className="pull-view-deploy-env" title={d.environment}>
              {d.environment}
            </span>
            <span className={`chip deploy-has-${d.includes === true ? "yes" : d.includes === false ? "no" : "unknown"}`}>{deployLabel(d, merged)}</span>
            <span className="pull-view-dim pull-view-deploy-when">
              {d.state === "failure" ? "last attempt failed" : d.state === "pending" ? "deploying" : d.state === "inactive" ? "replaced or taken down" : "deployed"} {sinceLabel(d.at, now)} ago
              {d.deployed_at && `, last good ${sinceLabel(d.deployed_at, now)} ago`}
            </span>
            <span className="spacer" />
            {d.url && (
              <button className="button ghost small" aria-label={`Open ${d.environment}`} onClick={() => openUrl(d.url!).catch(console.error)}>
                Open
              </button>
            )}
            {d.log_url && (
              <button className="button ghost small" aria-label={`${d.environment} deployment log`} onClick={() => openUrl(d.log_url!).catch(console.error)}>
                Log
              </button>
            )}
          </li>
        ))}
      </ul>
      {deploys.length > DEPLOYS_SHOWN && (
        <button className="button ghost small" onClick={() => setAll(!all)}>
          {all ? "Show fewer" : `Show ${deploys.length - DEPLOYS_SHOWN} more`}
        </button>
      )}
    </section>
  );
}

function deployLabel(d: PullDeploy, merged: boolean): string {
  if (d.preview) return "preview of this change";
  if (d.includes === true) return "has this change";
  if (d.includes === false) return merged ? "not yet" : "not merged";
  return "not known";
}

function Conversation({ view, now, md, onGallery }: { view: View; now: number; md: Md; onGallery: (p: PullPicture[], i: number) => void }) {
  // Threads sit in the conversation where their first comment was written.
  // What automation wrote and what the forge hides fold, each unbroken run
  // of them into one line, so people's comments read in order.
  const runs = useMemo(() => {
    type Item = { at: string; quiet: boolean; node: React.ReactNode; who: string; from: string };
    const of = (url: string) => view.pictures.filter((p) => p.url === url);
    const list: Item[] = view.timeline.map((e, i) => ({
      at: e.at,
      quiet: e.from !== "person",
      who: e.author,
      from: e.from,
      node:
        e.from === "person" ? (
          <div key={`e${i}`} className={`pull-view-card${e.kind === "review" ? ` pull-view-review review-${e.state}` : ""}`}>
            <Who author={e.author} at={e.at} now={now}>
              {e.kind === "review" && <span className={`chip pull-review-${e.state}`}>{REVIEW_STATE[e.state]}</span>}
            </Who>
            <Body text={e.body} md={md} />
            <Pictures pictures={of(e.url)} all={view.pictures} onGallery={onGallery} now={now} small />
          </div>
        ) : (
          <QuietCard key={`e${i}`} event={e} now={now} md={md} />
        ),
    }));
    view.threads.forEach((t, i) =>
      list.push({ at: t.comments[0]?.at ?? "", quiet: quietThread(t), who: t.comments[0]?.author ?? "", from: t.comments[0]?.from ?? "person", node: <ThreadCard key={`t${i}`} thread={t} now={now} md={md} /> }),
    );
    list.sort((a, b) => a.at.localeCompare(b.at));
    const out: (Item | Item[])[] = [];
    for (const item of list) {
      const last = out[out.length - 1];
      if (item.quiet && Array.isArray(last)) last.push(item);
      else out.push(item.quiet ? [item] : item);
    }
    return out;
  }, [view, now, md, onGallery]);
  return (
    <div className="pull-view-conversation">
      <div className="pull-view-card">
        <Who author={view.author} at={view.created_at} now={now}>
          <span className="pull-view-dim">opened it</span>
        </Who>
        {withoutPictures(view.body) ? <Body text={view.body} md={md} /> : <div className="pull-view-empty">No description.</div>}
        <Pictures pictures={view.pictures.filter((p) => p.url === null)} all={view.pictures} onGallery={onGallery} now={now} small />
      </div>
      {runs.map((r, i) =>
        Array.isArray(r) ? (
          <QuietRun key={`q${i}`} count={r.length} authors={[...new Set(r.filter((x) => x.from === "automation").map((x) => x.who))]} hidden={r.filter((x) => x.from === "hidden").length}>
            {r.map((x) => x.node)}
          </QuietRun>
        ) : (
          r.node
        ),
      )}
    </div>
  );
}

/** A run of automation's comments and hidden ones, as one line until opened. */
function QuietRun({ count, authors, hidden, children }: { count: number; authors: string[]; hidden: number; children: React.ReactNode }) {
  const [open, setOpen] = useState(false);
  const automated = count - hidden;
  const parts = [automated > 0 && `${automated} from ${authors.join(", ")}`, hidden > 0 && `${hidden} hidden on the forge`].filter(Boolean);
  return (
    <div className="pull-view-quiet">
      <button className="pull-view-quiet-head" onClick={() => setOpen(!open)} aria-expanded={open}>
        <span className="pull-view-caret" aria-hidden>
          {open ? "▾" : "▸"}
        </span>
        {parts.join(", ")}
      </button>
      {open && <div className="pull-view-quiet-body">{children}</div>}
    </div>
  );
}

/** One comment or review by automation, or hidden: its first line until opened. */
function QuietCard({ event: e, now, md }: { event: PullEvent; now: number; md: Md }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="pull-view-card pull-view-quiet-card">
      <button className="pull-view-thread-head" onClick={() => setOpen(!open)} aria-expanded={open}>
        <span className="pull-view-caret" aria-hidden>
          {open ? "▾" : "▸"}
        </span>
        <b>{e.author}</b>
        <span className="pull-view-dim pull-view-quiet-line">
          {e.kind === "review" ? REVIEW_STATE[e.state] : e.from === "hidden" ? "hidden comment" : "commented"}
          {firstLine(e.body) && `: ${firstLine(e.body)}`}
        </span>
        <span className="spacer" />
        <span className="pull-age">{sinceLabel(e.at, now)} ago</span>
      </button>
      {open && <Body text={e.body} md={md} />}
    </div>
  );
}

const ThreadCard = memo(function ThreadCard({ thread, now, md }: { thread: PullThread; now: number; md: Md }) {
  const [open, setOpen] = useState(!thread.resolved && !quietThread(thread));
  const line = thread.line ?? thread.original_line;
  return (
    <div className={`pull-view-card pull-view-thread${thread.resolved ? " resolved" : ""}`}>
      <button className="pull-view-thread-head" onClick={() => setOpen(!open)} aria-expanded={open}>
        <span className="pull-view-caret" aria-hidden>
          {open ? "▾" : "▸"}
        </span>
        <code className="pull-view-path">
          {thread.path}
          {line ? `:${line}` : ""}
        </code>
        {thread.resolved && <span className="chip">Resolved</span>}
        {thread.outdated && <span className="chip">Outdated</span>}
        {quietThread(thread) && <span className="pull-view-dim">{thread.comments[0]?.author}</span>}
        <span className="spacer" />
        <span className="pull-view-dim">
          {thread.comments.length} comment{thread.comments.length === 1 ? "" : "s"}
        </span>
      </button>
      {open && (
        <>
          {thread.diff_hunk && <CodeLines lines={hunkTail(thread.diff_hunk)} />}
          {thread.comments.map((c, i) => (
            <div key={i} className="pull-view-thread-comment">
              <Who author={c.author} at={c.at} now={now} />
              <Body text={c.body} md={md} />
            </div>
          ))}
        </>
      )}
    </div>
  );
});

/** The few lines of code a thread was written on. */
function CodeLines({ lines }: { lines: DiffLine[] }) {
  return (
    <table className="pull-diff">
      <tbody>
        {lines.map((l, i) => (
          <tr key={i} className={`pull-diff-${l.kind}`}>
            <td className="pull-diff-no">{l.old ?? ""}</td>
            <td className="pull-diff-no">{l.new ?? ""}</td>
            <td className="pull-diff-code">
              <span className="pull-diff-sign" aria-hidden>
                {l.kind === "add" ? "+" : l.kind === "del" ? "−" : " "}
              </span>
              {(l.kind === "add" || l.kind === "del") && <span className="sr-only">{l.kind === "add" ? "added: " : "removed: "}</span>}
              {l.text}
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Checks({ view }: { view: View }) {
  if (view.checks.length === 0) return <div className="pull-view-empty">No checks ran on the latest commit.</div>;
  const sorted = [...view.checks].sort((a, b) => OUTCOME_ORDER[a.state] - OUTCOME_ORDER[b.state] || a.name.localeCompare(b.name));
  return (
    <ul className="pull-view-checks">
      {sorted.map((c, i) => (
        <li key={i} className={`check-${c.state}`}>
          <span className="pull-view-check-mark" aria-hidden>
            {OUTCOME_MARK[c.state]}
          </span>
          <span className="pull-view-check-name">{c.name}</span>
          <span className="pull-view-dim">{c.state === "inactive" ? "skipped" : c.state}</span>
          {c.url && (
            <button className="button ghost small" aria-label={`${c.name} details`} onClick={() => openUrl(c.url!).catch(console.error)}>
              Details
            </button>
          )}
        </li>
      ))}
    </ul>
  );
}

function Commits({ view, now }: { view: View; now: number }) {
  return (
    <ul className="pull-view-commits">
      {[...view.commits].reverse().map((c) => (
        <li key={c.sha}>
          <code className="pull-view-sha">{c.sha.slice(0, 7)}</code>
          <span className="pull-view-commit-title">{c.title}</span>
          <span className="pull-view-dim">{c.author}</span>
          <span className="pull-age" title={new Date(c.at).toLocaleString()}>
            {sinceLabel(c.at, now)} ago
          </span>
        </li>
      ))}
    </ul>
  );
}
