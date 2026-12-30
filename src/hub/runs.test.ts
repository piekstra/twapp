import { expect, it } from "vitest";
import type { FeedDetail, FeedRecord, Run } from "./api";
import {
  PILL_FRESH_MS,
  announceChanges,
  childStage,
  feedConditionLabel,
  feedProgram,
  feedStages,
  isWatcher,
  lastWords,
  pillRuns,
  runLabel,
  runSpan,
  runStateLabel,
  sinceClock,
  spanLabel,
  watchedLabel,
  watchers,
  workRuns,
  panelListsRuns,
  runningWork,
} from "./runs";

const now = Date.parse("2099-01-01T09:20:00Z");

function run(over: Partial<Run>): Run {
  return {
    id: "t",
    task_id: null,
    kind: "shell",
    description: null,
    command: "npm test",
    background: false,
    started_at: "2099-01-01T09:00:00Z",
    ended_at: null,
    state: "running",
    exit_code: null,
    output_path: null,
    last_event: null,
    ...over,
  };
}

it("leads the pill with the newest running run, then fresh failures, then other fresh ends", () => {
  const runs = [
    run({ id: "old-done", state: "done", ended_at: "2099-01-01T09:10:00Z" }),
    run({ id: "fresh-done", state: "done", ended_at: "2099-01-01T09:19:30Z" }),
    run({ id: "fresh-failed", state: "failed", exit_code: 1, ended_at: "2099-01-01T09:18:00Z" }),
    run({ id: "early", started_at: "2099-01-01T09:01:00Z" }),
    run({ id: "late", started_at: "2099-01-01T09:15:00Z" }),
  ];
  expect(pillRuns(runs, now).map((r) => r.id)).toEqual(["late", "early", "fresh-failed", "fresh-done"]);
  expect(pillRuns(undefined, now)).toEqual([]);
  // Once the last one is older than the pill's window, nothing is left.
  expect(pillRuns([runs[1]], Date.parse("2099-01-01T09:19:30Z") + PILL_FRESH_MS)).toEqual([]);
});

it("labels a run by its description, else its command without setup", () => {
  expect(runLabel(run({ description: "Run the unit tests" }), now)).toBe("Run the unit tests");
  expect(runLabel(run({ command: "set -e\nmake" }), now)).toBe("make");
});

it("says how long a run ran and how it ended", () => {
  expect(spanLabel(45_000)).toBe("45s");
  expect(spanLabel(372_000)).toBe("6m 12s");
  expect(spanLabel(3_840_000)).toBe("1h 4m");
  expect(runSpan(run({}), now)).toBe("20m");
  expect(runSpan(run({ state: "done", ended_at: "2099-01-01T09:02:30Z" }), now)).toBe("2m 30s");
  expect(runStateLabel(run({ background: true }))).toBe("running");
  expect(runStateLabel(run({ state: "failed", exit_code: 2 }))).toBe("exit 2");
  expect(runStateLabel(run({ kind: "monitor", state: "done" }))).toBe("ended");
  expect(runStateLabel(run({ state: "stopped" }))).toBe("stopped");
});

it("prefers a monitor's latest event over the output file's last line", () => {
  expect(lastWords(run({ last_event: "apply finished" }), { t: "tail" })).toBe("apply finished");
  expect(lastWords(run({}), { t: "tail" })).toBe("tail");
  expect(lastWords(run({}), undefined)).toBeNull();
});

it("says what a program in a shell tab reports", () => {
  expect(runStateLabel(run({ kind: "program", waiting: "permission" }))).toBe("waits on your approval");
  expect(runStateLabel(run({ kind: "program", waiting: "input" }))).toBe("waits on you");
  expect(runStateLabel(run({ kind: "program", progress: 40 }))).toBe("40%");
  expect(runStateLabel(run({ kind: "program" }))).toBe("running");
  expect(runStateLabel(run({ kind: "program", state: "failed" }))).toBe("error");
  expect(lastWords(run({ kind: "program", last_event: "Fixing gh" }), undefined)).toBe("Fixing gh");
});

it("leads the pill with a run that waits on the user", () => {
  const runs = [
    run({ id: "newer", started_at: "2099-01-01T09:19:00Z" }),
    run({ id: "waiting", kind: "program", waiting: "permission", started_at: "2099-01-01T09:00:00Z" }),
  ];
  expect(pillRuns(runs, now).map((r) => r.id)).toEqual(["waiting", "newer"]);
});

it("tells a screen reader when a run ends or starts waiting, once", () => {
  const ids = (said: Run[]) => said.map((r) => r.id);
  const working = run({ id: "p", kind: "program" });
  const waiting = run({ id: "p", kind: "program", waiting: "permission" });
  // First seen waiting: said; first seen working: not.
  let step = announceChanges(new Map(), [waiting]);
  expect(ids(step.said)).toEqual(["p"]);
  expect(ids(announceChanges(new Map(), [working]).said)).toEqual([]);
  // Unchanged: not said again. Back to work: silent. Waiting again: said.
  step = announceChanges(step.next, [waiting]);
  expect(ids(step.said)).toEqual([]);
  step = announceChanges(step.next, [working]);
  expect(ids(step.said)).toEqual([]);
  step = announceChanges(step.next, [waiting]);
  expect(ids(step.said)).toEqual(["p"]);
  // Waiting, then failed: said.
  step = announceChanges(step.next, [run({ id: "p", kind: "program", state: "failed", ended_at: "2099-01-01T09:19:00Z" })]);
  expect(ids(step.said)).toEqual(["p"]);
});

