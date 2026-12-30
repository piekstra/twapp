import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useCallback, useEffect, useRef, useState } from "react";
import type { TicketInfo } from "../types";

interface Props {
  url: string;
  onClose: () => void;
}

/**
 * A ticket a link names (a Jira issue on the site jtk reads, or a GitHub
 * issue), shown in place of the browser: where it stands, who has it and
 * what it asks. A link the window cannot show goes to the browser instead.
 */
export default function TicketView({ url, onClose }: Props) {
  const [ticket, setTicket] = useState<TicketInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const panel = useRef<HTMLDivElement>(null);
  // Once only: the dev server runs effects twice.
  const sentOn = useRef(false);

  // Each load is numbered; a reply to an older one, or one arriving after
  // the view closed, is dropped, so it cannot open the browser or close a
  // newer view.
  const latest = useRef(0);
  const load = useCallback(() => {
    const id = ++latest.current;
    const current = () => latest.current === id;
    setLoading(true);
    setError(null);
    invoke<TicketInfo | null>("preview_ticket", { url })
      .then((t) => {
        if (!current()) return;
        if (t) setTicket(t);
        else {
          if (!sentOn.current) openUrl(url).catch(console.error);
          sentOn.current = true;
          onClose();
        }
      })
      .catch((e) => current() && setError(String(e)))
      .finally(() => current() && setLoading(false));
  }, [url, onClose]);
  useEffect(() => {
    load();
    return () => {
      latest.current++;
    };
  }, [load]);
  // Focus goes into the view, and back to where it was (the link) once it closes.
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    panel.current?.focus();
    return () => before?.focus?.();
  }, []);

  // Escape closes the ticket alone, and Tab stays inside it, also when the
  // review view is open under it (which holds focus only while it is on top).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const box = panel.current;
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      } else if (e.key === "Tab" && box) {
        const focusable = [...box.querySelectorAll<HTMLElement>("button:not([disabled]), a[href], [tabindex='0']")];
        const first = focusable[0];
        const last = focusable[focusable.length - 1];
        const inside = box.contains(document.activeElement);
        if (!inside || (e.shiftKey && (document.activeElement === first || document.activeElement === box)) || (!e.shiftKey && document.activeElement === last)) {
          e.preventDefault();
          e.stopPropagation();
          (e.shiftKey ? last : first)?.focus();
        }
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  const forge = (ticket ? ticket.source === "github" : /^https:\/\/(www\.)?github\.com\//.test(url)) ? "GitHub" : "Jira";
  const facts: [string, string | null | undefined][] = ticket
    ? [
        ["Assignee", ticket.assignee || "Unassigned"],
        ["Priority", ticket.priority],
        ["Sprint", ticket.sprint],
        ["Points", ticket.points],
        ["Parent", ticket.epic],
      ]
    : [];

  return (
    <div className="file-preview-overlay ticket-view-overlay" onClick={onClose}>
      <div
        ref={panel}
        tabIndex={-1}
        className="file-preview-panel ticket-view"
        onClick={(e) => e.stopPropagation()}
        role="dialog"
        aria-modal="true"
        aria-labelledby="ticket-view-title"
      >
        <div className="pull-view-head">
          <div className="pull-view-title-row">
            {ticket && <span className="ticket-key">{ticket.key}</span>}
            <h2 id="ticket-view-title" className="pull-view-title" title={ticket?.title}>
              {ticket?.title || (error ? "Could not read this ticket" : "Loading…")}
            </h2>
            <span className="spacer" />
            <span className="sr-only" role="status">
              {loading ? "Reading the ticket" : error ? "Could not read it" : ticket ? `Showing ${ticket.key}: ${ticket.title}` : ""}
            </span>
            <button className="button ghost small" aria-disabled={loading} onClick={() => !loading && load()} title="Read it again">
              {loading && ticket ? "Refreshing…" : "Refresh"}
            </button>
            <button className="button ghost small" onClick={() => openUrl(ticket?.url || url).catch(console.error)}>
              Open in {forge}
            </button>
            <button className="file-preview-close" onClick={onClose} aria-label="Close">
              ✕
            </button>
          </div>
          {ticket && (
            <div className="pull-view-meta">
              {ticket.type && <span className="chip">{ticket.type}</span>}
              <span className={`chip status-chip status-${ticket.status.toLowerCase().replace(/\s+/g, "-")}`}>{ticket.status}</span>
            </div>
          )}
        </div>
        {/* Focusable, so the keyboard can scroll a long description. */}
        <div className="ticket-view-body" tabIndex={0} role="region" aria-label="Ticket details">
          {error && <div className="inline-error">{error}</div>}
          {ticket && (
            <>
              <dl className="ticket-view-facts">
                {facts
                  .filter(([, v]) => v)
                  .map(([k, v]) => (
                    <div key={k}>
                      <dt>{k}</dt>
                      <dd>{v}</dd>
                    </div>
                  ))}
              </dl>
              {ticket.description ? (
                <div className="ticket-view-description">{ticket.description}</div>
              ) : (
                <p className="ticket-view-empty">No description.</p>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
