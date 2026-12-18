import { useEffect, useRef, useState } from "react";
import { PLAIN_INPUT } from "../utils/plainInput";
import { invoke } from "@tauri-apps/api/core";
import { copyText, type SessionView } from "./api";

interface Dialogue {
  messages: [string, string][];
  omitted: boolean;
}

/** Read saved text only when requested. The terminal and its draft stay mounted. */
export default function Transcript({ session, close }: { session: SessionView; close: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [data, setData] = useState<Dialogue>();
  const [error, setError] = useState("");
  const [query, setQuery] = useState("");
  const [copied, setCopied] = useState<number>();
  const [revision, refresh] = useState(0);
  const { key, provider, session_id: id } = session;

  useEffect(() => {
    const element = dialog.current!;
    element.showModal();
    return () => element.close();
  }, []);

  useEffect(() => {
    let active = true;
    setData(undefined);
    setError("");
    setCopied(undefined);
    if (!id) {
      setError("No conversation linked yet. Refresh after the first reply or check the ID in session settings.");
      return;
    }
    invoke<Dialogue>("session_transcript", { directory: key, provider, id })
      .then(value => { if (active) setData(value); })
      .catch(reason => { if (active) setError(String(reason)); });
    return () => { active = false; };
  }, [key, provider, id, revision]);

  const messages = data?.messages ?? [];
  const term = query.trim().toLowerCase();
  const matches = messages.map(([role, text], index) => ({ role, text, index }))
    .filter(({ text }) => !term || text.toLowerCase().includes(term));
  const end = useRef<HTMLDivElement>(null);
  const position = useRef<number | undefined>(undefined);
  useEffect(() => {
    if (!data) return;
    const body = end.current?.parentElement;
    if (body && position.current !== undefined) {
      body.scrollTop = position.current;
      position.current = undefined;
    } else if (term) {
      body?.querySelector("mark")?.scrollIntoView({ block: "center" });
    } else {
      end.current?.scrollIntoView({ block: "end" });
    }
  }, [data, term]);

  return (
    <dialog className="transcript" ref={dialog} aria-label="Saved transcript" onCancel={close}>
      <header>
        <strong>Transcript</strong>
        <span>{session.name}</span>
        <button onClick={() => {
          position.current = end.current?.parentElement?.scrollTop;
          refresh(revision + 1);
        }}>Refresh</button>
        <button onClick={close} aria-label="Close transcript">✕</button>
      </header>
      <label>
        <input {...PLAIN_INPUT} aria-label="Find messages" autoFocus placeholder="Find messages" type="search" value={query}
          onChange={e => setQuery(e.target.value)} />
        <span aria-live="polite">{matches.length} of {messages.length}</span>
      </label>
      <div className="transcript-body" tabIndex={0}>
        <div role="status">{error || (!data ? "Loading…" : !matches.length ? term ? "No matches" : "No saved messages" : null)}</div>
        {data?.omitted && <p>Earlier text omitted. Showing the latest saved messages.</p>}
        {matches.map(({ role, text, index }) => (
          <article key={index}>
            <header>
              <strong>{role === "user" ? "You" : role === "assistant" ? provider === "codex" ? "Codex" : "Claude" : "Summary"}</strong>
              <button onClick={() => copyText(text).then(() => setCopied(index)).catch(() => setError("Copy failed."))}>
                {copied === index ? "Copied" : "Copy"}
              </button>
            </header>
            <div>{term ? <Highlight text={text} term={term} /> : text}</div>
          </article>
        ))}
        <div ref={end} />
      </div>
    </dialog>
  );
}

// Mark the first hit per message, even when one reply spans hundreds of screens.
function Highlight({ text, term }: { text: string; term: string }) {
  const at = text.toLowerCase().indexOf(term);
  return <>{text.slice(0, at)}<mark>{text.slice(at, at + term.length)}</mark>{text.slice(at + term.length)}</>;
}