function record(over: Partial<FeedRecord>): FeedRecord {
  return { id: null, title: null, state: "working", kind: null, progress: null, msg: null, ...over };
}

function feed(over: Partial<FeedDetail>): FeedDetail {
  return {
    run: "20990101T091000Z-shipit-4101-a1b2",
    app: "shipit",
    version: null,
    title: null,
    condition: "running",
    root: null,
    records: [],
    links: [],
    actions: [],
    notes: [],
    end: null,
    children: [],
    ...over,
  };
}

it("shows a feed's records as stages indented under their parents", () => {
  const stages = feedStages(
    feed({
      records: [
        record({ id: "api", title: "api" }),
        record({ id: "api/run", title: "Run", state: "done" }),
        record({ id: "api/gate", title: "Gate", state: "blocked", kind: "permission" }),
        record({ id: "api/infra", state: "error" }),
      ],
    }),
  );
  expect(stages.map((s) => [s.label, s.depth, s.glyph, s.tone, s.said])).toEqual([
    ["api", 0, "●", "working", "working"],
    ["Run", 1, "✓", "done", "done"],
    ["Gate", 1, "◆", "waiting", "waits on your approval"],
    ["infra", 1, "✕", "error", "failed"],
  ]);
  // Records that all sit deep start at the left.
  expect(feedStages(feed({ records: [record({ id: "web/run" })] }))[0].depth).toBe(0);
  expect(feedStages(feed({}))).toEqual([]);
});

it("says when a feed's run stopped without an end or cannot be checked", () => {
  expect(feedConditionLabel(feed({}))).toBeNull();
  expect(feedConditionLabel(feed({ condition: "ended" }))).toBeNull();
  expect(feedConditionLabel(feed({ condition: "lost" }))).toBe("stopped without reporting how it ended");
  expect(feedConditionLabel(feed({ condition: "unknown" }))).toBe("ran where it cannot be checked from here");
  expect(feedProgram(feed({ version: "1.42.0" }))).toBe("shipit 1.42.0");
});

it("shows a run a feed run started by its root record, else how it ended", () => {
  const working = childStage(feed({ app: "buildit", root: record({ progress: 60, msg: "Pushing layers" }) }));
  expect([working.label, working.tone, working.record.progress, working.record.msg]).toEqual(["buildit", "working", 60, "Pushing layers"]);
  const ended = childStage(feed({ title: "build the image", condition: "ended", end: { state: "error", kind: null, exit: 1, msg: "push refused" } }));
  expect([ended.label, ended.tone, ended.record.msg]).toEqual(["build the image", "error", "push refused"]);
  expect(childStage(feed({ condition: "lost" })).tone).toBe("quiet");
});

it("names a feed run listed on its own and says how it ended", () => {
  const own = run({ kind: "feed", description: "release api", command: "shipit 1.42.0", state: "failed", exit_code: 3 });
  expect(runLabel(own, now)).toBe("release api");
  expect(runStateLabel(own)).toBe("exit 3");
  expect(runStateLabel(run({ kind: "feed", waiting: "permission" }))).toBe("waits on your approval");
});

const watcher = (over: Partial<Run>) => run({ background: true, description: "Wait for the next comment", command: "python3 comments.py next", ...over });

it("tells a watcher from work by what it is, not by its age", () => {
  for (const yes of [
    watcher({}),
    watcher({ description: "Watch for pull requests that need a review" }),
    watcher({ description: null, command: "twapp decision wait 80c65472" }),
    watcher({ description: "Ask about the release", command: 'twapp decision add "Ship it?" --option Yes --option No --wait' }),
    watcher({ description: "The answer", command: "cd /work/a && twapp blocker wait 1a2b --every 5" }),
    watcher({ description: null, command: "slck --profile dev watch wait C0TEST/1.2" }),
    run({ kind: "monitor", background: true, description: "Apply events" }),
  ]) expect(isWatcher(yes, now), yes.description ?? yes.command).toBe(true);
  for (const no of [
    watcher({ background: false }),
    watcher({ description: "Build the release", started_at: "2098-12-01T09:00:00Z" }),
    watcher({ description: "Review PR 46 once CI passes" }),
    watcher({ description: "Rebuild the watch window", command: "echo twapp decision wait" }),
    watcher({ description: "Ask about the release", command: 'twapp decision add "Ship it?" --option Yes --option No' }),
    watcher({ description: "Watchdog tests" }),
    watcher({ description: "Watch the release until it serves" }),
    watcher({ waiting: "permission" }),
    watcher({ progress: 40 }),
    run({ kind: "program", description: "Watch the build" }),
  ]) expect(isWatcher(no, now), no.description ?? no.command).toBe(false);
});

