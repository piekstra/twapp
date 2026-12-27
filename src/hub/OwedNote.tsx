import { useState } from "react";
import { hubApi, type NotArrived, type SessionView } from "./api";

export const owedText = (owed: NotArrived) =>
  owed.count === 1 ? "A message has not reached" : `${owed.count} messages have not reached`;

/** An answer or update a Codex session should have by now and does not. */
export default function OwedNote({ session, onSelect }: { session: SessionView; onSelect: (key: string) => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const owed = session.not_arrived;
  if (!owed) return null;
  const run = (call: Promise<unknown>) => {
    setBusy(true);
    setError(null);
    call.catch((e) => setError(String(e))).finally(() => setBusy(false));
  };
  return (
    <div className="restart-note error" role="status">
      <div className="restart-note-line">
        <span className="restart-note-text">
          {owedText(owed)}{" "}
          <button className="link-button" onClick={() => onSelect(session.key)}>{session.name}</button>
          {owed.text && `: ${owed.text}`}
        </span>
        <button className="button primary small" disabled={busy} onClick={() => run(hubApi.owedSend(session.key))}>Send again</button>
        <button className="button ghost small" disabled={busy} title="The session was told another way" onClick={() => run(hubApi.owedDrop(session.key))}>Already told</button>
      </div>
      <div className="slack-note-why">{error ?? owed.why}</div>
    </div>
  );
}
