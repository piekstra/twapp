import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { byLane, currentSummary, effortsOf, headlineOf, railGroup, sinceLabel, type SessionView } from "./api";
import { blockedLabel } from "./SessionRail";
import { fuzzyScore } from "./CommandPalette";

function session(over: Partial<SessionView> = {}): SessionView {
  return {
    key: "/w/a",
    name: "A",
    color: "",
    provider: "claude",
    session_id: null,
    ticket_key: null,
    chrome: false,
    override_terminal_theme: false,
    tabs: [],
    status: {
      state: "working",
      since: new Date().toISOString(),
      detail: null,
      title: null,
      last_message: null,
      transcript_path: null,
      transcript_len: 0,
      harness_pid: null,
    },
    summary: null,
    last_viewed: null,
    attention: false,
    lane: "background",
    blocked_since: null,
    checked_at: null,
    ...over,
  };
}

describe("headlineOf", () => {
  it("prefers the model summary, then the harness title, then the last message", () => {
    const base = session();
    expect(headlineOf({ ...base, status: { ...base.status, last_message: "line one\nline two" } })).toBe("line one");
    expect(headlineOf({ ...base, status: { ...base.status, title: "Harness title", last_message: "x" } })).toBe("Harness title");
    expect(
      headlineOf({
        ...base,
        summary: { headline: "Summary", doing: "", needs_user: null, generated_at: "", transcript_len: 0, source: "model" },
      }),
    ).toBe("Summary");
  });

  it("passes over a stale summary for the harness's last message", () => {
    const base = session();
    const old = { headline: "Awaiting go-ahead to merge", doing: "", needs_user: "Confirm the merge", generated_at: "", transcript_len: 1000, source: "model" as const };
    const working = (transcript_len: number): SessionView => ({ ...base, summary: old, status: { ...base.status, state: "working", transcript_len, last_message: "Merging now." } });
    expect(headlineOf(working(1400))).toBe("Merging now.");
    expect(headlineOf(working(1000))).toBe("Awaiting go-ahead to merge");
  });

  it("ignores the shell's own title when no harness is running", () => {
    const base = session();
    expect(headlineOf({ ...base, status: { ...base.status, state: "shell", title: "me@host:~/w" } })).toBe("");
  });
});

describe("railGroup", () => {
  it("groups by what the user has to do", () => {
    expect(railGroup(session({ attention: true }))).toBe("needs");
    expect(railGroup(session())).toBe("working");
    const s = session();
    expect(railGroup({ ...s, status: { ...s.status, state: "your_turn" } })).toBe("quiet");
  });
});

describe("sinceLabel", () => {
  it("formats elapsed time compactly", () => {
    const now = Date.parse("2026-01-02T00:00:00Z");
    expect(sinceLabel("2026-01-01T23:59:30Z", now)).toBe("30s");
    expect(sinceLabel("2026-01-01T23:15:00Z", now)).toBe("45m");
    expect(sinceLabel("2026-01-01T02:00:00Z", now)).toBe("22h");
    expect(sinceLabel("2025-12-28T00:00:00Z", now)).toBe("5d");
    expect(sinceLabel("not a date", now)).toBe("");
  });
});

describe("fuzzyScore", () => {
  it("ranks substrings above scattered matches and rejects non-matches", () => {
    expect(fuzzyScore("inv", "ABC-398 Invoice export")).toBeGreaterThan(fuzzyScore("inv", "infra review"));
    expect(fuzzyScore("xyz", "Invoice export")).toBe(-1);
    expect(fuzzyScore("", "anything")).toBe(0);
  });
});

describe("lanes", () => {
  it("orders sessions priority, background, blocked, parked, keeping the order within each", () => {
    const list = [
      session({ key: "b1", lane: "blocked" }),
      session({ key: "r1", lane: "parked" }),
      session({ key: "g1" }),
      session({ key: "p1", lane: "priority" }),
      session({ key: "g2" }),
      session({ key: "p2", lane: "priority" }),
    ];
    expect(byLane(list).map((s) => s.key)).toEqual(["p1", "p2", "g1", "g2", "b1", "r1"]);
  });

  it("shows how long a session has been blocked and when it was last checked", () => {
    const now = Date.parse("2026-09-23T12:00:00Z");
    const since = "2026-09-20T12:00:00Z";
    expect(blockedLabel(session({ lane: "blocked", blocked_since: since, checked_at: since }), now)).toBe("blocked 3d");
    expect(
      blockedLabel(session({ lane: "blocked", blocked_since: since, checked_at: "2026-09-23T10:00:00Z" }), now),
    ).toBe("blocked 3d · checked 2h ago");
    expect(blockedLabel(session({ lane: "priority", blocked_since: since }), now)).toBeNull();
  });
});

