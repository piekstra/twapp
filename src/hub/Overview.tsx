import { useEffect, useState } from "react";
import { getDarkModeAccentColor } from "../color";
import { STATE_LABELS, compactNumber, effortsOf, headlineOf, hubApi, sinceLabel, usageShare, type Lane, type SessionResources, type SessionView, type Triage, type UsageReport } from "./api";
import { StateDot, blockedLabel } from "./SessionRail";
import BlockerList, { blockersOf } from "./BlockerList";
import AskList, { asksOf } from "./AskList";
import { feedWaitsOf } from "./feedWaits";
import YakReport from "./YakReport";
import Journal from "./Journal";
import Board from "./Board";
import Resources from "./Resources";
import Linkify from "./Linkify";
import { moveInGroup, overviewLanes, type DropSide } from "./overviewOrder";

interface Props {
  /** The session that was showing before the overview opened. */
  returnTo: SessionView | null;
  onReturn: () => void;
  sessions: SessionView[];
  isDark: boolean;
  now: number;
  onSelect: (key: string) => void;
  /** Open a file in the preview overlay, from a session's directory. */
  onPreview: (path: string, session: string) => void;
  /** New order for every session after a card was dragged within its group. */
  onMove: (keys: string[], moved: string, lane: Lane) => void;
  /** Stop a session's main terminal, keeping it in the window. */
  onStop: (key: string) => Promise<void>;
  resources: Record<string, SessionResources | null>;
  onOpenLibrary: () => void;
  library: React.ReactNode;
  showLibrary: boolean;
  setShowLibrary: (show: boolean) => void;
}

