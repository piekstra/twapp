import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { isImageFile } from "../utils/file";
import CopyButton from "./CopyButton";
import Linkify, { ExternalLink, FeedLink } from "./Linkify";
import { RUN_IN_SESSION_EVENT, RUN_IN_SHELL_EVENT, askWhere, askedNames, type RunInSessionDetail, hubApi, isAskedOfTeammate, sinceLabel, type Ask, type AskKind, type SessionView } from "./api";
import type { FeedWait } from "./feedWaits";
import { readImageFile } from "./pictures";
import { followupStart } from "./quickTask";

/** Opens a file in the preview overlay, from the session's directory. */
type Preview = (path: string, session: string) => void;

interface Item {
  ask: Ask;
  session: SessionView;
}

type GroupKey = AskKind | "asked";

const GROUPS: { key: GroupKey; kind: AskKind; label: string; hint: string }[] = [
  { key: "decision", kind: "decision", label: "Decisions", hint: "The session's work waits on your answer" },
  { key: "approval", kind: "approval", label: "Approvals", hint: "Commands the session runs once you approve them" },
  { key: "action", kind: "action", label: "Actions", hint: "Things only you can do" },
  { key: "followup", kind: "followup", label: "Follow-ups", hint: "Work noticed outside the session's scope" },
  { key: "asked", kind: "decision", label: "Waiting on teammates", hint: "Decisions a session asked a teammate in Slack. Their answer goes to the session; you can still answer or drop one here" },
];

function inGroup(ask: Ask, key: GroupKey): boolean {
  return key === "asked" ? isAskedOfTeammate(ask) : ask.kind === key && !isAskedOfTeammate(ask);
}

/** What one item of each kind is called. */
export const KIND_NAMES: Record<AskKind, string> = { decision: "Decision", approval: "Approval", action: "Action", followup: "Follow-up" };

function focusTerminal(onSelect: ((key: string) => void) | undefined, key: string) {
  onSelect?.(key);
  window.dispatchEvent(new CustomEvent("twapp:focus-terminal"));
}

/** One attached file: a picture's thumbnail, or the file's type, and its name. */
function AttachedFile({ path, session, onPreview }: { path: string; session: string; onPreview?: Preview }) {
  const image = isImageFile(path);
  const [src, setSrc] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [small, setSmall] = useState(false);
  useEffect(() => {
    if (!image) return;
    let live = true;
    readImageFile(path, session).then(
      (s) => { if (live) { setSrc(s); setFailed(null); } },
      (e) => { if (live) { setSrc(null); setFailed(String(e instanceof Error ? e.message : e)); } },
    );
    return () => { live = false; };
  }, [path, session, image]);
  const name = path.split("/").pop() || path;
  const type = name.includes(".") ? name.split(".").pop()!.toUpperCase() : "FILE";
  return (
    <button className="image-tile" onClick={() => onPreview?.(path, session)} disabled={!onPreview} title={[path, failed].filter(Boolean).join("\n")}>
      <span className="image-tile-pic">
        {src && (
          <img
            src={src}
            alt=""
            draggable={false}
            className={small ? "pixel" : undefined}
            onLoad={(e) => setSmall(e.currentTarget.naturalWidth > 0 && e.currentTarget.naturalWidth <= 128)}
          />
        )}
        {failed && <span className="image-tile-missing">{failed.startsWith("File not found") ? "Not found" : "No preview"}</span>}
        {!image && <span className="image-tile-missing">{type}</span>}
      </span>
      <span className="image-tile-name">{name}</span>
    </button>
  );
}

/** A command for the user, to copy or, with `shell`, to open typed into a
 * shell tab of the session or, while its agent runs, into the session's own
 * prompt as a `!` command, so the agent sees the output. The window never
 * runs it. With `onRead` a long
 * one scrolls in a box, and `onRead` is called once its end has been shown. */
