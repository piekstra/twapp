#!/usr/bin/env node
// Lists the build output in every worktree of this repository and removes it
// from worktrees whose work is finished. A Rust build leaves several gigabytes
// in src-tauri/target, and a worktree keeps it after its pull request merges.
//
//   node scripts/clean-builds.mjs           list, and show what would be removed
//   node scripts/clean-builds.mjs --apply   remove it
//
// A worktree's work is finished when a pull request from its branch was merged
// or closed at the commit the branch is on, or, for a branch with no pull
// request, when its remote branch was deleted.
// Only ignored build output is removed, never a worktree or a source file.
import { execFileSync } from "node:child_process";
import { existsSync, rmSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

/** Directories a build or install writes, relative to a worktree. */
export const BUILD_DIRS = ["src-tauri/target", "node_modules", "dist"];

/** Parse `git worktree list --porcelain`. */
export function parseWorktrees(text) {
  return text
    .split("\n\n")
    .map((block) => block.split("\n").filter(Boolean))
    .filter((lines) => lines.length > 0)
    .map((lines) => {
      const field = (name) => lines.find((l) => l === name || l.startsWith(`${name} `));
      const value = (name) => field(name)?.slice(name.length + 1);
      return {
        path: value("worktree"),
        head: value("HEAD"),
        branch: value("branch")?.replace(/^refs\/heads\//, "") ?? null,
        prunable: field("prunable") !== undefined,
      };
    });
}

/**
 * Whether a worktree's build output can go, and why.
 * `upstreamGone`: the branch tracked a remote branch that no longer exists.
 * `pulls`: pull requests from the branch, newest first, as `gh pr list` gives them,
 * or null when they could not be read.
 */
export function classify({ branch, head, upstreamGone, pulls }) {
  if (!branch) return { done: false, reason: "detached HEAD" };
  if (branch === "main") return { done: false, reason: "main" };
  const open = pulls?.find((p) => p.state === "OPEN");
  if (open) return { done: false, reason: `pull request #${open.number} open` };
  const finished = pulls?.find((p) => p.headRefOid === head);
  if (finished) return { done: true, reason: `pull request #${finished.number} ${finished.state.toLowerCase()}` };
  if (pulls?.length) return { done: false, reason: `commits after pull request #${pulls[0].number}` };
  if (upstreamGone) return { done: true, reason: "remote branch deleted" };
  return { done: false, reason: pulls ? "no pull request" : "no pull request read" };
}

function git(cwd, ...args) {
  return execFileSync("git", args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
}

/** Whether git ignores `dir` in this checkout and tracks nothing under it. */
function ignoredAndUntracked(cwd, dir) {
  try {
    git(cwd, "check-ignore", "-q", dir);
    return git(cwd, "ls-files", "--", dir).trim() === "";
  } catch {
    return false;
  }
}

function upstreamGone(cwd, branch) {
  try {
    return git(cwd, "for-each-ref", "--format=%(upstream:track)", `refs/heads/${branch}`).includes("[gone]");
  } catch {
    return false;
  }
}

function pullsFor(cwd, branch) {
  try {
    const out = execFileSync(
      "gh",
      ["pr", "list", "--head", branch, "--state", "all", "--json", "number,state,headRefOid", "--limit", "10"],
      { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] },
    );
    return JSON.parse(out);
  } catch {
    return null;
  }
}

function sizeKb(path) {
  try {
    return Number(execFileSync("du", ["-sk", path], { encoding: "utf8" }).split("\t")[0]);
  } catch {
    return 0;
  }
}

export function formatSize(kb) {
  if (kb >= 1024 * 1024) return `${(kb / 1024 / 1024).toFixed(1)}G`;
  if (kb >= 1024) return `${Math.round(kb / 1024)}M`;
  return `${kb}K`;
}

export function main(argv, cwd = process.cwd(), print = console.log) {
  if (argv.some((a) => a !== "--apply")) {
    print("Usage: node scripts/clean-builds.mjs [--apply]");
    return 2;
  }
  const apply = argv.includes("--apply");
  try {
    git(cwd, "fetch", "--prune", "--quiet", "origin");
  } catch {
    print("Could not fetch origin; deleted remote branches may not show yet.");
  }
  let freed = 0;
  let kept = 0;
  for (const wt of parseWorktrees(git(cwd, "worktree", "list", "--porcelain"))) {
    if (wt.prunable || !existsSync(wt.path)) continue;
    const present = BUILD_DIRS.filter((d) => existsSync(join(wt.path, d)));
    const skipped = present.filter((d) => !ignoredAndUntracked(wt.path, d));
    const dirs = present.filter((d) => !skipped.includes(d)).map((d) => join(wt.path, d));
    for (const d of skipped) print(`        ${wt.path}  ${d}: tracked or not ignored here, left alone`);
    if (dirs.length === 0) continue;
    const kb = dirs.reduce((sum, d) => sum + sizeKb(d), 0);
    if (kb === 0) continue;
    const { done, reason } = classify({
      branch: wt.branch,
      head: wt.head,
      upstreamGone: wt.branch ? upstreamGone(wt.path, wt.branch) : false,
      pulls: wt.branch && wt.branch !== "main" ? pullsFor(wt.path, wt.branch) : [],
    });
    const action = done ? (apply ? "removed" : "would remove") : "kept";
    print(`${formatSize(kb).padStart(6)}  ${wt.path}  ${wt.branch ?? "(detached)"}: ${reason}, ${action}`);
    if (done) {
      if (apply) for (const d of dirs) rmSync(d, { recursive: true, force: true });
      freed += kb;
    } else {
      kept += kb;
    }
  }
  print(`${apply ? "Removed" : "Would remove"} ${formatSize(freed)}; ${formatSize(kept)} kept in worktrees still in use.`);
  if (!apply && freed > 0) print("Run with --apply to remove it.");
  return 0;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  process.exit(main(process.argv.slice(2)));
}
