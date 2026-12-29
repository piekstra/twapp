import { useState } from "react";
import type { DiskState } from "./api";

const GB = 1_000_000_000;
/** Free space must climb this far over the warning threshold before a dismissed note can come back (as the window's warnings to sessions). */
const REARM_MARGIN = 5 * GB;

type Level = DiskState["level"];
const RANK: Record<Level, number> = { ok: 0, low: 1, critical: 2 };

export const gb = (bytes: number) => `${Math.round(bytes / GB)} GB`;

/** When the disk guard last ran and what it removed. */
export function guardText(disk: DiskState, nowMs: number): string | null {
  const g = disk.guard;
  if (!g) return null;
  const minutes = Math.max(0, Math.round((nowMs / 1000 - g.at) / 60));
  const when = minutes < 120 ? `${minutes} min ago` : `${Math.round(minutes / 60)} h ago`;
  return `The disk guard last ran ${when} and removed ${g.removed} item${g.removed === 1 ? "" : "s"}, ${gb(g.freed_kib * 1024)}.`;
}

/** The footer's details: the reading, both thresholds and the guard's last pass. */
export function diskTitle(disk: DiskState, nowMs: number): string {
  const lines = [
    `${gb(disk.free_bytes)} free of ${gb(disk.total_bytes)}.`,
    `Sessions at work are told below ${gb(disk.warn_below_bytes)}; none is woken after a restart below ${gb(disk.min_free_bytes)}.`,
  ];
  const guard = guardText(disk, nowMs);
  if (guard) lines.push(guard);
  return lines.join("\n");
}

/** The footer's text: the level is in the words, not only the color. */
export function footerText(disk: DiskState): string {
  return disk.level === "ok" ? `${gb(disk.free_bytes)} free` : `${gb(disk.free_bytes)} free · ${disk.level}`;
}

/**
 * The worst level the user dismissed the note at, kept until free space is
 * back past the warning threshold with room to spare, so hovering around a
 * threshold does not bring a dismissed note back.
 */
export function keptDismissal(dismissed: Level | null, disk: DiskState | null): Level | null {
  if (!dismissed || !disk) return dismissed;
  return disk.free_bytes >= disk.warn_below_bytes + REARM_MARGIN ? null : dismissed;
}

/** Whether the note shows: under a threshold, and worse than what was dismissed. */
export function noteShown(disk: DiskState | null, dismissed: Level | null): boolean {
  if (!disk || disk.level === "ok") return false;
  return !dismissed || RANK[disk.level] > RANK[dismissed];
}

/** A dismissal at `level`, keeping the worse of it and the one before. */
export function dismissAt(before: Level | null, level: Level): Level {
  return before && RANK[before] > RANK[level] ? before : level;
}

/** Free disk space, next to the version in the panel footer; focus or hover shows the details. */
export function DiskFree({ disk }: { disk: DiskState }) {
  // Escape closes the details until the next focus or pointer entry.
  const [closed, setClosed] = useState(false);
  return (
    <span
      className={`disk-free level-${disk.level}${closed ? " details-closed" : ""}`}
      tabIndex={0}
      aria-describedby="disk-free-details"
      onKeyDown={(e) => {
        if (e.key === "Escape" && !closed) {
          e.stopPropagation();
          setClosed(true);
        }
      }}
      onFocus={() => setClosed(false)}
      onMouseEnter={() => setClosed(false)}
    >
      {footerText(disk)}
      <span className="disk-free-details" id="disk-free-details" role="tooltip">
        {diskTitle(disk, Date.now())}
      </span>
    </span>
  );
}

/** After the note's button is gone: the terminal when one shows, else the main region. */
function focusAfterDismiss() {
  window.dispatchEvent(new CustomEvent("twapp:focus-terminal"));
  requestAnimationFrame(() => {
    if (document.activeElement && document.activeElement !== document.body) return;
    document.querySelector<HTMLElement>("main.hub-main")?.focus({ preventScroll: true });
  });
}

/** Announces a change of level to screen readers; stays mounted so the first warning is heard. */
export function DiskAnnouncer({ disk }: { disk: DiskState | null }) {
  const text = disk?.level === "critical" ? "Disk critically low" : disk?.level === "low" ? "Disk low" : "";
  return (
    <span className="sr-only disk-announcer" role="status">
      {text}
    </span>
  );
}

/** The note shown while free space is under a threshold, with a button that
 * starts a quick task to free space on the whole disk (`start_disk_cleanup`). */
export default function DiskNote({ disk, onDismiss, onCleanUp }: { disk: DiskState; onDismiss: (level: Level) => void; onCleanUp: () => Promise<void> }) {
  const critical = disk.level === "critical";
  const guard = guardText(disk, Date.now());
  const [starting, setStarting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return (
    <div className={`restart-note${critical ? " error" : " warn"}`}>
      <div className="restart-note-line">
        <span className="restart-note-text">
          {critical
            ? `Disk critically low: ${gb(disk.free_bytes)} free. Sessions stopped by a restart stay stopped until ${gb(disk.min_free_bytes)} is free.`
            : `Disk low: ${gb(disk.free_bytes)} free, under ${gb(disk.warn_below_bytes)}. Sessions at work are told when their turn ends.`}
        </span>
        <button
          className="button small"
          aria-disabled={starting}
          title="Start a quick task that frees space on the whole disk, not only what one session made, and closes once done"
          onClick={async () => {
            // Kept focusable while starting, so the keyboard stays on it.
            if (starting) return;
            setStarting(true);
            setError(null);
            try {
              await onCleanUp();
            } catch (e) {
              setError(String(e));
            } finally {
              setStarting(false);
            }
          }}
        >
          Free up space
        </button>
        <button
          className="button ghost small"
          onClick={() => {
            onDismiss(disk.level);
            // The button goes with the note: focus must not fall to the page.
            focusAfterDismiss();
          }}
        >
          Dismiss
        </button>
      </div>
      {guard && <div className="slack-note-why">{guard}</div>}
      {error && <div className="slack-note-why" role="alert">{error}</div>}
    </div>
  );
}
