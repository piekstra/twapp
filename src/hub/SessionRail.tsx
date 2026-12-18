import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { placeMenu } from "./menuPlace";
import { getDarkModeAccentColor } from "../color";
import { dropTarget, groupsOf, hiddenFromList, laneRows, leavesGroup, type Drop, type ListRow } from "./railFilter";
import { LANES, STATE_LABELS, effortsOf, headlineOf, sinceLabel, type CompletedTask, type Lane, type SessionView } from "./api";
import CompletedTasks, { QuickMark } from "./CompletedTasks";
import { forYou, forYouPressing, forYouSummary } from "./forYou";
import { keptOpenBy } from "./quickTask";
import EyeIcon from "./EyeIcon";
import { isRunning, runLabel, watchedLabel, watchers, workRuns } from "./runs";

export function StateDot({ session }: { session: SessionView }) {
  const state = session.status.state;
  const cls = session.attention && state === "your_turn" ? "your_turn unseen" : state;
  return (
    <span
      className={`state-dot state-${cls}`}
      title={`${STATE_LABELS[state]}${session.status.detail ? `: ${session.status.detail}` : ""}`}
    />
  );
}

/** A turning ring and the number of commands the session's agent works on
 * now, and a faint eye while others only watch for something. */
export function RunsChip({ session, now }: { session: SessionView; now: number }) {
  const running = workRuns(session.status.runs, now).filter(isRunning);
  const watching = watchers(session.status.runs, now);
  return (
    <>
      {running.length > 0 && (
        <span className="rail-runs" title={`Running: ${running.map((r) => runLabel(r, now)).join(", ")}`}>
          <svg className="rail-runs-ring" width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
            <circle cx="5" cy="5" r="3.75" fill="none" strokeWidth="1.5" />
            <path d="M5 1.25a3.75 3.75 0 0 1 3.75 3.75" fill="none" strokeWidth="1.5" strokeLinecap="round" />
          </svg>
          {running.length}
          <span className="sr-only"> running</span>
        </span>
      )}
      {watching.length > 0 && (
        <span className="rail-watching" title={`Watching: ${watching.map((r) => watchedLabel(r, now)).join(", ")}`}>
          <EyeIcon />
          <span className="sr-only">{watching.length} watching</span>
        </span>
      )}
    </>
  );
}

/** "blocked 3d · checked 2h" for a blocked session. */
export function blockedLabel(s: SessionView, now: number): string | null {
  if (s.lane !== "blocked" || !s.blocked_since) return null;
  const blocked = `blocked ${sinceLabel(s.blocked_since, now)}`;
  if (!s.checked_at || s.checked_at === s.blocked_since) return blocked;
  return `${blocked} · checked ${sinceLabel(s.checked_at, now)} ago`;
}

interface Props {
  sessions: SessionView[];
  selected: string | null;
  overviewActive: boolean;
  isDark: boolean;
  now: number;
  /** `rail`: a full column. `switcher`: the compact list in a sidebar. */
  variant: "rail" | "switcher";
  collapsedLanes: Lane[];
  onToggleLane: (lane: Lane) => void;
  /** Lanes whose stopped sessions are hidden, and the eye that toggles one. */
  hideStoppedLanes: Lane[];
  onToggleStopped: (lane: Lane) => void;
  onSelect: (key: string) => void;
  onOverview: () => void;
  /** New order for every session, and the lane the moved one landed in. */
  onMove: (keys: string[], moved: string, lane: Lane) => void;
  onSetLane: (key: string, lane: Lane) => void;
  onNew: () => void;
  onPalette: () => void;
  onCollapse: () => void;
  onLayout: () => void;
  /** The side of the window this list sits on, for the collapse arrow. */
  side: "left" | "right";
  /** Render only the header (the sidebar's toolbar) or only the list. */
  part?: "all" | "header" | "list";
  /** Quick tasks archived once done, newest first. */
  completed: CompletedTask[];
  onReopen: (key: string) => Promise<void>;
  /** List a session in its own lane instead of under its starter. */
  onUngroup: (key: string) => void;
}

