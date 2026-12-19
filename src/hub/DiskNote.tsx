import { useState } from "react";
import type { DiskState } from "./api";

const GB = 1_000_000_000;

export const gb = (bytes: number) => `${Math.round(bytes / GB)} GB`;

/** When the disk guard last ran and what it removed, for a tooltip. */
export function guardText(disk: DiskState, nowMs: number): string | null {
  const g = disk.guard;
  if (!g) return null;
  const minutes = Math.max(0, Math.round((nowMs / 1000 - g.at) / 60));
  const when = minutes < 120 ? `${minutes} min ago` : `${Math.round(minutes / 60)} h ago`;
  return `The disk guard last ran ${when} and removed ${g.removed} item${g.removed === 1 ? "" : "s"}, ${gb(g.freed_kib * 1024)}.`;
}

/** The footer's reading, and its tooltip. */
export function diskTitle(disk: DiskState, nowMs: number): string {
  const lines = [
    `${gb(disk.free_bytes)} free of ${gb(disk.total_bytes)}.`,
    `Sessions at work are told below ${gb(disk.warn_below_bytes)}; none is woken after a restart below ${gb(disk.min_free_bytes)}.`,
  ];
  const guard = guardText(disk, nowMs);
  if (guard) lines.push(guard);
  return lines.join("\n");
}

/** Free disk space, next to the version in the panel footer. */
export function DiskFree({ disk }: { disk: DiskState }) {
  return (
    <span className={`disk-free level-${disk.level}`} title={diskTitle(disk, Date.now())}>
      {gb(disk.free_bytes)} free
    </span>
  );
}

/** The note shown while free space is under a threshold; dismissed, it comes back at the next level. */
export default function DiskNote({ disk }: { disk: DiskState }) {
  const [dismissed, setDismissed] = useState<DiskState["level"] | null>(null);
  if (disk.level === "ok" || dismissed === disk.level) return null;
  const critical = disk.level === "critical";
  return (
    <div className={`restart-note${critical ? " error" : " warn"}`} role="status">
      <div className="restart-note-line">
        <span className="restart-note-text">
          {critical
            ? `Disk critically low: ${gb(disk.free_bytes)} free. Sessions stopped by a restart stay stopped until ${gb(disk.min_free_bytes)} is free.`
            : `Disk low: ${gb(disk.free_bytes)} free, under ${gb(disk.warn_below_bytes)}. Sessions at work are told when their turn ends.`}
        </span>
        <button className="button ghost small" onClick={() => setDismissed(disk.level)}>
          Dismiss
        </button>
      </div>
      {guardText(disk, Date.now()) && <div className="slack-note-why">{guardText(disk, Date.now())}</div>}
    </div>
  );
}
