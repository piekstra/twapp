/** One line of a unified diff as the review view draws it. */
export interface DiffLine {
  kind: "hunk" | "add" | "del" | "ctx" | "note";
  text: string;
  /** The line's number in the old file, for removed and unchanged lines. */
  old?: number;
  /** The line's number in the new file, for added and unchanged lines. */
  new?: number;
}

const HUNK = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/;

/** The lines of a file's patch (its hunks, without the file headers). */
export function parsePatch(patch: string): DiffLine[] {
  const lines: DiffLine[] = [];
  let oldNo = 0;
  let newNo = 0;
  for (const raw of patch.split("\n")) {
    const hunk = HUNK.exec(raw);
    if (hunk) {
      oldNo = Number(hunk[1]);
      newNo = Number(hunk[2]);
      lines.push({ kind: "hunk", text: raw });
    } else if (raw.startsWith("+")) {
      lines.push({ kind: "add", text: raw.slice(1), new: newNo++ });
    } else if (raw.startsWith("-")) {
      lines.push({ kind: "del", text: raw.slice(1), old: oldNo++ });
    } else if (raw.startsWith("\\")) {
      lines.push({ kind: "note", text: raw.slice(2) });
    } else if (lines.length > 0 || raw !== "") {
      lines.push({ kind: "ctx", text: raw.slice(1), old: oldNo++, new: newNo++ });
    }
  }
  // A patch that ends in a newline leaves one empty context line behind.
  const last = lines[lines.length - 1];
  if (last?.kind === "ctx" && last.text === "" && patch.endsWith("\n")) lines.pop();
  return lines;
}

/** The last `count` code lines of a thread's diff hunk: the code it is about. */
export function hunkTail(hunk: string, count = 4): DiffLine[] {
  return parsePatch(hunk).filter((l) => l.kind !== "hunk").slice(-count);
}
