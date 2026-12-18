import { useState } from "react";
import { hubApi, type RestartReport } from "./api";

const OUTCOME: Record<RestartReport["sessions"][number]["outcome"], string> = {
  waiting: "Waiting",
  starting: "Starting",
  woken: "Awake",
  told: "Awake, told what ended",
  failed: "Not started",
};

const sessionsText = (n: number) => `${n} session${n === 1 ? "" : "s"}`;

/** What a restart stopped, and how far waking it is. */
export default function RestartNote({ restart, onSelect }: { restart: RestartReport; onSelect: (key: string) => void }) {
  const [open, setOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const { sessions, started, settled, held } = restart;
  const failed = sessions.filter((s) => s.outcome === "failed").length;
  const awake = sessions.filter((s) => s.outcome === "woken" || s.outcome === "told").length;
  const wake = () => {
    setError(null);
    hubApi.restartWake().catch((e) => setError(String(e)));
  };
  const progress = !started
    ? `${sessionsText(sessions.length)} stopped`
    : !settled
      ? `waking ${sessionsText(sessions.length)}, ${awake} awake${held ? `, ${held}` : ""}`
      : `${sessionsText(awake)} awake again${failed ? `, ${failed} not started` : ""}`;
  return (
    <div className={`restart-note${failed ? " error" : ""}`} role="status">
      <div className="restart-note-line">
        {started && !settled && <div className="starting-spinner" />}
        <span className="restart-note-text">{restart.cause}: {progress}</span>
        {!started && <button className="button primary small" onClick={wake}>Wake</button>}
        {settled && failed > 0 && <button className="button small" onClick={wake}>Try again</button>}
        <button className="button ghost small" aria-expanded={open} onClick={() => setOpen(!open)}>{open ? "Hide" : "Show"}</button>
        <button className="button ghost small" onClick={() => hubApi.restartDismiss().catch((e) => setError(String(e)))}>Dismiss</button>
      </div>
      {error && <div className="restart-note-error">{error}</div>}
      {open && (
        <ul className="restart-note-list">
          {sessions.map((s) => (
            <li key={s.key}>
              <button className="restart-note-session" onClick={() => onSelect(s.key)} title={s.key}>{s.name || s.key}</button>
              <span className={`restart-note-outcome${s.outcome === "failed" ? " failed" : ""}`}>{OUTCOME[s.outcome]}{s.error ? `: ${s.error}` : ""}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