export default function Overview({
  returnTo,
  onReturn,
  sessions,
  isDark,
  now,
  onSelect,
  onPreview,
  onMove,
  onStop,
  resources,
  library,
  showLibrary,
  setShowLibrary,
}: Props) {
  const [triage, setTriage] = useState<Triage | null>(null);
  const [showYaks, setShowYaks] = useState(false);
  const [showJournal, setShowJournal] = useState(false);
  const [showBoard, setShowBoard] = useState(false);
  const [showResources, setShowResources] = useState(false);
  // The card being dragged, and the card and side it would land on.
  const [dragKey, setDragKey] = useState<string | null>(null);
  const [drop, setDrop] = useState<{ key: string; side: DropSide } | null>(null);
  // Preserve existing folds while introducing Parked as a folded lane.
  const [folded, setFoldedState] = useState<string[]>(() => {
    try {
      const saved = JSON.parse(localStorage.getItem("twapp-overview-folded-v2") ?? "null");
      if (Array.isArray(saved)) return saved;
      const old = JSON.parse(localStorage.getItem("twapp-overview-folded") ?? "null");
      return Array.isArray(old) ? [...new Set([...old, "parked"])] : ["blocked", "parked"];
    } catch {
      return ["blocked", "parked"];
    }
  });
  const toggleFold = (id: string) =>
    setFoldedState((prev) => {
      const next = prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id];
      try {
        localStorage.setItem("twapp-overview-folded-v2", JSON.stringify(next));
      } catch {
        // Folding still works for this visit.
      }
      return next;
    });
  const [waitingFold, setWaitingFold] = useState<boolean | null>(null);
  const [checkingAll, setCheckingAll] = useState(false);
  const [askingAll, setAskingAll] = useState(false);
  const [checkAllResult, setCheckAllResult] = useState<string | null>(null);
  const [finding, setFinding] = useState(false);
  const [findResult, setFindResult] = useState<string | null>(null);
  const findRelated = async () => {
    setFinding(true);
    setFindResult(null);
    try {
      const found = await hubApi.findEfforts();
      setFindResult(found === 0 ? "No related sessions found." : `Found ${found} effort${found === 1 ? "" : "s"}.`);
    } catch (e) {
      setFindResult(String(e));
    } finally {
      setFinding(false);
    }
  };
  const [triaging, setTriaging] = useState(false);
  const [triageError, setTriageError] = useState<string | null>(null);

  const [usage, setUsage] = useState<UsageReport | null>(null);
  useEffect(() => {
    hubApi.usage(7).then(setUsage).catch(() => setUsage(null));
  }, [triage]);

  useEffect(() => {
    if (!returnTo || showLibrary) return;
    const onKey = (e: KeyboardEvent) => {
      // Only a bare Escape on the page itself, not one closing a dialog or
      // clearing an input.
      if (e.key === "Escape" && !e.defaultPrevented && e.target === document.body) onReturn();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [returnTo, showLibrary, onReturn]);

  const running = sessions.filter((s) => s.status.state !== "suspended");
  const needing = sessions.filter((s) => s.attention);
  const working = sessions.filter((s) => s.status.state === "working").length;
  const byKey = new Map(sessions.map((s) => [s.key, s]));

  const runTriage = async () => {
    setTriaging(true);
    setTriageError(null);
    try {
      setTriage(await hubApi.triage());
    } catch (e) {
      setTriageError(String(e));
    } finally {
      setTriaging(false);
    }
  };

  const endDrag = () => {
    setDragKey(null);
    setDrop(null);
  };

  /** `group`: the keys of the cards this one shares a grid with. */
  const card = (s: SessionView, group: string[], showEffort = false) => {
    const accent = s.color ? (isDark ? getDarkModeAccentColor(s.color) : s.color) : undefined;
    const target = drop?.key === s.key ? ` drop-${drop.side}` : "";
    // Checked against the group as it is now, so a card that moved to another
    // lane or effort during the drag is no longer a target.
    const accepts = () => !!dragKey && dragKey !== s.key && group.includes(dragKey);
    const sideOf = (e: React.DragEvent<HTMLElement>): DropSide => {
      const rect = e.currentTarget.getBoundingClientRect();
      return e.clientX < rect.left + rect.width / 2 ? "before" : "after";
    };
    // WebKit decides whether a drop is allowed from dragenter alone when the
    // pointer crosses into an element inside the card, so both accept it.
    const over = (e: React.DragEvent<HTMLElement>) => {
      if (!accepts()) {
        if (drop?.key === s.key) setDrop(null);
        return;
      }
      e.preventDefault();
      e.dataTransfer.dropEffect = "move";
      const side = sideOf(e);
      if (drop?.key !== s.key || drop.side !== side) setDrop({ key: s.key, side });
    };
    return (
      <button
        key={s.key}
        className={`overview-card state-${s.status.state}${s.attention ? " attention" : ""}${dragKey === s.key ? " dragging" : ""}${target}`}
        onClick={() => onSelect(s.key)}
        draggable
        onDragStart={(e) => {
          e.dataTransfer.effectAllowed = "move";
          e.dataTransfer.setData("text/plain", s.key);
          setDragKey(s.key);
        }}
        onDragEnter={over}
        onDragOver={over}
        onDragLeave={(e) => {
          if (drop?.key === s.key && !e.currentTarget.contains(e.relatedTarget as Node | null)) setDrop(null);
        }}
        onDrop={(e) => {
          e.preventDefault();
          const keys = dragKey && accepts() ? moveInGroup(sessions.map((x) => x.key), group, dragKey, s.key, sideOf(e)) : null;
          if (dragKey && keys) onMove(keys, dragKey, s.lane ?? "background");
          endDrag();
        }}
        onDragEnd={endDrag}
      >
        <span className="overview-card-accent" style={{ background: accent }} />
        <div className="overview-card-top">
          <StateDot session={s} />
          <span className="overview-card-name">{s.name}</span>
          {s.ticket_key && <span className="chip chip-mono">{s.ticket_key}</span>}
        </div>
        {showEffort && efforts.get(s.key) && <div className="overview-card-effort">{efforts.get(s.key)}</div>}
        <div className="overview-card-state">
          {STATE_LABELS[s.status.state]}
          {s.status.state !== "suspended" && ` for ${sinceLabel(s.status.since, now)}`}
          {s.status.detail && ` · ${s.status.detail}`}
        </div>
        {blockedLabel(s, now) && <div className="overview-card-blocked">{blockedLabel(s, now)}</div>}
        {headlineOf(s) && <div className="overview-card-headline"><Linkify text={headlineOf(s)} /></div>}
        {s.summary?.doing && <div className="overview-card-doing"><Linkify text={s.summary.doing} /></div>}
        {s.summary?.needs_user && (
          <div className="overview-card-needs">
            <span className="summary-needs-label">Needs from you</span>
            <Linkify text={s.summary.needs_user} />
          </div>
        )}
      </button>
    );
  };

  const efforts = effortsOf(sessions);
  const lanes = overviewLanes(sessions, efforts);

  const waiting = blockersOf(sessions);
  const asks = asksOf(sessions);
  const feedWaiting = feedWaitsOf(sessions);
  const decisions = asks.filter((a) => a.ask.kind === "decision");
  const approvals = asks.filter((a) => a.ask.kind === "approval");
  const [asksOpen, setAsksOpen] = useState(false);
  const updatedWaiting = waiting.filter((b) => b.blocker.status === "updated");
  const waitingOpen = waitingFold ?? updatedWaiting.length > 0;
  const checkable = waiting.filter((b) => b.blocker.check);
  const unapprovedChecks = checkable.filter((b) => !b.blocker.check_approved);
  /** `unapproved`: what to do with checks not approved yet: skip them, run them once, or approve them. */
  const checkAll = async (unapproved: "skip" | "once" | "approve") => {
    setAskingAll(false);
    const runs = unapproved === "skip" ? checkable.filter((b) => b.blocker.check_approved) : checkable;
    setCheckingAll(true);
    setCheckAllResult(null);
    const results: ("changed" | "same" | "failed")[] = [];
    const queue = [...runs];
    await Promise.all(
      Array.from({ length: Math.min(4, queue.length) }, async () => {
        for (let b = queue.shift(); b; b = queue.shift()) {
          const approved = b.blocker.check_approved;
          results.push(
            await hubApi
              .blockerCheck(b.session.key, b.blocker.id, !approved && unapproved === "approve", !approved && unapproved === "once", b.blocker.check ?? null)
              .then((changed): "changed" | "same" => (changed ? "changed" : "same"))
              .catch(() => "failed" as const),
          );
        }
      }),
    );
    const n = (r: string) => results.filter((x) => x === r).length;
    const skipped = checkable.length - runs.length;
    setCheckAllResult(
      [
        `Checked ${results.length}: ${n("changed")} changed`,
        n("failed") > 0 && `${n("failed")} failed`,
        skipped > 0 && `${skipped} skipped, not approved`,
      ]
        .filter(Boolean)
        .join(", ") + ".",
    );
    setCheckingAll(false);
  };
  const parties = [...waiting.reduce((m, b) => m.set(b.blocker.party || "Unnamed", (m.get(b.blocker.party || "Unnamed") ?? 0) + 1), new Map<string, number>())];

  return (
    <div className="overview">
      <div className="overview-tabs">
        <button className={`overview-tab${!showLibrary && !showYaks && !showJournal && !showBoard && !showResources ? " active" : ""}`} onClick={() => { setShowYaks(false); setShowJournal(false); setShowBoard(false); setShowResources(false); setShowLibrary(false); }}>
          Open sessions
        </button>
        <button className={`overview-tab${showBoard && !showLibrary ? " active" : ""}`} onClick={() => { setShowLibrary(false); setShowYaks(false); setShowJournal(false); setShowResources(false); setShowBoard(true); }} title="Pull requests and tickets across sessions, who waits on them and what sessions reported">
          Board
        </button>
        <button className={`overview-tab${showResources && !showLibrary ? " active" : ""}`} onClick={() => { setShowLibrary(false); setShowYaks(false); setShowJournal(false); setShowBoard(false); setShowResources(true); }} title="Memory, CPU and disk each session takes, and the running ones that sit idle">
          Resources
        </button>
        <button className={`overview-tab${showLibrary ? " active" : ""}`} onClick={() => { setShowYaks(false); setShowJournal(false); setShowBoard(false); setShowResources(false); setShowLibrary(true); }}>
          All sessions
        </button>
        <button className={`overview-tab${showJournal && !showLibrary ? " active" : ""}`} onClick={() => { setShowLibrary(false); setShowYaks(false); setShowBoard(false); setShowResources(false); setShowJournal(true); }} title="What each work day came to, across every session">
          Journal
        </button>
        <button className={`overview-tab${showYaks && !showLibrary && !showJournal ? " active" : ""}`} onClick={() => { setShowLibrary(false); setShowJournal(false); setShowBoard(false); setShowResources(false); setShowYaks(true); }} title="Tangents your sessions took, across sessions and days">
          Yaks
        </button>
        {returnTo && (
          <button className="overview-return" onClick={onReturn} title="Back to the session you were viewing (⌘0 or Esc)">
            <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
              <path d="M9.5 3.5L5 8l4.5 4.5" />
            </svg>
            Back to <strong>{returnTo.name}</strong>
          </button>
        )}
      </div>

      {showLibrary ? (
        <div className="overview-library">{library}</div>
      ) : showJournal ? (
        <div className="overview-body">
          <Journal onSelect={onSelect} />
        </div>
      ) : showYaks ? (
        <div className="overview-body">
          <YakReport onSelect={onSelect} />
        </div>
      ) : showBoard ? (
        <div className="overview-body">
          <Board sessions={sessions} now={now} onSelect={onSelect} />
        </div>
      ) : showResources ? (
        <div className="overview-body">
          <Resources sessions={sessions} resources={resources} now={now} onSelect={onSelect} onStop={onStop} />
        </div>
      ) : (
        <div className="overview-body">
          <div className="overview-summary-row">
            <div className="overview-stat">
              <span className="overview-stat-value">{needing.length}</span>
              <span className="overview-stat-label">need you</span>
            </div>
            <div className="overview-stat">
              <span className="overview-stat-value">{working}</span>
              <span className="overview-stat-label">working</span>
            </div>
            <div className="overview-stat">
              <span className="overview-stat-value">{running.length}</span>
              <span className="overview-stat-label">running</span>
            </div>
            <div className="overview-triage-action">
              <button className="triage-button" onClick={runTriage} disabled={triaging || running.length === 0}>
                {triaging ? "Reading your sessions..." : "Triage"}
              </button>
              <span className="triage-hint">Suggests which sessions to look at first. It changes nothing.</span>
            </div>
            <div className="overview-triage-action">
              <button className="triage-button secondary" onClick={findRelated} disabled={finding || sessions.length < 2}>
                {finding ? "Reading your sessions..." : "Find related sessions"}
              </button>
              <span className="triage-hint">
                {findResult ?? "Groups sessions that serve the same larger effort. Efforts you set stay."}
              </span>
            </div>
          </div>

          {usage && (
            <div className="usage-line" title="Summaries and Triage run your configured harness headless with a small model. Tokens count input, cache writes and output, the same way for twapp and for your sessions; cache reads are left out. Set summaries.provider: off or summaries.daily_limit in config.yaml to change this.">
              <span className="eyebrow">Smart features, last {usage.days} days</span>
              <span>
                {usage.summaries} summaries, {usage.triages} triage{usage.efforts ? `, ${usage.efforts} grouping` : ""} · {compactNumber(usage.tokens)} tokens
                {usageShare(usage) && <> · <strong>{usageShare(usage)}</strong> of your Claude tokens ({compactNumber(usage.claude_session_tokens ?? 0)})</>}
                {" "}· today {usage.calls_today} of {usage.daily_limit} calls
                {usage.cost_usd > 0 && <> · about ${usage.cost_usd.toFixed(2)} at API rates</>}
              </span>
            </div>
          )}
          {triageError && <div className="triage-error">{triageError}</div>}
          {triage && (
            <div className="triage-result">
              <div className="triage-result-header">
                <span>Suggested order</span>
                <button className="triage-dismiss" onClick={() => setTriage(null)}>&times;</button>
              </div>
              <ol className="triage-list">
                {triage.order.map((item) => {
                  const s = byKey.get(item.key);
                  if (!s) return null;
                  return (
                    <li key={item.key} className="triage-item" onClick={() => onSelect(item.key)}>
                      <StateDot session={s} />
                      <span className="triage-name">{s.name}</span>
                      <span className="triage-reason">{item.reason}</span>
                    </li>
                  );
                })}
              </ol>
              {triage.observations.length > 0 && (
                <ul className="triage-observations">
                  {triage.observations.map((o, i) => (
                    <li key={i}>{o}</li>
                  ))}
                </ul>
              )}
            </div>
          )}

          {asks.length + feedWaiting.length > 0 && (
            <section className="overview-waiting">
              <button className="overview-lane-head overview-fold" onClick={() => setAsksOpen(!asksOpen)}>
                <svg className={`section-chevron${asksOpen ? " open" : ""}`} width="9" height="9" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round"><path d="M3.5 2l3 3-3 3" /></svg>
                For you
                <span className="count">{asks.length + feedWaiting.length}</span>
                {feedWaiting.length > 0 && <span className="ask-badge">{feedWaiting.length} waiting program{feedWaiting.length > 1 ? "s" : ""}</span>}
                {approvals.length > 0 && <span className="ask-badge">{approvals.length} approval{approvals.length > 1 ? "s" : ""}</span>}
                {decisions.length > 0 && <span className="ask-badge">{decisions.length} decision{decisions.length > 1 ? "s" : ""}</span>}
                {!asksOpen && (
                  <span className="overview-waiting-parties">
                    {[
                      ["action", "action"],
                      ["followup", "follow-up"],
                    ]
                      .map(([k, label]) => [asks.filter((a) => a.ask.kind === k).length, label] as const)
                      .filter(([n]) => n > 0)
                      .map(([n, label]) => `${n} ${label}${n > 1 ? "s" : ""}`)
                      .join(" · ")}
                  </span>
                )}
              </button>
              {asksOpen && <AskList items={asks} waits={feedWaiting} now={now} showSession onSelect={onSelect} onPreview={onPreview} folded={["action", "followup"]} />}
            </section>
          )}

          {waiting.length > 0 && (
            <section className="overview-waiting">
              <div className="overview-waiting-head">
              <button className="overview-lane-head overview-fold" onClick={() => setWaitingFold(!waitingOpen)}>
                <svg className={`section-chevron${waitingOpen ? " open" : ""}`} width="9" height="9" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round"><path d="M3.5 2l3 3-3 3" /></svg>
                Waiting on
                <span className="count">{waiting.length}</span>
                {updatedWaiting.length > 0 && <span className="blocker-badge">{updatedWaiting.length} updated</span>}
                {!waitingOpen && (
                  <span className="overview-waiting-parties">
                    {parties.map(([party, n]) => `${party} ${n}`).join(" · ")}
                  </span>
                )}
              </button>
              {checkable.length > 0 && (
                <button
                  className="button ghost small"
                  disabled={checkingAll}
                  onClick={() => (unapprovedChecks.length > 0 ? setAskingAll((v) => !v) : checkAll("skip"))}
                  title="Run every blocker check now"
                >
                  {checkingAll ? "Checking" : "Check all"}
                </button>
              )}
              </div>
              {askingAll && (
                <div className="check-ask">
                  <div className="check-ask-text">
                    {unapprovedChecks.length === 1 ? "This check runs" : `These ${unapprovedChecks.length} checks run`} commands the sessions' agents wrote, on your
                    machine, and {unapprovedChecks.length === 1 ? "has" : "have"} not been approved yet:
                    {unapprovedChecks.map((b) => (
                      <span key={`${b.session.key}:${b.blocker.id}`} className="check-ask-item">
                        <span className="check-ask-session">{b.session.name}</span>
                        <code>{b.blocker.check}</code>
                      </span>
                    ))}
                    twapp can also run them every hour and tell you when their output changes.
                  </div>
                  <div className="check-ask-actions">
                    <button className="button ghost small" onClick={() => setAskingAll(false)}>Cancel</button>
                    {unapprovedChecks.length < checkable.length && (
                      <button className="button ghost small" onClick={() => checkAll("skip")}>Approved only</button>
                    )}
                    <button className="button ghost small" onClick={() => checkAll("once")}>Run all once</button>
                    <button className="button primary small" onClick={() => checkAll("approve")}>Run all now and every hour</button>
                  </div>
                </div>
              )}
              {checkAllResult && <div className="overview-check-result">{checkAllResult}</div>}
              {waitingOpen && <BlockerList items={waitingFold ? waiting : updatedWaiting} now={now} showSession onSelect={onSelect} />}
              {waitingOpen && !waitingFold && waiting.length > updatedWaiting.length && (
                <button className="link-button overview-show-all" onClick={() => setWaitingFold(true)}>Show all {waiting.length}</button>
              )}
            </section>
          )}

          {sessions.length === 0 ? (
            <div className="overview-empty">
              No sessions are open. Open one from <button className="link-button" onClick={() => setShowLibrary(true)}>All sessions</button> or press ⌘N.
            </div>
          ) : (
            lanes.map((l) => {
              const isFolded = folded.includes(l.lane);
              const needs = l.sessions.filter((s) => s.attention).length;
              return (
                <section key={l.lane} className={`overview-lane lane-${l.lane}`}>
                  <button className="overview-lane-head overview-fold" onClick={() => toggleFold(l.lane)}>
                    <svg className={`section-chevron${!isFolded ? " open" : ""}`} width="9" height="9" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round"><path d="M3.5 2l3 3-3 3" /></svg>
                    <span className={`lane-dot lane-dot-${l.lane}`} />
                    {l.label}
                    <span className="count">{l.sessions.length}</span>
                    {isFolded && needs > 0 && <span className="rail-attention-count">{needs}</span>}
                  </button>
                  {!isFolded &&
                    l.groups.map((g) => (
                      <div key={g.name ?? "none"} className="overview-effort">
                        {g.name && <div className="overview-effort-head">{g.name}</div>}
                        <div className="overview-grid">{g.sessions.map((s) => card(s, g.sessions.map((x) => x.key), !g.name))}</div>
                      </div>
                    ))}
                </section>
              );
            })
          )}
        </div>
      )}
    </div>
  );
}
