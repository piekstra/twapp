import { Fragment } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { openLink } from "./pullLinks";

const URL_RE = /\bhttps?:\/\/[^\s<>"'`]+[^\s<>"'`.,;:!?)\]]/g;

/** A URL shortened for a narrow column: host plus the last path segment. */
export function shortUrl(url: string): string {
  try {
    const u = new URL(url);
    const parts = u.pathname.split("/").filter(Boolean);
    const tail = parts.length > 1 ? `…/${parts[parts.length - 1]}` : parts[0] ? `/${parts[0]}` : "";
    return `${u.host.replace(/^www\./, "")}${tail}`;
  } catch {
    return url;
  }
}

/**
 * Opens a URL: a pull request in the window's review view, anything else (or
 * anything, with `browser`) in the browser. A span rather than a button,
 * since links sit inside clickable cards, where a nested button is not
 * allowed and a click must not also open the card.
 */
export function ExternalLink({ url, label, browser }: { url: string; label?: string; browser?: boolean }) {
  const open = (e: React.SyntheticEvent) => {
    e.stopPropagation();
    e.preventDefault();
    if (browser) openUrl(url).catch(console.error);
    else openLink(url);
  };
  return (
    <span
      className="text-link"
      role="link"
      tabIndex={0}
      title={url}
      onClick={open}
      onKeyDown={(e) => e.key === "Enter" && open(e)}
    >
      {label ?? shortUrl(url)}
    </span>
  );
}

/** The host a feed's URL opens, or null when it is not an http(s) URL and
 * must not be opened. The program picks the label, so the host is shown
 * beside it. */
export function linkHost(url: string): string | null {
  try {
    const u = new URL(url);
    return u.protocol === "https:" || u.protocol === "http:" ? u.host : null;
  } catch {
    return null;
  }
}

/** A link a program reported, with the host it opens beside the label the
 * program gave it. One that is not http(s) is shown as text. */
export function FeedLink({ url, label }: { url: string; label: string }) {
  const host = linkHost(url);
  if (!host) return <span className="feed-action-label">{label}</span>;
  return (
    <span className="feed-link">
      <ExternalLink url={url} label={label} />
      <span className="feed-link-host">{host}</span>
    </span>
  );
}

/** Text with every URL in it made a link. */
export default function Linkify({ text }: { text: string }) {
  const parts: React.ReactNode[] = [];
  let last = 0;
  for (const match of text.matchAll(URL_RE)) {
    const at = match.index ?? 0;
    if (at > last) parts.push(text.slice(last, at));
    parts.push(<ExternalLink key={at} url={match[0]} />);
    last = at + match[0].length;
  }
  if (last < text.length) parts.push(text.slice(last));
  return <>{parts.map((p, i) => <Fragment key={i}>{p}</Fragment>)}</>;
}
