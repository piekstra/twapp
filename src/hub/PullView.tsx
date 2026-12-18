import { forwardRef, memo, useEffect, useImperativeHandle, useMemo, useRef, useState } from "react";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeRaw from "rehype-raw";
import rehypeSanitize from "rehype-sanitize";
import { openUrl } from "@tauri-apps/plugin-opener";
import { markdownComponents } from "../components/markdown";
import { pullViewApi, sinceLabel, type PullFile, type PullThread, type PullView as View } from "./api";
import { hunkTail, parsePatch, type DiffLine } from "./pullDiff";
import { PULL_STATE, REVIEW_LABEL } from "./SessionDetails";

export interface PullViewHandle {
  open: (url: string) => void;
  /** The pull request on screen, if any. */
  current: () => string | null;
}

type Tab = "conversation" | "files" | "checks" | "commits";

/** A diff longer than this is folded until asked for, so a large change opens quickly. */
const FOLDED_LINES = 400;
const CHECK_ORDER = { failure: 0, pending: 1, success: 2, neutral: 3, skipped: 4 } as const;
const CHECK_MARK = { failure: "✕", pending: "●", success: "✓", neutral: "–", skipped: "–" } as const;
const REVIEW_STATE = { approved: "approved", changes_requested: "requested changes", commented: "commented", dismissed: "review dismissed" } as const;

/**
 * The review view: a pull request's description, conversation, changed files,
 * checks and commits, opened from its links in the window instead of the
 * browser. Read-only; "Open on GitHub" goes to the forge for anything more.
 */