function CommandLine({ command, label, session, shell, onRead }: { command: string; label: string; session: SessionView; shell: boolean; onRead?: () => void }) {
  const box = useRef<HTMLElement>(null);
  const look = () => {
    const e = box.current;
    if (e && e.clientHeight > 0 && e.scrollTop + e.clientHeight >= e.scrollHeight - 2) onRead?.();
  };
  useLayoutEffect(() => {
    if (!onRead || !box.current) return;
    // Again when its size changes: the window narrows, or the card shows.
    const sizes = new ResizeObserver(look);
    sizes.observe(box.current);
    return () => sizes.disconnect();
  }, [command]);
  const [failed, setFailed] = useState<string | null>(null);
  const [typing, setTyping] = useState(false);
  const agent = session.tabs.some((t) => t.tab === "main" && t.alive);
  const oneLine = !/[\r\n]/.test(command.trim());
  return (
    <div className="ask-command">
      <code ref={box} className={onRead ? "boxed" : undefined} onScroll={onRead && look} tabIndex={onRead ? 0 : undefined}>{command}</code>
      <CopyButton text={command} label={label} />
      {shell && session.tabs.length > 0 && (
        <button
          type="button"
          className="button ghost small"
          aria-label={`Run in a shell tab: ${label}`}
          onClick={() => window.dispatchEvent(new CustomEvent(RUN_IN_SHELL_EVENT, { detail: { key: session.key, command } }))}
          title="Open a shell tab in the session with this command typed in, for you to check and run with Enter"
        >
          Run in a shell tab
        </button>
      )}
      {shell && agent && oneLine && (
        <button
          type="button"
          className="button ghost small"
          aria-label={`Run in session: ${label}`}
          // Not `disabled`, which would drop the keyboard focus on a refusal.
          aria-disabled={typing}
          onClick={() => {
            if (typing) return;
            setFailed(null);
            setTyping(true);
            const detail: RunInSessionDetail = { key: session.key, command, fail: setFailed, settled: () => setTyping(false) };
            window.dispatchEvent(new CustomEvent(RUN_IN_SESSION_EVENT, { detail }));
          }}
          title="Type this into the session's prompt as a ! command, for you to check and run with Enter. The agent sees what it prints."
        >
          Run in session
        </button>
      )}
      {failed && <div className="blocker-error ask-command-error" role="alert">{failed}</div>}
    </div>
  );
}

