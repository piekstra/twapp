import { useEffect, useState } from "react";
import { hubApi, type SessionView, type SlackRoute } from "./api";

/** How long Try again waits before it can be pressed again; the window takes
 * the request up within 20 seconds. */
const TRYING_MS = 30_000;

/** The stopped Slack routes of these sessions, each once. */
export function stoppedRoutes(sessions: Pick<SessionView, "slack">[]): SlackRoute[] {
  const stopped = sessions.map((s) => s.slack).filter((r): r is SlackRoute => r?.state === "stopped");
  return [...new Map(stopped.map((r) => [r.route, r])).values()];
}

/** A Slack route that stopped: until it starts again, nothing new is asked
 * there and no answer given there is taken. */
export default function SlackNote({ route }: { route: SlackRoute }) {
  const [trying, setTrying] = useState(false);
  const [dismissed, setDismissed] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!trying) return;
    const timer = setTimeout(() => setTrying(false), TRYING_MS);
    return () => clearTimeout(timer);
  }, [trying]);
  if (dismissed || !route.route) return null;
  const name = route.route;
  const resume = () => {
    if (trying) return;
    setError(null);
    setTrying(true);
    hubApi.slackResume(name).catch((e) => {
      setTrying(false);
      setError(String(e));
    });
  };
  return (
    <div className="restart-note error" role="status">
      <div className="restart-note-line">
        <span className="restart-note-text">Slack stopped for {route.label ?? name}: new questions and answers there wait</span>
        <button className="button primary small" aria-disabled={trying} aria-label={`${trying ? "Trying…" : "Try again"}: Slack ${route.label ?? name}`} onClick={resume}>{trying ? "Trying…" : "Try again"}</button>
        <button className="button ghost small" onClick={() => setDismissed(true)}>Dismiss</button>
      </div>
      <div className="slack-note-why">{error ?? route.error}</div>
    </div>
  );
}
