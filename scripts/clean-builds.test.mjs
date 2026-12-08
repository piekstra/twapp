import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { classify, formatSize, main, parseWorktrees } from "./clean-builds.mjs";

const here = dirname(fileURLToPath(import.meta.url));

describe("classify", () => {
  const tip = "a1";
  it("keeps main, a detached HEAD and a branch with an open pull request", () => {
    expect(classify({ branch: "main", head: tip, upstreamGone: true, pulls: [] }).done).toBe(false);
    expect(classify({ branch: null, head: tip, upstreamGone: false, pulls: null }).done).toBe(false);
    const open = classify({ branch: "b", head: tip, upstreamGone: true, pulls: [{ number: 5, state: "OPEN", headRefOid: "old" }] });
    expect(open).toEqual({ done: false, reason: "pull request #5 open" });
  });

  it("clears a branch whose pull request merged or closed at its tip", () => {
    expect(classify({ branch: "b", head: tip, upstreamGone: false, pulls: [{ number: 6, state: "MERGED", headRefOid: tip }] }))
      .toEqual({ done: true, reason: "pull request #6 merged" });
    expect(classify({ branch: "b", head: tip, upstreamGone: false, pulls: [{ number: 7, state: "CLOSED", headRefOid: tip }] }).done)
      .toBe(true);
  });

  it("keeps a branch with commits after its merged pull request, even once its remote branch is gone", () => {
    const pulls = [{ number: 8, state: "MERGED", headRefOid: "older" }];
    for (const upstreamGone of [false, true]) {
      expect(classify({ branch: "b", head: tip, upstreamGone, pulls }))
        .toEqual({ done: false, reason: "commits after pull request #8" });
    }
  });

  it("clears a branch with no pull request once its remote branch is deleted", () => {
    expect(classify({ branch: "b", head: tip, upstreamGone: true, pulls: [] })).toEqual({ done: true, reason: "remote branch deleted" });
    expect(classify({ branch: "b", head: tip, upstreamGone: false, pulls: [] })).toEqual({ done: false, reason: "no pull request" });
  });

  it("keeps everything when pull requests could not be read", () => {
    for (const upstreamGone of [false, true]) {
      expect(classify({ branch: "b", head: tip, upstreamGone, pulls: null })).toEqual({ done: false, reason: "pull requests not read" });
    }
  });

  it("ignores pull requests from forks with the same branch name", () => {
    const pulls = [{ number: 9, state: "CLOSED", headRefOid: tip, isCrossRepository: true }];
    expect(classify({ branch: "b", head: tip, upstreamGone: false, pulls })).toEqual({ done: false, reason: "no pull request" });
  });
});

describe("parseWorktrees", () => {
  it("reads branches, detached and prunable worktrees", () => {
    const text = [
      "worktree /r/main\nHEAD aaa\nbranch refs/heads/main\n",
      "worktree /r/fix\nHEAD bbb\nbranch refs/heads/fix/a-b\n",
      "worktree /r/look\nHEAD ccc\ndetached\n",
      "worktree /gone\nHEAD ddd\nbranch refs/heads/old\nprunable gitdir file points to non-existent location\n",
    ].join("\n");
    expect(parseWorktrees(text)).toEqual([
      { path: "/r/main", head: "aaa", branch: "main", prunable: false },
      { path: "/r/fix", head: "bbb", branch: "fix/a-b", prunable: false },
      { path: "/r/look", head: "ccc", branch: null, prunable: false },
      { path: "/gone", head: "ddd", branch: "old", prunable: true },
    ]);
  });
});

it("refuses an argument it does not know, before reading any worktree", () => {
  const lines = [];
  expect(main(["--aply"], "/nonexistent", (l) => lines.push(l))).toBe(2);
  expect(lines).toEqual(["Usage: node scripts/clean-builds.mjs [--apply]"]);
});

it("formats sizes", () => {
  expect(formatSize(512)).toBe("512K");
  expect(formatSize(5 * 1024)).toBe("5M");
  expect(formatSize(6 * 1024 * 1024 + 300 * 1024)).toBe("6.3G");
});

