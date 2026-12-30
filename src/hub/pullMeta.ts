/**
 * What a pull request's description says about itself rather than about the
 * change: `Key: value` lines at its end (git's trailer form, such as
 * `Requires-Deployed: owner/repo#12` or `Model: ...`), and a first heading
 * that is nothing but a link (a ticket). The view shows them as chips and
 * leaves them out of the description it shows.
 */

export interface PullField {
  /** The trailer's key; null for the link heading. */
  key: string | null;
  /** Markdown, as written. */
  value: string;
  /** The value says there is nothing, such as `none` or `n/a`. */
  none: boolean;
}

export interface PullMeta {
  fields: PullField[];
  /** The description without them. */
  rest: string;
}

/** Longer values are prose, not a field. */
const MAX_VALUE = 120;
const FIELD = /^([A-Z][A-Za-z0-9]*(?:[- ][A-Za-z0-9]+){0,2}):[ \t]+(\S.*)$/;
const LINK_DEF = /^ {0,3}\[[^\]]+\]:\s*\S+/;
/** A line that is only an HTML comment, such as a hidden marker an agent adds. */
const COMMENT = /^\s*<!--[\s\S]*?-->\s*$/;
const LINK_HEADING = /^#{1,6}[ \t]+(\[[^\]]+\](?:\([^)\s]+\)|\[[^\]]*\])?)[ \t]*#*[ \t]*$/;
const FENCE = /^ {0,3}(```|~~~)/;

/** Links, code spans and autolinks, which a reference inside must not become
 * a link of its own. */
const KEEP = /(`+)[\s\S]*?\1|!?\[[^\]]*\]\([^)]*\)|<[^>\s]+>/g;

/** `owner/repo#12`, or `repo#12` in the pull request's own owner (a name
 * with a lowercase letter, dot or hyphen), as a link to `href(owner/repo, n)`,
 * the forge's address for it; references already in a link or code are left
 * as they are. */
export function linkRefs(text: string, repo: string, href: (fullName: string, n: string) => string): string {
  const owner = repo.split("/")[0];
  const link = (part: string) =>
    part.replace(/(^|[\s(,])((?:[\w.-]+\/)?[\w.-]+)#(\d+)\b/g, (whole, lead: string, name: string, n: string) => {
      // A bare name in capitals is a word like PR#12 or C#7, not a repository.
      if (!name.includes("/") && !/[a-z.-]/.test(name)) return whole;
      return `${lead}[${name}#${n}](${href(name.includes("/") ? name : `${owner}/${name}`, n)})`;
    });
  let out = "";
  let at = 0;
  for (const m of text.matchAll(KEEP)) {
    out += link(text.slice(at, m.index)) + m[0];
    at = m.index! + m[0].length;
  }
  return out + link(text.slice(at));
}

/** The text without the lines taken: unchanged when none were, and
 * otherwise only the blank lines left beside a gap and at the ends go, so
 * code keeps its blank lines and indentation. */
function without(lines: string[], taken: Set<number>): string {
  if (taken.size === 0) return lines.join("\n");
  const kept: string[] = [];
  lines.forEach((line, k) => {
    if (taken.has(k)) return;
    const blank = line.trim() === "";
    const besideGap = taken.has(k - 1) || taken.has(k + 1);
    if (blank && besideGap && (kept.length === 0 || kept[kept.length - 1].trim() === "")) return;
    kept.push(line);
  });
  while (kept.length > 0 && kept[0].trim() === "") kept.shift();
  while (kept.length > 0 && kept[kept.length - 1].trim() === "") kept.pop();
  return kept.join("\n");
}

/** Whether a value says there is nothing: `none`, `n/a`, `-`, as text or a link's text. */
export function isNoneValue(value: string): boolean {
  return /^(none|n\/a|-|—)\.?$/i.test(value.replace(/\[([^\]]*)\]\([^)]*\)/g, "$1").trim());
}