/** Sessions' efforts, computed once per render of the list. */
let effortCache: { sessions: SessionView[]; efforts: Map<string, string> } | null = null;
function effortMap(sessions: SessionView[]) {
  if (effortCache?.sessions !== sessions) effortCache = { sessions, efforts: effortsOf(sessions) };
  return effortCache.efforts;
}

export default function SessionRail({
  sessions,
  selected,
  overviewActive,
  isDark,
  now,
  variant,
  collapsedLanes,
  onToggleLane,
  hideStoppedLanes,
  onToggleStopped,
  onSelect,
  onOverview,
  onMove,
  onSetLane,
  onNew,
  onPalette,
  onCollapse,
  onLayout,
  side,
  part = "all",
  completed,
  onReopen,
  onUngroup,
}: Props) {
  const [dragKey, setDragKey] = useState<string | null>(null);
  const [drop, setDrop] = useState<{ key: string | null; lane: Lane; after?: boolean } | null>(null);
  const [menu, setMenu] = useState<{ key: string; x: number; y: number } | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const needing = sessions.filter((s) => s.attention);
  const compact = variant === "switcher";

  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    window.addEventListener("click", close);
    window.addEventListener("blur", close);
    return () => {
      window.removeEventListener("click", close);
      window.removeEventListener("blur", close);
    };
  }, [menu]);

  // Keep the menu inside the window: a row near the bottom or the right edge
  // would open it partly off screen.
  useLayoutEffect(() => {
    const el = menuRef.current;
    if (!el || !menu) return;
    const { left, top } = placeMenu({ x: menu.x, y: menu.y }, el.getBoundingClientRect(), { width: window.innerWidth, height: window.innerHeight });
    el.style.left = `${left}px`;
    el.style.top = `${top}px`;
  }, [menu]);

  const lanes = LANES.map(({ lane, label }) => ({
    lane,
    label,
    sessions: sessions.filter((s) => (s.lane ?? "background") === lane),
  }));
  // Rows shown per lane, a session another started listed under it; drops
  // still place a session among every session in its own lane, hidden ones
  // included, so the saved order keeps them.
  const rowsByLane = laneRows(sessions, hideStoppedLanes, selected);
  const shortcutIndex = new Map<string, number>();
  let n = 0;
  for (const l of lanes) {
    if (collapsedLanes.includes(l.lane)) continue;
    for (const r of rowsByLane.get(l.lane)!) shortcutIndex.set(r.session.key, n++);
  }

  const finishDrop = (targetKey: string | null, lane: Lane, after = false) => {
    if (!dragKey) return;
    const ordered = lanes.flatMap((l) => l.sessions.map((s) => s.key)).filter((k) => k !== dragKey);
    let at: number;
    if (targetKey && targetKey !== dragKey) {
      at = ordered.indexOf(targetKey) + (after ? 1 : 0);
    } else {
      // Dropped on a lane's header or its empty space: the end of that lane.
      const laneKeys = lanes.find((l) => l.lane === lane)!.sessions.map((s) => s.key).filter((k) => k !== dragKey);
      const last = laneKeys[laneKeys.length - 1];
      const before = LANES.findIndex((l) => l.lane === lane);
      at = last
        ? ordered.indexOf(last) + 1
        : ordered.filter((k) => {
            const s = sessions.find((x) => x.key === k)!;
            return LANES.findIndex((l) => l.lane === (s.lane ?? "background")) < before;
          }).length;
    }
    ordered.splice(Math.max(0, at), 0, dragKey);
    onMove(ordered, dragKey, lane);
  };

  const groupOf = groupsOf(rowsByLane);
  const dropOn = (s: SessionView): Drop | null => (dragKey ? dropTarget(rowsByLane, sessions, dragKey, s.key) : null);
  // A nested row let go in the 1px gap between two rows of its own group
  // meant to land among them, not to leave the group for the lane's end.
  const strayDrop = (e: React.DragEvent<HTMLDivElement>, lane: Lane) => {
    if (!dragKey || !leavesGroup(rowsByLane, dragKey, null)) return false;
    const group = groupOf.get(dragKey);
    const els = rowsByLane
      .get(lane)!
      .filter((r) => groupOf.get(r.session.key) === group)
      .map((r) => e.currentTarget.querySelector(`:scope > .rail-row[data-key="${CSS.escape(r.session.key)}"]`))
      .filter((el): el is Element => !!el);
    if (els.length === 0) return false;
    return e.clientY >= els[0].getBoundingClientRect().top && e.clientY <= els[els.length - 1].getBoundingClientRect().bottom;
  };
  // A nested row dragged out of its group leaves it, so it shows where it
  // was dropped.
  const dropAt = (key: string | null, lane: Lane, after = false) => {
    if (dragKey && leavesGroup(rowsByLane, dragKey, key)) onUngroup(dragKey);
    finishDrop(key, lane, after);
  };

  const row = ({ session: s, under }: ListRow) => {
    const starter = under ? sessions.find((x) => x.key === under.root) : undefined;
    // A nested row in another lane than its starter's: its own lane decides
    // Move to, the eye and drops, so it is named.
    const ownLane = starter && (s.lane ?? "background") !== (starter.lane ?? "background") ? LANES.find((l) => l.lane === (s.lane ?? "background")) : undefined;
    const accent = s.color ? (isDark ? getDarkModeAccentColor(s.color) : s.color) : undefined;
    const suspended = s.status.state === "suspended";
    const headline = headlineOf(s);
    const blocked = blockedLabel(s, now);
    const waits = forYou([s]);
    const shortcut = shortcutIndex.get(s.key);
    const keptBy = keptOpenBy(s);
    return (
      <div
        key={s.key}
        data-key={s.key}
        className={`rail-row${under ? ` nested${under.last ? " nested-last" : ""}` : ""}${s.key === selected && !overviewActive ? " selected" : ""}${suspended ? " suspended" : ""}${s.attention ? " attention" : ""}${s.lane === "blocked" ? " blocked" : ""}${drop?.key === s.key ? (drop.after ? " drop-target drop-after" : " drop-target") : ""}`}
        onClick={() => onSelect(s.key)}
        onContextMenu={(e) => {
          e.preventDefault();
          setMenu({ key: s.key, x: e.clientX, y: e.clientY });
        }}
        draggable
        onDragStart={() => setDragKey(s.key)}
        onDragOver={(e) => {
          e.stopPropagation();
          const at = dropOn(s);
          // A file dragged in from outside is refused here too, so the page
          // does not open it (see main.tsx).
          if (at || !dragKey) e.preventDefault();
          setDrop(at);
        }}
        onDrop={(e) => {
          e.preventDefault();
          e.stopPropagation();
          const at = dropOn(s);
          if (at) dropAt(at.key, at.lane, at.after);
          setDragKey(null);
          setDrop(null);
        }}
        onDragEnd={() => {
          setDragKey(null);
          setDrop(null);
        }}
        title={compact && headline ? headline : undefined}
      >
        <span className="rail-swatch" style={{ background: accent }} />
        <div className="rail-row-body">
          <div className="rail-row-top">
            <StateDot session={s} />
            <span className="rail-name">{s.name}</span>
            {starter && <span className="sr-only">, listed under {starter.name}</span>}
            {ownLane && (
              <span className="rail-row-lane">
                <span className={`lane-dot lane-dot-${ownLane.lane}`} aria-hidden="true" />
                <span className="rail-row-lane-name">
                  <span className="sr-only">, in </span>
                  {ownLane.label}
                </span>
              </span>
            )}
            {s.quick_task && <QuickMark done={!!s.quick_task.done} />}
            <RunsChip session={s} now={now} />
            {!suspended && !blocked && <span className="rail-since">{sinceLabel(s.status.since, now)}</span>}
            {shortcut !== undefined && shortcut < 9 && <span className="rail-shortcut">⌘{shortcut + 1}</span>}
          </div>
          {blocked && <div className="rail-blocked">{blocked}</div>}
          {waits.total > 0 && <div className={`rail-waiting rail-asks${forYouPressing(waits) ? " decision" : ""}`}>{forYouSummary(waits)}</div>}
          {(s.blockers?.length ?? 0) > 0 && (
            <div className={`rail-waiting${s.attention && s.blockers!.some((b) => b.status === "updated") ? " updated" : ""}`}>
              {s.blockers!.some((b) => b.status === "updated")
                ? `Update on: ${s.blockers!.find((b) => b.status === "updated")!.title}`
                : `Waiting on ${s.blockers!.length === 1 ? s.blockers![0].party || s.blockers![0].title : `${s.blockers!.length} things`}`}
            </div>
          )}
          {!compact && !blocked && (
            <div className="rail-row-meta">
              {s.ticket_key && <span className="chip chip-mono">{s.ticket_key}</span>}
              <span className="rail-state">{STATE_LABELS[s.status.state]}</span>
              {effortMap(sessions).get(s.key) && <span className="rail-effort">{effortMap(sessions).get(s.key)}</span>}
            </div>
          )}
          {s.quick_task?.done && <div className="rail-done-note">{keptBy ? `Done, kept open by ${keptBy}` : "Done, archived when you leave it"}</div>}
          {headline && <div className={`rail-headline${compact ? " one-line" : ""}`}>{headline}</div>}
        </div>
      </div>
    );
  };

  return (
    <nav className={`rail rail-${variant} rail-part-${part}`}>
      {part !== "list" && (
        <div className="rail-header">
          <button className={`rail-home${overviewActive ? " active" : ""}`} onClick={onOverview} title="Overview (⌘0)">
            <span className="rail-home-title">Sessions</span>
            <span className="rail-home-count">{sessions.length}</span>
            {needing.length > 0 && (
              <span className="rail-attention-count" title="Need you">
                {needing.length}
              </span>
            )}
          </button>
          <div className="rail-header-actions">
            <button className="icon-button" onClick={onPalette} title="Switch or open (⌘K)">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
                <circle cx="7" cy="7" r="4.5" />
                <path d="M10.5 10.5L14 14" />
              </svg>
            </button>
            <button className="icon-button" onClick={onNew} title="New session (⌘N)">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
                <path d="M8 3v10M3 8h10" />
              </svg>
            </button>
            <button className="icon-button" onClick={onLayout} title="Layout">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.3">
                <rect x="1.5" y="2.5" width="13" height="11" rx="2" />
                <path d="M6 2.5v11" />
              </svg>
            </button>
            <button className="icon-button" onClick={onCollapse} title="Collapse to a thin bar (⌘\)">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
                {side === "left" ? <path d="M9.5 4.5L6 8l3.5 3.5" /> : <path d="M6.5 4.5L10 8l-3.5 3.5" />}
              </svg>
            </button>
          </div>
        </div>
      )}

      {part !== "header" && (
        <div className="rail-list">
          {sessions.length === 0 && (
            <div className="rail-empty">
              No sessions open.
              <span>⌘N starts one, ⌘K opens an existing one.</span>
            </div>
          )}
          {sessions.length > 0 &&
            lanes.map((l) => {
              const collapsed = collapsedLanes.includes(l.lane);
              const rows = rowsByLane.get(l.lane)!;
              const needs = rows.filter((r) => r.session.attention).length;
              const stopped = l.sessions.filter((s) => s.status.state === "suspended").length;
              // What a click would hide: the selected session and any needing the user stay.
              const wouldHide = l.sessions.filter((s) => hiddenFromList(s, [l.lane], selected)).length;
              const hiding = hideStoppedLanes.includes(l.lane);
              const hidden = l.sessions.filter((s) => hiddenFromList(s, hideStoppedLanes, selected)).length;
              return (
                <div
                  key={l.lane}
                  className={`lane lane-${l.lane}${drop && drop.key === null && drop.lane === l.lane ? " drop-target" : ""}`}
                  onDragOver={(e) => {
                    if (!dragKey) return;
                    e.preventDefault();
                    setDrop(strayDrop(e, l.lane) ? null : { key: null, lane: l.lane });
                  }}
                  onDrop={(e) => {
                    e.preventDefault();
                    if (!strayDrop(e, l.lane)) dropAt(null, l.lane);
                    setDragKey(null);
                    setDrop(null);
                  }}
                >
                  <div className="lane-head-row">
                  <button className="lane-head" onClick={() => onToggleLane(l.lane)}>
                    <svg className={`section-chevron${collapsed ? "" : " open"}`} width="9" height="9" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
                      <path d="M3.5 2l3 3-3 3" />
                    </svg>
                    <span className="lane-title">{l.label}</span>
                    <span className="count">{rows.length}</span>
                    {collapsed && needs > 0 && <span className="rail-attention-count">{needs}</span>}
                  </button>
                  {(stopped > 0 || hiding) && (
                    <button
                      className={`lane-eye${hiding ? " hiding" : ""}`}
                      onClick={() => onToggleStopped(l.lane)}
                      aria-pressed={hiding}
                      aria-label={`Hide stopped sessions in ${l.label}${hiding && hidden > 0 ? ` (${hidden} hidden)` : ""}`}
                      title={
                        hiding
                          ? `Show stopped sessions in ${l.label}${hidden ? ` (${hidden} hidden)` : ""}`
                          : wouldHide > 0
                            ? `Hide the ${wouldHide} stopped session${wouldHide === 1 ? "" : "s"} in ${l.label}`
                            : `Hide stopped sessions in ${l.label} (the selected one and any needing you stay)`
                      }
                    >
                      {hiding ? <EyeOff /> : <Eye />}
                      {hiding && hidden > 0 && <span className="lane-eye-count">{hidden}</span>}
                    </button>
                  )}
                  </div>
                  {!collapsed && rows.map(row)}
                  {!collapsed && rows.length === 0 && hidden === 0 && <div className="lane-empty">Drag a session here</div>}
                  {!collapsed && rows.length === 0 && hidden > 0 && (
                    <div className="lane-empty">
                      {hidden} stopped session{hidden === 1 ? "" : "s"} hidden
                    </div>
                  )}
                </div>
              );
            })}
          <CompletedTasks tasks={completed} now={now} onReopen={onReopen} />
        </div>
      )}

      {menu && (
        <div ref={menuRef} className="context-menu" style={{ left: menu.x, top: menu.y }} onClick={(e) => e.stopPropagation()}>
          <div className="menu-label">Move to</div>
          {LANES.map(({ lane, label }) => {
            const current = sessions.find((s) => s.key === menu.key)?.lane === lane;
            return (
              <button
                key={lane}
                className={`menu-item${current ? " checked" : ""}`}
                onClick={() => {
                  onSetLane(menu.key, lane);
                  setMenu(null);
                }}
              >
                <span className={`lane-dot lane-dot-${lane}`} />
                {label}
              </button>
            );
          })}
          {groupOf.has(menu.key) && groupOf.get(menu.key) !== menu.key && (
            <>
              <div className="menu-separator" />
              <button
                className="menu-item"
                onClick={() => {
                  onUngroup(menu.key);
                  setMenu(null);
                }}
              >
                <span className="menu-item-text">
                  Show on its own
                  <span className="menu-item-hint">Not under the session that started it</span>
                </span>
              </button>
            </>
          )}
        </div>
      )}
    </nav>
  );
}

function Eye() {
  return (
    <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M1.5 8s2.4-4.5 6.5-4.5S14.5 8 14.5 8 12.1 12.5 8 12.5 1.5 8 1.5 8z" />
      <circle cx="8" cy="8" r="2" />
    </svg>
  );
}

function EyeOff() {
  return (
    <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M6.6 3.7A6.6 6.6 0 0 1 8 3.5c4.1 0 6.5 4.5 6.5 4.5a12 12 0 0 1-1.7 2.2M4.2 4.9A11.6 11.6 0 0 0 1.5 8s2.4 4.5 6.5 4.5a6.4 6.4 0 0 0 3.3-.9" />
      <path d="M6.6 6.6a2 2 0 0 0 2.8 2.8" />
      <path d="M2 2l12 12" />
    </svg>
  );
}