describe("clean-builds.mjs on a repository", () => {
  let root;
  let env;
  const git = (cwd, ...args) => {
    const r = spawnSync("git", args, { cwd, env, encoding: "utf8" });
    if (r.status !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr}`);
    return r.stdout.trim();
  };
  const commit = (cwd, file) => {
    writeFileSync(join(cwd, file), file);
    git(cwd, "add", file);
    git(cwd, "commit", "-q", "-m", file);
  };
  const withBuild = (cwd) => {
    for (const d of ["src-tauri/target/debug", "node_modules/pkg"]) {
      mkdirSync(join(cwd, d), { recursive: true });
      writeFileSync(join(cwd, d, "out"), "x".repeat(4096));
    }
  };
  const run = (cwd, ...args) =>
    spawnSync("node", [join(here, "clean-builds.mjs"), ...args], { cwd, env, encoding: "utf8" });

  beforeEach(() => {
    root = realpathSync(mkdtempSync(join(tmpdir(), "twapp-clean-builds-")));
    const bin = join(root, "bin");
    mkdirSync(join(bin, "pulls"), { recursive: true });
    writeFileSync(
      join(bin, "gh"),
      '#!/bin/sh\nwhile [ $# -gt 0 ]; do [ "$1" = "--head" ] && b=$2; shift; done\nd="$(dirname "$0")/pulls"\n[ -f "$d/$b.fail" ] && exit 1\nif [ -f "$d/$b.json" ]; then cat "$d/$b.json"; else echo "[]"; fi\n',
    );
    chmodSync(join(bin, "gh"), 0o755);
    env = {
      ...process.env,
      PATH: `${bin}${delimiter}${process.env.PATH}`,
      GIT_AUTHOR_NAME: "t",
      GIT_AUTHOR_EMAIL: "t@example.com",
      GIT_COMMITTER_NAME: "t",
      GIT_COMMITTER_EMAIL: "t@example.com",
      GIT_CONFIG_GLOBAL: join(root, "gitconfig"),
    };
    writeFileSync(env.GIT_CONFIG_GLOBAL, "[init]\n\tdefaultBranch = main\n");
    git(root, "init", "-q", "--bare", "origin.git");
    git(root, "clone", "-q", "origin.git", "repo");
    const repo = join(root, "repo");
    writeFileSync(join(repo, ".gitignore"), "node_modules/\ndist/\nsrc-tauri/target/\n");
    git(repo, "add", ".gitignore");
    commit(repo, "base");
    git(repo, "push", "-q", "-u", "origin", "main");
    withBuild(repo);

    const fixture = JSON.parse(readFileSync(join(here, "fixtures/clean-builds-pulls.json"), "utf8"));
    writeFileSync(join(bin, "pulls", "gh-fails.fail"), "");
    for (const branch of ["deleted-remote", "open-pr", "merged-kept-remote", "closed", "new-commits", "local-only", "gh-fails"]) {
      const wt = join(root, branch);
      git(repo, "worktree", "add", "-q", "-b", branch, wt);
      commit(wt, `${branch}-1`);
      const earlier = git(wt, "rev-parse", "HEAD");
      if (branch === "new-commits") commit(wt, `${branch}-2`);
      if (branch === "closed") {
        // A branch that tracks a file under an ignored build directory.
        mkdirSync(join(wt, "dist"));
        writeFileSync(join(wt, "dist/kept.js"), "kept");
        git(wt, "add", "-f", "dist/kept.js");
        git(wt, "commit", "-q", "-m", "dist");
      }
      if (branch === "deleted-remote") {
        // A branch whose checkout does not ignore node_modules.
        writeFileSync(join(wt, ".gitignore"), "src-tauri/target/\n");
        git(wt, "commit", "-q", "-am", "ignore");
      }
      if (branch !== "local-only") git(wt, "push", "-q", "-u", "origin", branch);
      const tip = git(wt, "rev-parse", "HEAD");
      if (fixture[branch]) {
        const pulls = fixture[branch].map((p) => ({ ...p, headRefOid: p.headRefOid === "<tip>" ? tip : earlier }));
        writeFileSync(join(bin, "pulls", `${branch}.json`), JSON.stringify(pulls));
      }
      withBuild(wt);
    }
    git(repo, "push", "-q", "origin", "--delete", "deleted-remote");
    git(repo, "push", "-q", "origin", "--delete", "new-commits");
    git(repo, "push", "-q", "origin", "--delete", "gh-fails");
    // A finished worktree whose node_modules another worktree links to.
    rmSync(join(root, "open-pr", "node_modules"), { recursive: true });
    symlinkSync(join(root, "merged-kept-remote", "node_modules"), join(root, "open-pr", "node_modules"));
    git(repo, "worktree", "add", "-q", "--detach", join(root, "detached"), "main");
    withBuild(join(root, "detached"));
  }, 60_000);
  afterEach(() => rmSync(root, { recursive: true, force: true }));

  const built = (name) => existsSync(join(root, name, "src-tauri/target")) || existsSync(join(root, name, "node_modules"));

  it("lists every worktree and removes nothing without --apply", () => {
    const r = run(join(root, "repo"));
    expect(r.status).toBe(0);
    expect(r.stdout).toMatch(/deleted-remote: remote branch deleted, would remove/);
    expect(r.stdout).toMatch(/merged-kept-remote: pull request #32 merged, would remove/);
    expect(r.stdout).toMatch(/closed: pull request #33 closed, would remove/);
    expect(r.stdout).toMatch(/open-pr: pull request #31 open, kept/);
    expect(r.stdout).toMatch(/new-commits: commits after pull request #34, kept/);
    expect(r.stdout).toMatch(/local-only: no pull request, kept/);
    expect(r.stdout).toMatch(/gh-fails: pull requests not read, kept/);
    expect(r.stdout).toMatch(/\(detached\): detached HEAD, kept/);
    expect(r.stdout).toMatch(/main: main, kept/);
    expect(r.stdout).toMatch(/Run with --apply/);
    for (const name of ["repo", "deleted-remote", "merged-kept-remote", "closed", "open-pr", "new-commits", "local-only", "gh-fails", "detached"]) {
      expect(built(name)).toBe(true);
    }
  }, 60_000);

  it("with --apply removes build output only from finished worktrees, and no source", () => {
    const r = run(join(root, "open-pr"), "--apply");
    expect(r.status).toBe(0);
    for (const name of ["deleted-remote", "merged-kept-remote", "closed"]) {
      expect(existsSync(join(root, name, "src-tauri/target"))).toBe(false);
      expect(existsSync(join(root, name, `${name}-1`))).toBe(true);
    }
    expect(existsSync(join(root, "merged-kept-remote", "node_modules/pkg/out"))).toBe(true);
    expect(lstatSync(join(root, "open-pr", "node_modules")).isSymbolicLink()).toBe(true);
    expect(r.stdout).toMatch(/merged-kept-remote {2}node_modules: linked from another worktree, left alone/);
    expect(r.stdout).not.toMatch(/open-pr {2}node_modules/);
    expect(existsSync(join(root, "closed", "node_modules"))).toBe(false);
    expect(readFileSync(join(root, "closed", "dist/kept.js"), "utf8")).toBe("kept");
    expect(existsSync(join(root, "deleted-remote", "node_modules"))).toBe(true);
    expect(r.stdout).toMatch(/closed {2}dist: tracked or not ignored here, left alone/);
    expect(r.stdout).toMatch(/deleted-remote {2}node_modules: tracked or not ignored here, left alone/);
    for (const name of ["repo", "open-pr", "new-commits", "local-only", "gh-fails", "detached"]) expect(built(name)).toBe(true);
    expect(run(join(root, "repo")).stdout).not.toMatch(/would remove/);
  }, 60_000);
});