export function pullMeta(markdown: string): PullMeta {
  // GitHub keeps what its editor wrote, line ends included.
  const lines = markdown.split(/\r?\n/);
  const fenced = new Set<number>();
  for (let i = 0, open = false; i < lines.length; i++) {
    const fence = FENCE.test(lines[i]);
    if (open || fence) fenced.add(i);
    if (fence) open = !open;
  }

  // From the end: trailer paragraphs, past blank lines and link definitions
  // (which stay, since the text may use them).
  const taken = new Set<number>();
  const fields: PullField[] = [];
  let i = lines.length - 1;
  for (;;) {
    while (i >= 0 && !fenced.has(i) && (lines[i].trim() === "" || LINK_DEF.test(lines[i]) || COMMENT.test(lines[i]))) i--;
    let start = i;
    while (start >= 0 && !fenced.has(start) && lines[start].trim() !== "") start--;
    const block = lines.slice(start + 1, i + 1).map((l, k) => ({ at: start + 1 + k, line: l })).filter((b) => !LINK_DEF.test(b.line) && !COMMENT.test(b.line));
    // Trailers start at the line's start; an indented one is code or a list item's.
    const parsed = block.map((b) => ({ at: b.at, m: /^\s/.test(b.line) ? null : FIELD.exec(b.line.trimEnd()) }));
    if (block.length === 0 || parsed.some(({ m }) => !m || m[2].length > MAX_VALUE)) break;
    fields.unshift(...parsed.map(({ m }) => ({ key: m![1], value: m![2].replace(/\.$/, ""), none: false })));
    parsed.forEach(({ at }) => taken.add(at));
    i = start;
  }

  // A first heading that is only a link: the ticket the change is for.
  const first = lines.findIndex((l, k) => !fenced.has(k) && l.trim() !== "");
  const heading = first >= 0 ? LINK_HEADING.exec(lines[first]) : null;
  if (heading && !taken.has(first)) {
    taken.add(first);
    fields.unshift({ key: null, value: heading[1], none: false });
  }

  // Reference links take their address from the definitions, which a chip
  // shown apart from the text cannot see.
  const defs = new Map<string, string>();
  lines.forEach((l, k) => {
    const m = !fenced.has(k) && /^ {0,3}\[([^\]]+)\]:\s*(\S+)/.exec(l);
    if (m && !defs.has(m[1].toLowerCase())) defs.set(m[1].toLowerCase(), m[2]);
  });
  const resolve = (value: string) =>
    value.replace(/\[([^\]]+)\](?:\[([^\]]*)\])?(?![(:])/g, (whole, text: string, label?: string) => {
      const url = defs.get((label || text).toLowerCase());
      return url ? `[${text}](${url})` : whole;
    });

  return {
    fields: fields.map((f) => ({ ...f, value: resolve(f.value), none: isNoneValue(f.value) })),
    rest: without(lines, taken),
  };
}

/** A `Model:` field's value shaped `<name> (<a>, <b>) in <where>`, split so
 * the view can show the name and dim the rest: `{ main: "Claude Opus 5.5",
 * details: ["200K context", "medium effort", "Claude Code"] }`. Null for any
 * other key or shape, and for a value with anything Markdown would render
 * (links, bare `www.` hosts and email addresses, emphasis, code, escapes,
 * entities), which keeps its usual chip. */
export function condensed(key: string | null, value: string): { main: string; details: string[] } | null {
  if (key?.toLowerCase() !== "model" || /[[\]`<>*_~&\\@]|:\/\/|\bwww\./i.test(value)) return null;
  const m = /^([^()]+?)\s*\(([^()]+)\)(?:\s+in\s+([^().]+?))?\.?$/.exec(value.trim());
  if (!m) return null;
  const details = m[2].split(",").map((d) => d.trim()).filter(Boolean);
  if (m[3]) details.push(m[3].trim());
  return details.length ? { main: m[1].trim(), details } : null;
}