const PullView = forwardRef<PullViewHandle, { onPreview: (path: string) => void }>(function PullView({ onPreview }, ref) {
  const [url, setUrl] = useState<string | null>(null);
  const [view, setView] = useState<View | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [tab, setTab] = useState<Tab>("conversation");
  // A fetch that finishes after another began, or after the view closed, is dropped.
  const request = useRef(0);

  const load = (target: string) => {
    const asked = ++request.current;
    setLoading(true);
    setError(null);
    pullViewApi
      .fetch(target)
      .then((v) => asked === request.current && setView(v))
      .catch((e) => asked === request.current && setError(String(e)))
      .finally(() => asked === request.current && setLoading(false));
  };

  const close = () => {
    request.current++;
    setUrl(null);
    setView(null);
    setError(null);
  };

  useImperativeHandle(ref, () => ({
    open: (target: string) => {
      setUrl(target);
      setView(null);
      setTab("conversation");
      load(target);
    },
    current: () => url,
  }));

  useEffect(() => {
    if (!url) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        close();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [url]);

  if (!url) return null;
  const now = Date.now();
  const md = markdownComponents(onPreview);
  const failing = view?.checks.filter((c) => c.state === "failure").length ?? 0;
  const open = view?.threads.filter((t) => !t.resolved).length ?? 0;

  return (
    <div className="file-preview-overlay pull-view-overlay" onClick={close}>
      <div className="file-preview-panel pull-view" onClick={(e) => e.stopPropagation()} role="dialog" aria-label="Pull request">
        <div className="pull-view-head">
          <div className="pull-view-title-row">
            {view && <span className={`chip pull-state pull-state-${view.state}`}>{PULL_STATE[view.state]}</span>}
            <h2 className="pull-view-title">{view?.title ?? (error ? "Could not read this pull request" : "Loading…")}</h2>
            <span className="spacer" />
            <button className="button ghost small" disabled={loading} onClick={() => load(url)} title="Read it again">
              {loading && view ? "Refreshing…" : "Refresh"}
            </button>
            <button className="button ghost small" onClick={() => openUrl(url).catch(console.error)}>
              Open on {view?.forge ?? "GitHub"}
            </button>
            <button className="file-preview-close" onClick={close} aria-label="Close">
              ✕
            </button>
          </div>
          {view && (
            <div className="pull-view-meta">
              <span className="pull-ref">
                {view.repo}#{view.number}
              </span>
              <span>
                <b>{view.author}</b> {view.state === "merged" ? "merged" : view.state === "closed" ? "wanted to merge" : "wants to merge"} <code>{view.head}</code> into <code>{view.base}</code>
              </span>
              <span className="pull-view-delta">
                <span className="diff-add-count">+{view.additions}</span> <span className="diff-del-count">−{view.deletions}</span>
              </span>
              {view.review && <span className={`chip pull-review-${view.review}`}>{REVIEW_LABEL[view.review]}</span>}
              {view.mergeable === "conflicting" && <span className="chip pull-state-closed">Conflicts</span>}
              {view.labels.map((l) => (
                <span key={l} className="chip">
                  {l}
                </span>
              ))}
              <span className="pull-age" title={new Date(view.updated_at).toLocaleString()}>
                updated {sinceLabel(view.updated_at, now)} ago
              </span>
            </div>
          )}
          {view && (
            <div className="pull-view-tabs" role="tablist">
              {(
                [
                  ["conversation", "Conversation", view.timeline.length + view.threads.length, open ? `${open} open` : null],
                  ["files", "Files", view.file_count, null],
                  ["checks", "Checks", view.checks.length, failing ? `${failing} failing` : null],
                  ["commits", "Commits", view.commit_count, null],
                ] as const
              ).map(([key, label, count, note]) => (
                <button key={key} role="tab" aria-selected={tab === key} className={`pull-view-tab${tab === key ? " active" : ""}`} onClick={() => setTab(key)}>
                  {label} <span className="pull-view-count">{count}</span>
                  {note && <span className={`pull-view-tab-note${key === "checks" ? " bad" : ""}`}>{note}</span>}
                </button>
              ))}
            </div>
          )}
        </div>
        {view && view.truncated.length > 0 && <div className="file-preview-note">This shows {view.truncated.join(", ")}. The rest is on {view.forge}.</div>}
        <div className="pull-view-body">
          {error && <div className="file-preview-error">{error}</div>}
          {!view && !error && <div className="file-preview-loading">Reading the pull request…</div>}
          {view && tab === "conversation" && <Conversation view={view} now={now} md={md} />}
          {view && tab === "files" && <Files view={view} now={now} md={md} />}
          {view && tab === "checks" && <Checks view={view} />}
          {view && tab === "commits" && <Commits view={view} now={now} />}
        </div>
      </div>
    </div>
  );
});

export default PullView;

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Md = any;

const REMARK = [remarkGfm];
// Descriptions and comments carry HTML (details, images, comments); it is
// rendered as the forge does, through the forge's own sanitizing rules.
const REHYPE = [rehypeRaw, rehypeSanitize];

function Body({ text, md }: { text: string; md: Md }) {
  if (!text.trim()) return <div className="pull-view-empty">No description.</div>;
  return (
    <div className="pull-view-markdown">
      <Markdown remarkPlugins={REMARK} rehypePlugins={REHYPE} components={md}>
        {text}
      </Markdown>
    </div>
  );
}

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

function Conversation({ view, now, md }: { view: View; now: number; md: Md }) {
  // Threads sit in the conversation where their first comment was written.
  const items = useMemo(() => {
    const list: { at: string; node: React.ReactNode }[] = view.timeline.map((e, i) => ({
      at: e.at,
      node:
        e.kind === "comment" ? (
          <div key={`e${i}`} className="pull-view-card">
            <Who author={e.author} at={e.at} now={now} />
            <Body text={e.body} md={md} />
          </div>
        ) : (
          <div key={`e${i}`} className={`pull-view-card pull-view-review review-${e.state}`}>
            <Who author={e.author} at={e.at} now={now}>
              <span className={`chip pull-review-${e.state}`}>{REVIEW_STATE[e.state]}</span>
            </Who>
            {e.body.trim() && <Body text={e.body} md={md} />}
          </div>
        ),
    }));
    view.threads.forEach((t, i) => list.push({ at: t.comments[0]?.at ?? "", node: <ThreadCard key={`t${i}`} thread={t} now={now} md={md} showCode /> }));
    return list.sort((a, b) => a.at.localeCompare(b.at)).map((x) => x.node);
  }, [view, now, md]);
  return (
    <div className="pull-view-conversation">
      <div className="pull-view-card">
        <Who author={view.author} at={view.created_at} now={now}>
          <span className="pull-view-dim">opened it</span>
        </Who>
        <Body text={view.body} md={md} />
      </div>
      {items}
    </div>
  );
}

const ThreadCard = memo(function ThreadCard({ thread, now, md, showCode }: { thread: PullThread; now: number; md: Md; showCode?: boolean }) {
  const [open, setOpen] = useState(!thread.resolved);
  const line = thread.line ?? thread.original_line;
  return (
    <div className={`pull-view-card pull-view-thread${thread.resolved ? " resolved" : ""}`}>
      <button className="pull-view-thread-head" onClick={() => setOpen(!open)} aria-expanded={open}>
        <span className="pull-view-caret">{open ? "▾" : "▸"}</span>
        <code className="pull-view-path">
          {thread.path}
          {line ? `:${line}` : ""}
        </code>
        {thread.resolved && <span className="chip">Resolved</span>}
        {thread.outdated && <span className="chip">Outdated</span>}
        <span className="spacer" />
        <span className="pull-view-dim">
          {thread.comments.length} comment{thread.comments.length === 1 ? "" : "s"}
        </span>
      </button>
      {open && (
        <>
          {showCode && thread.diff_hunk && <DiffTable lines={hunkTail(thread.diff_hunk)} />}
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

function DiffTable({ lines, threads, now, md }: { lines: DiffLine[]; threads?: Map<number, PullThread[]>; now?: number; md?: Md }) {
  return (
    <table className="pull-diff">
      <tbody>
        {lines.map((l, i) => {
          const here = l.kind !== "del" && l.new !== undefined ? threads?.get(l.new) : undefined;
          return (
            <FragmentRow key={i} line={l}>
              {here?.map((t, j) => (
                <tr key={j} className="pull-diff-thread">
                  <td colSpan={3}>
                    <ThreadCard thread={t} now={now ?? Date.now()} md={md} />
                  </td>
                </tr>
              ))}
            </FragmentRow>
          );
        })}
      </tbody>
    </table>
  );
}

function FragmentRow({ line, children }: { line: DiffLine; children?: React.ReactNode }) {
  if (line.kind === "hunk" || line.kind === "note") {
    return (
      <>
        <tr className={`pull-diff-${line.kind}`}>
          <td colSpan={3}>{line.text}</td>
        </tr>
        {children}
      </>
    );
  }
  const sign = line.kind === "add" ? "+" : line.kind === "del" ? "−" : " ";
  return (
    <>
      <tr className={`pull-diff-${line.kind}`}>
        <td className="pull-diff-no">{line.old ?? ""}</td>
        <td className="pull-diff-no">{line.new ?? ""}</td>
        <td className="pull-diff-code">
          <span className="pull-diff-sign">{sign}</span>
          {line.text}
        </td>
      </tr>
      {children}
    </>
  );
}

const STATUS_MARK = { added: "A", removed: "D", modified: "M", renamed: "R" } as const;

function Files({ view, now, md }: { view: View; now: number; md: Md }) {
  const refs = useRef(new Map<string, HTMLDivElement>());
  const byFile = useMemo(() => {
    const map = new Map<string, PullThread[]>();
    for (const t of view.threads) map.set(t.path, [...(map.get(t.path) ?? []), t]);
    return map;
  }, [view.threads]);
  if (view.files.length === 0) return <div className="pull-view-empty">No files changed.</div>;
  return (
    <div className="pull-view-files">
      <nav className="pull-view-file-list" aria-label="Changed files">
        {view.files.map((f) => {
          const threads = byFile.get(f.path)?.filter((t) => !t.resolved).length ?? 0;
          return (
            <button key={f.path} className="pull-view-file-link" title={f.path} onClick={() => refs.current.get(f.path)?.scrollIntoView({ block: "start" })}>
              <span className={`pull-file-status status-${f.status}`}>{STATUS_MARK[f.status]}</span>
              <span className="pull-view-file-name">{f.path.split("/").pop()}</span>
              {threads > 0 && <span className="pull-view-file-threads">{threads}</span>}
              <span className="diff-add-count">+{f.additions}</span>
              <span className="diff-del-count">−{f.deletions}</span>
            </button>
          );
        })}
      </nav>
      <div className="pull-view-diffs">
        {view.files.map((f) => (
          <div
            key={f.path}
            ref={(el) => {
              if (el) refs.current.set(f.path, el);
              else refs.current.delete(f.path);
            }}
          >
            <FileDiff file={f} threads={byFile.get(f.path) ?? []} now={now} md={md} />
          </div>
        ))}
      </div>
    </div>
  );
}

const FileDiff = memo(function FileDiff({ file, threads, now, md }: { file: PullFile; threads: PullThread[]; now: number; md: Md }) {
  const lines = useMemo(() => (file.patch ? parsePatch(file.patch) : []), [file.patch]);
  const [open, setOpen] = useState(file.status !== "removed");
  const [shown, setShown] = useState(lines.length <= FOLDED_LINES);
  // A thread whose line is still in the diff sits under that line; the rest
  // (outdated, or on a removed line) sit above the diff with their own code.
  const onLines = useMemo(() => {
    const map = new Map<number, PullThread[]>();
    const present = new Set(lines.filter((l) => l.kind !== "del" && l.new !== undefined).map((l) => l.new!));
    for (const t of threads) if (!t.outdated && t.line && present.has(t.line)) map.set(t.line, [...(map.get(t.line) ?? []), t]);
    return map;
  }, [lines, threads]);
  const placed = new Set([...onLines.values()].flat());
  const loose = threads.filter((t) => !placed.has(t));
  return (
    <section className="pull-view-file">
      <button className="pull-view-file-head" onClick={() => setOpen(!open)} aria-expanded={open}>
        <span className="pull-view-caret">{open ? "▾" : "▸"}</span>
        <span className={`pull-file-status status-${file.status}`}>{STATUS_MARK[file.status]}</span>
        <code className="pull-view-path">
          {file.previous_path ? `${file.previous_path} → ` : ""}
          {file.path}
        </code>
        <span className="spacer" />
        <span className="diff-add-count">+{file.additions}</span>
        <span className="diff-del-count">−{file.deletions}</span>
      </button>
      {open && (
        <div className="pull-view-file-body">
          {loose.map((t, i) => (
            <ThreadCard key={i} thread={t} now={now} md={md} showCode />
          ))}
          {!file.patch ? (
            <div className="pull-view-empty">{file.additions + file.deletions === 0 ? "Binary file, or only renamed." : "Too large to show here."}</div>
          ) : shown ? (
            <DiffTable lines={lines} threads={onLines} now={now} md={md} />
          ) : (
            <button className="button ghost small pull-view-show" onClick={() => setShown(true)}>
              Show {lines.length} lines
            </button>
          )}
        </div>
      )}
    </section>
  );
});

function Checks({ view }: { view: View }) {
  if (view.checks.length === 0) return <div className="pull-view-empty">No checks ran on the latest commit.</div>;
  const sorted = [...view.checks].sort((a, b) => CHECK_ORDER[a.state] - CHECK_ORDER[b.state] || a.name.localeCompare(b.name));
  return (
    <ul className="pull-view-checks">
      {sorted.map((c, i) => (
        <li key={i} className={`check-${c.state}`}>
          <span className="pull-view-check-mark">{CHECK_MARK[c.state]}</span>
          <span className="pull-view-check-name">{c.name}</span>
          <span className="pull-view-dim">{c.state}</span>
          {c.url && (
            <button className="button ghost small" onClick={() => openUrl(c.url!).catch(console.error)}>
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