it("keeps watchers out of the work, except one that failed", () => {
  const runs = [
    run({ id: "tests" }),
    watcher({ id: "watching", started_at: "2099-01-01T09:19:00Z" }),
    watcher({ id: "got-it", state: "done", ended_at: "2099-01-01T09:19:30Z" }),
    watcher({ id: "killed", state: "stopped", ended_at: "2099-01-01T09:19:30Z" }),
    watcher({ id: "broke", state: "failed", exit_code: 1, ended_at: "2099-01-01T09:19:30Z" }),
  ];
  expect(pillRuns(runs, now).map((r) => r.id)).toEqual(["tests", "broke"]);
  expect(workRuns(runs, now).map((r) => r.id)).toEqual(["tests", "broke"]);
  expect(watchers(runs, now).map((r) => r.id)).toEqual(["watching"]);
});

it("names what a watcher waits for and since when", () => {
  expect(watchedLabel(watcher({}), now)).toBe("comment");
  expect(watchedLabel(watcher({ description: "Watch for pull requests that need a review" }), now)).toBe("pull requests that need a review");
  expect(watchedLabel(watcher({ description: "Watch the apply" }), now)).toBe("apply");
  expect(watchedLabel(watcher({ description: "Watch" }), now)).toBe("Watch");
  const at = new Date(2099, 0, 5, 7, 35);
  expect(sinceClock(watcher({ started_at: "" }), now)).toBe("watching");
  const started = watcher({ started_at: at.toISOString() });
  const time = at.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  expect(sinceClock(started, at.getTime() + 3_600_000)).toBe(`since ${time}`);
  expect(sinceClock(started, at.getTime() + 3 * 86_400_000)).toMatch(/^since .*5.*, /);
});

it("names a clock wait by its time and keeps it apart from work until it comes", () => {
  const wait = run({
    background: true, description: null, started_at: "2099-01-01T14:55:00Z",
    command: 'until [ "$(date -u +%H%M)" -ge 1518 ]; do sleep 20; done; ./check --all',
  });
  const before = Date.parse("2099-01-01T15:17:00Z");
  const after = Date.parse("2099-01-01T15:19:00Z");
  const at = new Date("2099-01-01T15:18:00Z").toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  expect([isWatcher(wait, before), runLabel(wait, before)]).toEqual([true, `Wait until ${at}`]);
  expect([isWatcher(wait, after), runLabel(wait, after)]).toEqual([false, "./check --all"]);
  expect(runLabel({ ...wait, description: "Check the sync at 15:18" }, before)).toBe("Check the sync at 15:18");
});

it("names another sleep loop by what it checks, and still shows it as work", () => {
  const wait = run({ background: true, description: null, command: "until grep -q Done out.log; do sleep 2; done" });
  expect([isWatcher(wait, now), runLabel(wait, now)]).toEqual([false, "Wait until grep -q Done out.log"]);
});

it("labels a list of runs at the time given, not at each one's place in it", () => {
  const command = 'until [ "$(date -u +%H%M)" -ge 1518 ]; do sleep 20; done; ./check';
  const waits = [1, 2].map((n) => run({ id: `w${n}`, background: true, description: null, started_at: "2099-01-01T14:55:00Z", command }));
  expect(waits.map((r) => runLabel(r, Date.parse("2099-01-01T15:20:00Z")))).toEqual(["./check", "./check"]);
});

it("finds a waiting command after any setup, and only there", () => {
  const command = (text: string) => run({ background: true, description: null, command: text });
  const now = Date.parse("2099-01-01T15:00:00Z");
  expect(isWatcher(command("S=$(date); cd /work && twapp decision wait 1a2b"), now)).toBe(true);
  expect(isWatcher(command("S=$(date); cd /work && make"), now)).toBe(false);
  expect(isWatcher(command("cd /work && make && twapp decision wait 1a2b"), now)).toBe(false);
});

it("lists running work in the panel only while its section is open in a shown sidebar", () => {
  const going = [run({ id: "a" })];
  expect(runningWork(going, now).map((r) => r.id)).toEqual(["a"]);
  expect(panelListsRuns(going, now, true, true)).toBe(true);
  expect(panelListsRuns(going, now, false, true)).toBe(false);
  expect(panelListsRuns(going, now, true, false)).toBe(false);
});

it("does not count ended runs or watchers as listed in the panel", () => {
  const ended = [run({ id: "e", state: "done", exit_code: 0, ended_at: "2099-01-01T09:19:00Z" })];
  expect(panelListsRuns(ended, now, true, true)).toBe(false);
  const watcher = [run({ id: "w", kind: "monitor", description: "Watch the deploy" })];
  expect(panelListsRuns(watcher, now, true, true)).toBe(false);
  expect(panelListsRuns(undefined, now, true, true)).toBe(false);
});
