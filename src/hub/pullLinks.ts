import { openUrl } from "@tauri-apps/plugin-opener";

/**
 * The pull request a URL names, as its plain URL, when the window's review
 * view can show it: `https://github.com/<owner>/<repo>/pull/<n>`, with or
 * without a tab, anchor or query after it. Must match `pull_view::target` in
 * Rust.
 */
export function pullUrl(url: string): string | null {
  const m = /^https:\/\/github\.com\/([\w.-]+)\/([\w.-]+)\/pull\/(\d+)(?:[/?#]|$)/.exec(url.trim());
  // "." and ".." are paths, not names.
  if (m && [m[1], m[2]].some((n) => n === "." || n === "..")) return null;
  return m ? `https://github.com/${m[1]}/${m[2]}/pull/${m[3]}` : null;
}

let opener: ((pull: string, link: string) => void) | null = null;

/** Where pull request links open; the window sets its review view. */
export function setPullOpener(fn: ((pull: string, link: string) => void) | null) {
  opener = fn;
}

/**
 * Whether a URL may name a ticket the window can show: a GitHub issue, or a
 * Jira issue page (`/browse/KEY`, or `selectedIssue=KEY`). The backend
 * decides (`ticket::preview_ref`: only the Jira site jtk reads), and the
 * view sends any other link on to the browser, so this has to take at least
 * every link that one does (the cases in both tests match).
 */
export function ticketUrl(url: string): boolean {
  const u = url.trim();
  if (/^https?:\/\/(?:www\.)?github\.com\/[\w.-]+\/[\w.-]+\/issues\/\d+(?:[/?#]|$)/.test(u)) return true;
  return /^https?:\/\/[^/?#]+\/(?:[^?#]*\/)?browse\/[A-Za-z][A-Za-z0-9]*-\d+(?:[/?#]|$)/.test(u) || /^https?:\/\/[^?#]+\?(?:[^#]*&)?selectedIssue=[A-Za-z][A-Za-z0-9]*-\d+(?:[&#]|$)/.test(u);
}

let ticketOpener: ((url: string) => void) | null = null;

/** Where ticket links open; the window sets its ticket view. */
export function setTicketOpener(fn: ((url: string) => void) | null) {
  ticketOpener = fn;
}

/** Open a link: a pull request in the review view, a ticket in the ticket
 * view, anything else in the browser. */
export function openLink(url: string) {
  const pull = pullUrl(url);
  if (pull && opener) opener(pull, url);
  else if (ticketOpener && ticketUrl(url)) ticketOpener(url.trim());
  else openUrl(url).catch(console.error);
}