describe("effortsOf", () => {
  it("links sessions by epic, ticket and fork, and needs two to make a group", () => {
    const list = [
      session({ key: "a", name: "A", epic: "ABC-1 Payments" }),
      session({ key: "b", name: "B", epic: "ABC-1 Payments" }),
      session({ key: "c", name: "C", session_id: "c-id" }),
      session({ key: "d", name: "D", forked_from: "c-id" }),
      session({ key: "e", name: "E", ticket_key: "ABC-9" }),
      session({ key: "f", name: "F" }),
    ];
    const efforts = effortsOf(list);
    expect(efforts.get("a")).toBe("ABC-1 Payments");
    expect(efforts.get("b")).toBe("ABC-1 Payments");
    expect(efforts.get("c")).toBe("C");
    expect(efforts.get("d")).toBe("C");
    expect(efforts.has("e")).toBe(false);
    expect(efforts.has("f")).toBe(false);
  });

  it("puts an effort the user set before any link, and a fork follows its parent's", () => {
    const list = [
      session({ key: "a", epic: "ABC-1 Payments", effort: { name: "Checkout revamp", source: "user" } }),
      session({ key: "b", epic: "ABC-1 Payments" }),
      session({ key: "c", session_id: "c-id", effort: { name: "Checkout revamp", source: "auto" } }),
      session({ key: "d", forked_from: "c-id" }),
    ];
    const efforts = effortsOf(list);
    expect(efforts.get("a")).toBe("Checkout revamp");
    expect(efforts.has("b")).toBe(false);
    expect(efforts.get("d")).toBe("Checkout revamp");
  });

  it("puts a session with the one that started it, under that session's effort or name", () => {
    const list = [
      session({ key: "/w/cutover", name: "Bank cutover" }),
      session({ key: "/w/fix", name: "Fix redirect", started_by: "/w/cutover" }),
      session({ key: "/w/migrate", name: "Run migrations", started_by: "/w/fix" }),
      session({ key: "/w/plan", name: "Plan", effort: { name: "Q3 launch", source: "user" } }),
      session({ key: "/w/task", name: "Task", started_by: "/w/plan" }),
      session({ key: "/w/orphan", name: "Orphan", started_by: "/w/closed" }),
    ];
    const efforts = effortsOf(list);
    expect(["/w/cutover", "/w/fix", "/w/migrate"].map((k) => efforts.get(k))).toEqual(["Bank cutover", "Bank cutover", "Bank cutover"]);
    expect(efforts.get("/w/task")).toBe("Q3 launch");
    expect(efforts.has("/w/orphan")).toBe(false);
  });

  it("gives a chain of started sessions the same effort and name in any list order", () => {
    const grand = session({ key: "/w/g", name: "Grandchild", started_by: "/w/c" });
    const child = session({ key: "/w/c", name: "Child", started_by: "/w/r" });
    const root = session({ key: "/w/r", name: "Root" });
    for (const list of [[grand, child, root], [root, child, grand], [child, grand, root]]) {
      expect(list.map((s) => effortsOf(list).get(s.key))).toEqual(["Root", "Root", "Root"]);
      const withEffort = list.map((s) => (s === root ? { ...s, effort: { name: "Q3", source: "user" as const } } : s));
      expect(withEffort.map((s) => effortsOf(withEffort).get(s.key))).toEqual(["Q3", "Q3", "Q3"]);
    }
  });

  it("takes the original's effort before the starter's, as effort_up in efforts.rs does", () => {
    const list = [
      session({ key: "/w/starter", effort: { name: "Second", source: "user" } }),
      session({ key: "/w/original", session_id: "o-id", effort: { name: "First", source: "user" } }),
      session({ key: "/w/g", forked_from: "o-id", started_by: "/w/starter" }),
    ];
    expect(effortsOf(list).get("/w/g")).toBe("First");
  });

  it("names a loop of starters after one of its sessions without hanging", () => {
    const list = [session({ key: "/w/a", name: "A", started_by: "/w/b" }), session({ key: "/w/b", name: "B", started_by: "/w/a" })];
    const efforts = effortsOf(list);
    expect(efforts.get("/w/a")).toBe(efforts.get("/w/b"));
  });
});

describe("the staleness cases summary::is_stale in src-tauri/src/summary/mod.rs also runs", () => {
  type Case = { name: string; state: SessionView["status"]["state"]; summary_len: number; status_len: number; stale: boolean };
  const cases: Case[] = JSON.parse(readFileSync(new URL("../../src-tauri/tests/fixtures/summary/stale.json", import.meta.url), "utf8"));
  for (const c of cases) {
    it(c.name, () => {
      const base = session();
      const s: SessionView = {
        ...base,
        summary: { headline: "h", doing: "", needs_user: null, generated_at: "", transcript_len: c.summary_len, source: "model" },
        status: { ...base.status, state: c.state, transcript_len: c.status_len },
      };
      expect(currentSummary(s) === null).toBe(c.stale);
    });
  }
});

describe("the link cases effort_up in src-tauri/src/gui/efforts.rs also runs", () => {
  type Case = { name: string; sessions: Partial<SessionView>[]; expect: Record<string, string | null> };
  const cases: Case[] = JSON.parse(readFileSync(new URL("../../src-tauri/tests/fixtures/efforts/links.json", import.meta.url), "utf8"));
  // The window also names groups that have no effort, after an epic, a ticket
  // or a session, so only a case's efforts are compared.
  for (const c of cases) {
    it(c.name, () => {
      const list = c.sessions.map((s) => session({ ...s, name: s.key, effort: s.effort ? { name: s.effort as unknown as string, source: "user" } : null }));
      const efforts = effortsOf(list);
      const recorded = c.sessions.map((s) => s.effort as unknown as string | undefined).filter(Boolean);
      for (const [key, want] of Object.entries(c.expect)) {
        if (want) expect(efforts.get(key)).toBe(want);
        else expect(recorded).not.toContain(efforts.get(key));
      }
    });
  }
});