/** One item with the ways to answer it. */
export function AskRow({ ask, session, now, showSession, onSelect, onPreview, onAct, compact = false }: Item & {
  now: number;
  showSession?: boolean;
  onSelect?: (key: string) => void;
  onPreview?: Preview;
  /** Called as the user answers. */
  onAct?: () => void;
  /** On the card over a session: the context folded, a long command in a box
   * that must be read to its end before it can be approved. */
  compact?: boolean;
}) {
  const [unfolded, setUnfolded] = useState(false);
  const [read, setRead] = useState(!compact || !ask.command);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [answer, setAnswer] = useState("");
  const running = session.tabs.some((t) => t.tab === "main" && t.alive);
  const where = askWhere(ask, session.slack);
  const run = async (fn: () => Promise<unknown>) => {
    onAct?.();
    setBusy(true);
    setError(null);
    try {
      await fn();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  const close = (outcome: "answered" | "done" | "dropped" | "here" | "yours", text: string | null, send: boolean) =>
    run(async () => {
      const sent = await hubApi.askClose(session.key, ask.id, outcome, text, send);
      if (sent) focusTerminal(onSelect, session.key);
    });
  const link = ask.reference && /^https?:\/\//.test(ask.reference) ? ask.reference : null;
  const recommended = ask.recommendation?.choice ?? null;
  const recommendedIndex = recommended ? (ask.options ?? []).indexOf(recommended) : -1;
  const recommendedLabel = recommendedIndex >= 0 ? `${recommendedIndex + 1}. ${recommended}` : recommended;
  return (
    <div className={`ask-row ask-${isAskedOfTeammate(ask) ? "asked" : ask.kind}`}>
      <div className="ask-top">
        <span className="ask-title"><Linkify text={ask.title} /></span>
        <span className="ask-age" title={new Date(ask.created_at).toLocaleString()}>{sinceLabel(ask.created_at, now)}</span>
      </div>
      {(ask.facts?.length ?? 0) > 0 && (
        <dl className="ask-facts">
          {ask.facts!.map((f, i) => (
            <div key={i} className="ask-fact">
              <dt>{f.label}</dt>
              <dd><Linkify text={f.value} /></dd>
            </div>
          ))}
        </dl>
      )}
      {ask.context && !compact && <div className="ask-context"><Linkify text={ask.context} /></div>}
      {ask.context && compact && (
        <div className={`ask-context-fold${unfolded ? " open" : ""}`}>
          <div className="ask-context"><Linkify text={ask.context} /></div>
          {/* One button for both, so the keyboard stays on it. */}
          <button className="link-button" aria-expanded={unfolded} onClick={() => setUnfolded(!unfolded)}>{unfolded ? "Less" : "More"}</button>
        </div>
      )}
      {ask.kind === "decision" && recommended && (
        <div className="ask-recommend">
          <span className="ask-recommend-label"><span aria-hidden="true">★ </span>Recommended: {recommendedLabel}</span>
          {ask.recommendation?.why && <span className="ask-recommend-why"><Linkify text={ask.recommendation.why} /></span>}
        </div>
      )}
      {(ask.attachments?.length ?? 0) > 0 && (
        <div className="ask-files">
          {ask.attachments!.map((path) => <AttachedFile key={path} path={path} session={session.key} onPreview={onPreview} />)}
        </div>
      )}
      {(ask.after || ask.reference || showSession) && (
        <div className="ask-meta">
          {ask.after && <span className="ask-after">After: <Linkify text={ask.after} /></span>}
          {ask.reference && (link ? <ExternalLink url={link} /> : <span className="chip chip-mono">{ask.reference}</span>)}
          {showSession && (
            <button className="link-button" onClick={() => onSelect?.(session.key)} title="Go to the session">{session.name}</button>
          )}
        </div>
      )}
      {ask.command && <CommandLine command={ask.command} label={ask.title} session={session} shell={ask.kind !== "approval"} onRead={compact && (ask.kind === "approval" || ask.kind === "action") ? () => setRead(true) : undefined} />}
      {ask.kind === "approval" && ask.cwd && (
        <div className="ask-meta">
          <span className="ask-after">Runs in {ask.cwd}{ask.expires_at ? `, asked until ${new Date(ask.expires_at).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}` : ""}</span>
        </div>
      )}
      {ask.kind === "approval" && !read && <div className="ask-note">Scroll to the end of the command to approve it.</div>}
      {ask.kind === "action" && running && !read && <div className="ask-note">Scroll to the end of the command to hand it back.</div>}
      {error && <div className="blocker-error">{error}</div>}
      <div className="ask-actions">
        {ask.kind === "approval" && (
          <>
            <button className="button primary small" disabled={busy || !read} onClick={() => close("done", null, false)} title={read ? "The session runs exactly this command, once" : "Scroll to the end of the command first"}>Approve</button>
            <input
              className="input ask-answer"
              placeholder="What to change, if you deny it"
              value={answer}
              onChange={(e) => setAnswer(e.target.value)}
              onKeyDown={(e) => { if (e.key === "Enter" && answer.trim()) close("dropped", answer.trim(), false); }}
            />
            <button className="button small" disabled={busy} onClick={() => close("dropped", answer.trim() || null, false)} title="The session is told, with what you wrote">Deny</button>
          </>
        )}
        {ask.kind === "decision" && (
          <>
            {(ask.options ?? []).map((o) => (
              <button key={o} className={`button small ask-option${o === recommended ? " recommended" : ""}`} disabled={busy} onClick={() => close("answered", o, true)} title={running ? "Answer, and paste the answer into the session for you to send" : "Record the answer"}>
                {o === recommended ? <span><span aria-hidden="true">★ </span>{o}<span className="sr-only"> (recommended)</span></span> : o}
              </button>
            ))}
            <input
              className="input ask-answer"
              placeholder={(ask.options?.length ?? 0) > 0 ? "Or answer in your words" : "Your answer"}
              value={answer}
              onChange={(e) => setAnswer(e.target.value)}
              onKeyDown={(e) => { if (e.key === "Enter" && answer.trim()) close("answered", answer.trim(), true); }}
            />
            {answer.trim() && <button className="button primary small" disabled={busy} onClick={() => close("answered", answer.trim(), true)}>Answer</button>}
          </>
        )}
        {ask.kind === "action" && (
          <>
            {running && (
              <button
                className="button small"
                disabled={busy || !read}
                onClick={() => close("yours", null, true)}
                title={read ? "Ask the session to do this step and its exact command itself, with your go-ahead" : "Scroll to the end of the command first"}
              >
                Do it for me
              </button>
            )}
            <button className="button small" disabled={busy} onClick={() => close("done", null, false)}>Done</button>
            {running && (
              <button className="button ghost small" disabled={busy} onClick={() => close("done", null, true)} title="Mark it done and paste a note saying so into the session, for you to send">
                Done, tell the session
              </button>
            )}
          </>
        )}
        {ask.kind === "followup" && (
          <>
            <button
              className="button small"
              disabled={busy}
              onClick={() => run(async () => { const key = await hubApi.askStartSession(session.key, ask.id); onSelect?.(key); })}
              title={followupStart(ask.size).title}
            >
              {followupStart(ask.size).label}
            </button>
            {running && (
              <button
                className="button small"
                disabled={busy}
                onClick={() => close("here", null, true)}
                title="Paste this follow-up into its own session, for you to review and send"
              >
                Work on it here
              </button>
            )}
            <button className="button ghost small" disabled={busy} onClick={() => close("done", null, false)}>Done</button>
          </>
        )}
        {ask.kind !== "approval" && <button className="button ghost small" disabled={busy} onClick={() => close("dropped", null, false)} title="No longer needed">Drop</button>}
      </div>
      {isAskedOfTeammate(ask) && <div className="ask-note">Asked of {askedNames(ask)} in Slack; waiting on their answer. You can still answer or drop it.</div>}
      {ask.kind === "decision" && !running && <div className="ask-note">The session is not running; the answer is recorded for its agent to read.</div>}
      {where && (
        <div className="ask-note">
          {where.link ? <ExternalLink url={where.link} label={where.text} /> : where.text}
        </div>
      )}
    </div>
  );
}

/** What a program waits on the user for. Its command is copied or typed into a
 * shell, never run by the window. */
function WaitRow({ wait, session, showSession, onSelect }: { wait: FeedWait; session: SessionView; showSession?: boolean; onSelect?: (key: string) => void }) {
  return (
    <div className="ask-row ask-wait">
      <div className="ask-top">
        <span className="ask-title">{wait.label}</span>
      </div>
      {wait.msg && <div className="ask-context">{wait.msg}</div>}
      <div className="ask-meta">
        <span className="ask-after">Asked by {wait.program}{wait.title ? `: ${wait.title}` : ""}</span>
        {showSession && (
          <button className="link-button" onClick={() => onSelect?.(session.key)} title="Go to the session">{session.name}</button>
        )}
      </div>
      {wait.url && <div className="ask-meta"><FeedLink url={wait.url} label="Open" /></div>}
      {wait.command && <CommandLine command={wait.command} label={wait.label} session={session} shell />}
    </div>
  );
}

/** Programs waiting on the user first, then open asks grouped by kind, decisions first, oldest first within a kind. */
export default function AskList({ items, waits = [], now, showSession, onSelect, onPreview, folded = [] }: {
  items: Item[];
  /** What programs the agent runs wait on the user for. */
  waits?: { wait: FeedWait; session: SessionView }[];
  now: number;
  showSession?: boolean;
  onSelect?: (key: string) => void;
  /** Opens an attached file. */
  onPreview?: Preview;
  /** Kinds whose group starts folded. */
  folded?: AskKind[];
}) {
  const [open, setOpen] = useState<Partial<Record<GroupKey, boolean>>>({});
  return (
    <div className="ask-list">
      {waits.length > 0 && (
        <div className="ask-group">
          <div className="ask-group-head static" title="Programs the agent runs that wait on you. Each leaves the list when its program moves on">
            Waiting programs<span className="count">{waits.length}</span>
          </div>
          {waits.map(({ wait, session }) => (
            <WaitRow key={`${session.key}:${wait.key}`} wait={wait} session={session} showSession={showSession} onSelect={onSelect} />
          ))}
        </div>
      )}
      {GROUPS.map((g) => {
        const rows = items.filter((i) => inGroup(i.ask, g.key)).sort((a, b) => a.ask.created_at.localeCompare(b.ask.created_at));
        if (rows.length === 0) return null;
        const isOpen = open[g.key] ?? !folded.includes(g.kind);
        return (
          <div key={g.key} className="ask-group">
            <button className="ask-group-head" title={g.hint} aria-expanded={isOpen} onClick={() => setOpen((o) => ({ ...o, [g.key]: !isOpen }))}>
              <svg className={`section-chevron${isOpen ? " open" : ""}`} width="8" height="8" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round"><path d="M3.5 2l3 3-3 3" /></svg>
              {g.label}<span className="count">{rows.length}</span>
            </button>
            {isOpen && rows.map(({ ask, session }) => (
              <AskRow key={`${session.key}:${ask.id}`} ask={ask} session={session} now={now} showSession={showSession} onSelect={onSelect} onPreview={onPreview} />
            ))}
          </div>
        );
      })}
    </div>
  );
}
