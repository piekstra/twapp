/** Statements that only prepare for the command a line is run for, or steer
 * the loop around it. */
const SETUP = /^(?:cd|pushd|popd|export|unset|set|source|\.|umask|mkdir|sleep|break|continue|done|fi|:|\[\[?|for)(?=[\s;]|$)/;
/** What can stand before a command without being a statement of its own. */
const OPENING = /^(?:[\s;(]+|(?:do|then|\{)\s+|#[^\n]*(?:\n|$))/;
const ASSIGNMENT = /^[A-Za-z_]\w*\+?=/;
const GITHUB_ITEM = /https:\/\/github\.com\/[\w.-]+\/([\w.-]+)\/(?:pull|issues)\/(\d+)(?:[/#?][^\s"')]*)?/g;

/** Where the first unquoted, unnested match of `stop` is, or the end. */
function endOf(text: string, stop: RegExp): number {
  const closers: string[] = [];
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    const inside = closers[closers.length - 1];
    if (inside === "'") {
      if (c === "'") closers.pop();
    } else if (c === "\\") {
      i++;
    } else if (c === inside) {
      closers.pop();
    } else if (inside === '"') {
      if (c === "`") closers.push(c);
      else if (c === "$" && text[i + 1] === "(") {
        closers.push(")");
        i++;
      }
    } else if (!inside && stop.test(text.slice(i, i + 2))) {
      return i;
    } else if (c === "(") {
      closers.push(")");
    } else if (c === "'" || c === '"' || c === "`") {
      closers.push(c);
    }
  }
  return text.length;
}

/** A shell command from its first statement that does something, past the
 * directory changes, variables and loop heads before it; "" when it is
 * nothing but setup. */
export function stripSetup(command: string): string {
  let rest = command;
  for (;;) {
    const opening = OPENING.exec(rest);
    if (opening) {
      rest = rest.slice(opening[0].length);
    } else if (ASSIGNMENT.test(rest)) {
      rest = rest.slice(endOf(rest, /^(?:\s|;|&&|\|\|)/)).replace(/^(?:[ \t]+|&&|\|\|)/, "");
    } else if (SETUP.test(rest)) {
      rest = rest.slice(endOf(rest, /^(?:\n|;|&&|\|\|)/)).replace(/^(?:&&|\|\|)/, "");
    } else {
      return rest;
    }
  }
}

/** A shell command as a label: its first line without setup, with a link to a
 * GitHub pull request or issue as "repo#12". A command that is nothing but
 * setup is shown as it is. */
export function commandLabel(command: string): string {
  return (stripSetup(command) || command.trim()).split("\n")[0].replace(GITHUB_ITEM, "$1#$2") || "command";
}
