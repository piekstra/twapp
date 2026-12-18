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

/** Open a link: a pull request in the review view, anything else in the browser. */
export function openLink(url: string) {
  const pull = pullUrl(url);
  if (pull && opener) opener(pull, url);
  else openUrl(url).catch(console.error);
}
