import { invoke } from "@tauri-apps/api/core";
import type { OutputChannel } from "./outputChannel";
import type { AgentProvider } from "../types";

/** Copy through the system clipboard; the webview's clipboard API can refuse a write. */
export const copyText = (text: string): Promise<void> =>
  invoke<void>("hub_copy_text", { text }).catch(() => navigator.clipboard.writeText(text));

/** Asks the window to open a shell tab in a session with a command typed in. */
export const RUN_IN_SHELL_EVENT = "twapp:run-in-shell";
/** A command typed into the session's prompt as its harness's `!` command. */
export const RUN_IN_SESSION_EVENT = "twapp:run-in-session";
/** What `RUN_IN_SESSION_EVENT` carries: the command, and how to tell the
 * button why it was refused and when it is done. */
export interface RunInSessionDetail {
  key: string;
  command: string;
  fail: (why: string) => void;
  settled: () => void;
}

export type SessionState =
  | "starting"
  | "working"
  | "needs_approval"
  | "your_turn"
  | "errored"
  | "shell"
  | "exited"
  | "suspended";

export interface SessionStatus {
  state: SessionState;
  since: string;
  detail: string | null;
  title: string | null;
  last_message: string | null;
  transcript_path: string | null;
  transcript_len: number;
  harness_pid: number | null;
  /** What each subagent still at work was started for. */
  background_agents?: string[];
  /** The commands the agent runs or ran lately, running ones first. */
  runs?: Run[];
}

export type RunState = "running" | "done" | "failed" | "stopped";

/** A command the agent runs or ran: a shell call, or a monitor whose output
 * lines come back to it as events. Times are RFC 3339. */
export interface Run {
  /** The tool call that started it. */
  id: string;
  task_id: string | null;
  /** A shell call, a Monitor call, a program in a shell tab that reports its
   * state over OSC 7501, or a program's run from the session's status feeds
   * that no command is known to have started. */
  kind: "shell" | "monitor" | "program" | "feed";
  /** The agent's one-line description of the call. */
  description: string | null;
  command: string;
  background: boolean;
  started_at: string;
  ended_at: string | null;
  state: RunState;
  exit_code: number | null;
  output_path: string | null;
  /** The latest event a monitor reported, or a program's message. */
  last_event: string | null;
  /** How far a program says it is, in percent. */
  progress?: number;
  /** What a program waits on: "permission", "question", "auth" or "input". */
  waiting?: string;
  /** What the program the command ran reports in its status feed. */
  feed?: FeedDetail;
}

/** A record of a program's run, from its status feed. */
export interface FeedRecord {
  /** `null` for the root record. */
  id: string | null;
  title: string | null;
  state: "idle" | "working" | "blocked" | "done" | "error";
  /** What a blocked record waits on: "permission", "question" or "auth". */
  kind: string | null;
  progress: number | null;
  msg: string | null;
}

/** What a program reports in its status feed about one run. Its records are
 * those that stand now: a run that ended or was lost keeps only its done and
 * error records, and its blocked ones while its end waits on a person. Its
 * actions are shown, never run or opened unless the user clicks. */
export interface FeedDetail {
  run: string;
  app: string;
  version: string | null;
  title: string | null;
  /** "unknown": written where its process cannot be checked, shown as lost. */
  condition: "running" | "ended" | "lost" | "unknown";
  root: FeedRecord | null;
  records: FeedRecord[];
  links: { record: string | null; rel: string | null; label: string; url: string }[];
  actions: { record: string | null; label: string; command: string | null; url: string | null }[];
  notes: { record: string | null; level: "info" | "warn" | "error"; msg: string }[];
  end: { state: string; kind: string | null; exit: number; msg: string } | null;
  /** Runs it started. */
  children: FeedDetail[];
}

/** Memory and CPU of every process under a session's live terminals. */
export interface SessionResources {
  rss_kb: number;
  /** %CPU in tenths of a percent; one busy core is 1000. */
  cpu_tenths: number;
  processes: number;
}

/** What a session takes on disk, measured on request. */
export interface SessionDisk {
  key: string;
  dir_kb: number | null;
  /** Claude Code's scratch directory for the session's conversation. */
  temp_kb: number | null;
  /** A walk ran past its time limit, so the sizes leave part of the session out. */
  gave_up: boolean;
  measured_at: string;
}

/** The last disk measurement, and whether one is running. */
export interface DiskReport {
  running: boolean;
  sessions: SessionDisk[];
}

/** An agent process no session's terminal started, with everything below it. */
export interface OutsideAgent {
  pid: number;
  provider: AgentProvider;
  /** The harness and its first argument, such as `claude daemon`. */
  command: string;
  started_by: string;
  age_secs: number;
  resources: SessionResources;
  /**
   * What finished background work usually leaves behind: hosted by a daemon,
   * or a background host whose parent is gone, nothing but agent processes
   * under it, not busy, at least half an hour old. Only these can be stopped.
   */
  leftover: boolean;
  /** Hosts background work for many sessions; never stopped from here. */
  daemon: boolean;
}

/** `hub:disk`: one session measured, or the measurement over (`session` null). */
export interface DiskEvent {
  session: SessionDisk | null;
  running: boolean;
}

export interface Summary {
  headline: string;
  doing: string;
  needs_user: string | null;
  generated_at: string;
  transcript_len: number;
  source: "model" | "free";
  for_state?: string | null;
  suggested_name?: string | null;
  main_effort?: string | null;
  tangent?: { title: string; done: boolean } | null;
}

/** A session's Slack route (`slack_asks` in config.yaml) and its state. */
export interface SlackRoute {
  /** The route's name; null when no route matches the session. */
  route: string | null;
  /** "Workspace #channel". */
  label: string | null;
  /** ok; failing (calls fail and are retried); stopped (until `twapp slack resume`); none. */
  state: "ok" | "failing" | "stopped" | "none";
  error: string | null;
  /** Other routes the session matches too; the first in config.yaml wins. */
  also?: string[];
  /** Open items posted there, by id, with a link to each card when there is one. */
  posted?: Record<string, string | null>;
  /** Open items kept out of Slack while the user is at the Mac (`when: away`). */
  held?: string[];
  /** Where open items that name another route than the session's go (`--route`), by id: "Workspace #channel". */
  labels?: Record<string, string>;
  /** Open items that name a route config.yaml does not have, by id, with that name: posted nowhere. */
  missing?: Record<string, string>;
}

/** The check of old asks with their sessions, one session at a time. */
export interface AskCheckView {
  running: boolean;
  /** The user stopped it before every session was asked. */
  stopped: boolean;
  /** Sessions, and how many of them are through. */
  total: number;
  done: number;
  /** The session being asked. */
  current: string | null;
  /** Why the next session is not woken yet. */
  hold: string | null;
  /** Asks closed since their session was asked, and asks it says still stand. */
  closed: number;
  kept: number;
  failed: { key: string; name: string; error: string }[];
}

/** Where an item was asked besides this window; null while that is not known
 * and for what is never asked elsewhere. */
export function askWhere(ask: Ask, slack: SlackRoute | null | undefined): { text: string; link?: string } | null {
  if (ask.kind !== "decision" && ask.kind !== "approval") return null;
  const missing = slack?.missing?.[ask.id];
  if (missing) return { text: `Not in Slack: it names route ${missing}, which config.yaml does not have` };
  const own = slack?.labels?.[ask.id];
  if (!slack?.route && !own) return { text: "Asked only in this window" };
  const label = own ?? slack?.label ?? slack?.route ?? "";
  const link = slack?.posted?.[ask.id];
  if (link !== undefined) return { text: `${isAskedOfTeammate(ask) ? "In Slack" : "Also in Slack"}: ${label}`, link: link ?? undefined };
  if (slack?.held?.includes(ask.id)) return { text: `Asked only here for now; goes to Slack (${label}) when you are away` };
  return null;
}

/** Messages a Codex session should have by now and does not. */
export interface NotArrived {
  count: number;
  since: string;
  /** The first message's first line. */
  text: string;
  why: string;
}

/** A tangent the session took away from its main effort. */
export interface Yak {
  id: string;
  title: string;
  status: "shaving" | "shaved" | "set_aside";
  first_seen: string;
  last_seen: string;
  sightings: number;
  transcript_bytes: number;
}

export interface PullInfo {
  title: string;
  state: "open" | "draft" | "merged" | "closed";
  checks?: "passing" | "failing" | "pending" | null;
  review?: "approved" | "changes_requested" | "review_required" | null;
  head: string;
  author: string;
  updated_at: string;
}

export interface Pull {
  url: string;
  repo: string;
  number: number;
  /** Opened in the session, or added with `twapp pr add`. */
  worked_on: boolean;
  first_seen: string;
  last_seen: string;
  mentions: number;
  info?: PullInfo | null;
  fetched_at?: string | null;
  fetch_error?: string | null;
}

export interface TicketHistoryEntry {
  key: string;
  title?: string | null;
  status?: string | null;
  url?: string | null;
  source?: string | null;
  first_seen: string;
  last_seen: string;
  /** When it was last the linked ticket; none when only summaries named it. */
  linked_at?: string | null;
  linked_by?: string | null;
}

export interface YakLog {
  yaks: Yak[];
  main_effort?: string | null;
}

export interface TabView {
  tab: string;
  title: string;
  started: boolean;
  alive: boolean;
}

export interface SessionView {
  key: string;
  name: string;
  color: string;
  provider: AgentProvider;
  session_id: string | null;
  ticket_key: string | null;
  chrome: boolean;
  override_terminal_theme: boolean;
  tabs: TabView[];
  status: SessionStatus;
  /** Null when none of the session's terminals is live. */
  resources?: SessionResources | null;
  summary: Summary | null;
  last_viewed: string | null;
  attention: boolean;
  lane: Lane;
  blocked_since: string | null;
  checked_at: string | null;
  /** A name the summarizer suggests, not yet taken or dismissed. */
  name_suggestion?: string | null;
  /** A ticket the summaries find the session working under, when the user linked another. */
  ticket_suggestion?: string | null;
  /** Set for an archived session: its note, or "" when it has none. */
  archive_note?: string | null;
  /** Set for a quick task, a session that leaves the window once its agent marks it done. */
  quick_task?: QuickTask | null;
  /** Open blockers recorded in the session directory. */
  blockers?: Blocker[];
  /** Open decisions, actions and follow-ups the agent recorded for the user. */
  asks?: Ask[];
  /** Permission dialogs that wait in the session and can be answered elsewhere too. */
  dialogs?: Ask[];
  yaks?: YakLog;
  pulls?: Pull[];
  ticket_history?: TicketHistoryEntry[];
  /** The linked ticket as last fetched. */
  ticket?: { title: string; status: string; url?: string | null } | null;
  /** The effort the user put the session in, one an agent named when it started a session for it, or one "Find related" found. */
  effort?: { name: string; source: "user" | "agent" | "auto" } | null;
  /** The Slack route its decisions and actions go to; unset while config.yaml sets no slack_asks routes. */
  slack?: SlackRoute | null;
  /** Null until a message to a Codex session is three minutes late. */
  not_arrived?: NotArrived | null;
  epic?: string | null;
  /** The session id this one was forked from. */
  forked_from?: string | null;
  /** The key of the session whose agent started this one; the list shows it under that session. */
  started_by?: string | null;
  /** What the main tab's last start did: resumed a conversation or began one. */
  launch_kind?: "resume" | "new" | null;
  /** The running agent lacks the current twapp session instructions. */
  stale_context?: boolean;
  /** The backend's verdict (`summary::is_stale` in src-tauri/src/summary/mod.rs), for `twapp status --json` readers; the window computes its own from live status. */
  summary_stale?: boolean;
}

/** Something the session waits on outside itself (`twapp blocker`). */
export type AskKind = "decision" | "approval" | "action" | "followup";

export interface Ask {
  id: string;
  kind: AskKind;
  title: string;
  context?: string | null;
  options?: string[];
  command?: string | null;
  /** For an approval: the directory its command runs in, and when it expires. */
  cwd?: string | null;
  expires_at?: string | null;
  after?: string | null;
  reference?: string | null;
  /** Files the user needs to see, as absolute paths. */
  attachments?: string[];
  /** Facts the user weighs, as label and value rows (`--fact`). */
  facts?: { label: string; value: string }[];
  /** For a decision: the answer the session recommends, and why (`--recommend`, `--why`). */
  recommendation?: { choice: string; why?: string | null } | null;
  status: "open" | "done" | "dropped";
  created_at: string;
  updated_at?: string | null;
  /** When its session last said that it still stands. */
  stands_at?: string | null;
  /** For an approval: a permission dialog the session shows itself. */
  dialog?: boolean;
  /** For a decision: the teammates it asks in Slack (`--ask`), whose answer closes it. */
  asked?: { id: string; name: string }[];
  /** For a decision or an approval: the Slack route it names in place of its session's (`--route`). */
  route?: string | null;
  /** For a follow-up: how large its agent judged it (`--size`); none is a regular session. */
  size?: FollowupSize | null;
}

export type FollowupSize = "quick" | "regular" | "effort";

/** Whether a decision asks a teammate rather than the user. */
export function isAskedOfTeammate(ask: Ask): boolean {
  return ask.kind === "decision" && (ask.asked?.length ?? 0) > 0;
}

/** "Dana", "Sam and Dana", "Sam, Dana and Lee". */
export function askedNames(ask: Ask): string {
  const names = (ask.asked ?? []).map((p) => p.name);
  return names.length <= 1 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

export interface Blocker {
  id: string;
  title: string;
  party?: string | null;
  kind?: string | null;
  reference?: string | null;
  check?: string | null;
  /** The pull request URL, ticket key or repository whose reports reach the blocker. */
  on?: string | null;
  status: "waiting" | "updated" | "resolved";
  created_at: string;
  last_checked_at?: string | null;
  changed_at?: string | null;
  excerpt?: string | null;
  check_error?: string | null;
  check_approved: boolean;
  /** The external item the blocker watches (`twapp blocker add --watch`), `<source>:<id>`. */
  watch?: string | null;
  /** The item and its source as the watcher last saw them, for a watching blocker. */
  watched?: Watched | null;
  history?: { at: string; kind: string; text?: string; by?: string | null }[];
}

export interface Watched {
  /** The item's status at the last poll; none before the first. */
  status?: string | null;
  terminal: boolean;
  last_polled_at?: string | null;
  last_error?: string | null;
  source?: WatchSource | null;
  /** Why the source cannot be used: missing or not loading. */
  source_error?: string | null;
  /** Why the watcher's own files cannot be read, which stops every poll. */
  state_error?: string | null;
}

export interface WatchPollResult {
  approved: boolean;
  changed: boolean;
  /** Why no poll ran now: the source's limits. */
  refused?: string | null;
}

export interface WatchSource {
  name: string;
  command: string;
  id_pattern: string;
  /** The source file's SHA-256, which an approval names. */
  digest: string;
  approved: boolean;
  /** The error that paused it, while paused. */
  paused?: string | null;
}

/** What a session said happened to a pull request, ticket or repository (`twapp report`). */
export interface Report {
  at: string;
  /** The reporting session's name and directory. */
  by: string;
  by_key: string;
  /** Pull request URLs, ticket keys and repositories (owner/repo). */
  on: string[];
  text: string;
  /** The sessions whose blockers it reached, by name. */
  reached: string[];
}

export type Lane = "priority" | "background" | "blocked" | "parked";

export const LANES: { lane: Lane; label: string }[] = [
  { lane: "priority", label: "Priority" },
  { lane: "background", label: "Background" },
  { lane: "blocked", label: "Blocked" },
  { lane: "parked", label: "Parked" },
];

/** Sessions in lane order (priority, background, blocked, parked), keeping the
 * user's order within each lane. */
export function byLane(sessions: SessionView[]): SessionView[] {
  return LANES.flatMap(({ lane }) => sessions.filter((s) => (s.lane ?? "background") === lane));
}

export interface HubSnapshot {
  sessions: SessionView[];
  selected: string | null;
  host_error: string | null;
  /** Quick tasks archived once done, newest first. */
  completed?: CompletedTask[];
  /** The last restart that stopped agents, until the user dismisses its note. */
  restart?: RestartReport | null;
  /** Free disk space and its thresholds, once the window has read them. */
  disk?: DiskState | null;
  /** The check of old asks, until its result is closed. */
  ask_check?: AskCheckView | null;
}

export interface DiskState {
  free_bytes: number;
  total_bytes: number;
  /** Sessions at work are told below this (`disk.warn_below`). */
  warn_below_bytes: number;
  /** Below this no session a restart stopped is woken (`restart.min_free_disk`). */
  min_free_bytes: number;
  level: "ok" | "low" | "critical";
  /** The disk guard's last pass. */
  guard?: { at: number; freed_kib: number; removed: number } | null;
}

export interface RestartReport {
  /** What ended the agents ("The Mac restarted at 09:30 on 2030-01-02"). */
  cause: string;
  /** Waking them has begun. */
  started: boolean;
  /** None of them is waiting or starting. */
  settled: boolean;
  /** Why the next one is not started yet, while the Mac is short of memory or disk, or busy. */
  held?: string | null;
  sessions: { key: string; name: string; outcome: "waiting" | "starting" | "woken" | "told" | "failed"; error: string | null }[];
}

export interface QuickTask {
  /** Set when the agent ran `twapp done`; the window archives the task once its turn ends and the user is not on it. */
  done?: { at: string; summary: string; in_turn: boolean } | null;
}

export interface CompletedTask {
  key: string;
  name: string;
  done_at: string;
  summary: string;
  archived_at: string;
  /** Why the copy of its conversation failed; Reopen still resumes it from the harness's own transcript. */
  archive_error?: string | null;
  /** Out of the window, with the copy of its conversation still being written; Reopen waits for it. */
  copying?: boolean;
}

export interface TriageItem {
  key: string;
  reason: string;
}

export interface Triage {
  order: TriageItem[];
  observations: string[];
  generated_at: string;
}

export interface UsageReport {
  days: number;
  summaries: number;
  triages: number;
  efforts?: number;
  failed: number;
  tokens: number;
  cost_usd: number;
  calls_today: number;
  daily_limit: number;
  claude_session_tokens: number | null;
}

export function compactNumber(n: number): string {
  if (n >= 1e9) return `${(n / 1e9).toFixed(1)}B`;
  if (n >= 1e6) return `${(n / 1e6).toFixed(1)}M`;
  if (n >= 1e3) return `${(n / 1e3).toFixed(1)}k`;
  return String(n);
}

/** twapp's share of the user's Claude tokens, as a readable percentage. */
export function usageShare(r: UsageReport): string | null {
  if (!r.claude_session_tokens) return null;
  const pct = (100 * r.tokens) / r.claude_session_tokens;
  if (pct === 0) return "0%";
  if (pct < 0.01) return "under 0.01%";
  return `${pct < 1 ? pct.toFixed(2) : pct.toFixed(1)}%`;
}

/** An image the agent showed: the `index`th of a tool call's images. `path` is
 * the file it read, null for one with no file; `at` is where the transcript
 * keeps its copy. */
export interface TurnImage {
  path: string | null;
  media_type: string;
  tool: string;
  call: string;
  index: number;
  at: number;
}

/** The images of the latest turn that showed any; `latest` is the tool call
 * of the newest one, which changes whenever the agent shows another. */
export interface TurnImages {
  latest: string;
  images: TurnImage[];
}

export const hubApi = {
  snapshot: () => invoke<HubSnapshot>("hub_snapshot"),
  reports: (limit?: number) => invoke<Report[]>("hub_reports", { limit: limit ?? null }),
  open: (directory: string) => invoke<string>("hub_open", { directory }),
  select: (key: string) => invoke("hub_select", { key }),
  reorder: (keys: string[]) => invoke("hub_reorder", { keys }),
  restartWake: () => invoke<boolean>("hub_restart_wake"),
  restartDismiss: () => invoke("hub_restart_dismiss"),
  slackResume: (route: string) => invoke("hub_slack_resume", { route }),
  setLane: (key: string, lane: Lane) => invoke("hub_set_lane", { key, lane }),
  dismissName: (key: string, name: string) => invoke("hub_dismiss_name", { key, name }),
  dismissTicket: (key: string, ticket: string) => invoke("hub_dismiss_ticket", { key, ticket }),
  /** Resolves true when the outcome was pasted into the session for the user to submit. */
  askClose: (key: string, id: string, outcome: "answered" | "done" | "dropped" | "here" | "yours", answer: string | null, send: boolean) =>
    invoke<boolean>("hub_ask_close", { key, id, outcome, answer, send }),
  /** Send a Codex session again what has not reached it. */
  owedSend: (key: string) => invoke("hub_owed_send", { key }),
  /** Send none of what a Codex session is owed: it was told another way. */
  owedDrop: (key: string) => invoke("hub_owed_drop", { key }),
  /** Ask the sessions of these asks whether each still stands. */
  checkAsks: (items: { key: string; id: string }[]) => invoke("hub_check_asks", { items }),
  checkAsksStop: () => invoke("hub_check_asks_stop"),
  checkAsksDismiss: () => invoke("hub_check_asks_dismiss"),
  askStartSession: (key: string, id: string) => invoke<string>("hub_ask_start_session", { key, id }),
  archive: (directory: string, note: string | null) => invoke("archive_session", { directory, note }),
  /** Restore a completed quick task's conversation and start it again, no longer marked done. */
  reopenTask: (key: string) => invoke("hub_reopen_task", { key }),
  /** Clear a quick task's done mark, so it stays in the window. */
  keepTask: (key: string) => invoke("hub_keep_task", { key }),
  ungroup: (key: string) => invoke("hub_ungroup", { key }),
  unarchive: (directory: string) => invoke("unarchive_session", { directory }),
  setEffort: (key: string, name: string | null) => invoke("hub_set_effort", { key, name }),
  findEfforts: () => invoke<number>("hub_find_efforts"),
  yakReport: (days: number) => invoke<YakReport>("hub_yak_report", { days }),
  journalDays: () => invoke<JournalDayRow[]>("hub_journal_days"),
  journalDay: (day: string, mode: JournalMode) => invoke<JournalDay>("hub_journal_day", { day, mode }),
  journalPeriod: (id: string, mode: JournalMode) => invoke<JournalPeriod>("hub_journal_period", { id, mode }),
  /** Resolves true when the check's output changed. `command` is the text the user was shown. */
  blockerCheck: (key: string, id: string, approve: boolean, once = false, command: string | null = null) =>
    invoke<boolean>("hub_blocker_check", { key, id, approve, once, command }),
  pullsRefresh: (key: string) => invoke("hub_pulls_refresh", { key }),
  /** Each pull request's description by URL; the snapshot leaves them out. */
  pullBodies: (key: string) => invoke<Record<string, string>>("hub_pull_bodies", { key }),
  pullHide: (key: string, url: string) => invoke("hub_pull_hide", { key, url }),
  blockerSet: (key: string, id: string, action: "seen" | "resolve" | "remove") => invoke("hub_blocker_set", { key, id, action }),
  watchPoll: (topic: string, digest: string, approve: boolean) => invoke<WatchPollResult>("hub_watch_poll", { topic, digest, approve }),
  watchResume: (source: string) => invoke("hub_watch_resume", { source }),
  blockerNote: (key: string, id: string, text: string) => invoke("hub_blocker_note", { key, id, text }),
  blockerSend: (key: string, id: string) => invoke("hub_blocker_send", { key, id }),
  rename: (directory: string, newName: string) => invoke("rename_session", { directory, newName }),
  start: (key: string, tab: string, rows: number, cols: number, channel: OutputChannel) =>
    invoke("hub_start", { key, tab, rows, cols, channel }),
  /** A line for the window's log; never fails the caller. */
  log: (message: string) => {
    invoke("hub_log", { message }).catch(() => {});
  },
  write: (key: string, tab: string, data: string) => invoke("hub_write", { key, tab, data }),
  resize: (key: string, tab: string, rows: number, cols: number) =>
    invoke("hub_resize", { key, tab, rows, cols }),
  /** `input` is typed into the new tab's shell when it starts, without Enter. */
  newTab: (key: string, input: string | null = null) => invoke<string>("hub_new_tab", { key, input }),
  runInSession: (key: string, command: string) => invoke<void>("hub_run_in_session", { key, command }),
  renameTab: (key: string, tab: string, title: string) =>
    invoke("hub_rename_tab", { key, tab, title }),
  closeTab: (key: string, tab: string) => invoke("hub_close_tab", { key, tab }),
  close: (key: string) => invoke("hub_close", { key }),
  summarize: (key: string) => invoke("hub_summarize", { key }),
  triage: () => invoke<Triage>("hub_triage"),
  usage: (days = 7) => invoke<UsageReport>("hub_usage", { days }),
  sessionDisk: () => invoke<DiskReport>("hub_session_disk"),
  turnImages: (key: string) => invoke<TurnImages | null>("hub_turn_images", { key }),
  /** The last line each listed run wrote to its output file, by run id. */
  runOutputs: (key: string) => invoke<Record<string, string>>("hub_run_outputs", { key }),
  /** The transcript's copy of an image, as a data URL. */
  turnImage: (key: string, { at, call, index }: TurnImage) => invoke<string>("hub_turn_image", { key, at, call, index }),
  /** False when a measurement is already running. */
  measureDisk: () => invoke<boolean>("hub_measure_disk"),
  outsideAgents: () => invoke<OutsideAgent[]>("hub_outside_agents"),
  /** True when it ended; refused unless it is still a leftover outside every session. */
  stopOutsideAgent: (pid: number) => invoke<boolean>("hub_stop_outside_agent", { pid }),
};

export const STATE_LABELS: Record<SessionState, string> = {
  starting: "Starting",
  working: "Working",
  needs_approval: "Needs approval",
  your_turn: "Your turn",
  errored: "Error",
  shell: "Shell",
  exited: "Exited",
  suspended: "Not running",
};

/** Rail group a session belongs to. */
export function railGroup(s: SessionView): "needs" | "working" | "quiet" {
  if (s.attention || s.status.state === "needs_approval") return "needs";
  if (s.status.state === "working" || s.status.state === "starting") return "working";
  return "quiet";
}

/** The summary, unless it describes an earlier point of the conversation
 * than the working session is at: its headline and needs would then be a
 * question the user already answered. Computed from the live status, as
 * `summary::is_stale` does in the backend; both test suites run the cases in
 * src-tauri/tests/fixtures/summary/stale.json. */
export function currentSummary(s: SessionView): Summary | null {
  const summary = s.summary ?? null;
  const working = s.status.state === "working" || s.status.state === "needs_approval";
  const moved = s.status.transcript_len > 0 && summary !== null && summary.transcript_len !== s.status.transcript_len;
  return working && moved ? null : summary;
}

/** The best one-line description available for a session. */
export function headlineOf(s: SessionView): string {
  const harnessRunning = !["starting", "shell", "exited", "suspended"].includes(s.status.state);
  return (
    currentSummary(s)?.headline ||
    (harnessRunning ? s.status.title : null) ||
    firstLine(s.status.last_message)
  );
}

export function firstLine(text: string | null | undefined): string {
  if (!text) return "";
  const line = text.split("\n").find((l) => l.trim()) || "";
  return line.length > 140 ? line.slice(0, 137) + "..." : line;
}

export function sinceLabel(iso: string, now = Date.now()): string {
  const t = Date.parse(iso);
  if (Number.isNaN(t)) return "";
  const secs = Math.max(0, Math.floor((now - t) / 1000));
  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);
  if (mins < 60) return `${mins}m`;
  const hours = Math.floor(mins / 60);
  if (hours < 48) return `${hours}h`;
  return `${Math.floor(hours / 24)}d`;
}

/**
 * The effort each session belongs to: the one the user set or an agent named, else one "Find
 * related sessions" found, else a group the sessions' own links make (the same
 * epic or ticket, one forked from or started by the other). A forked or
 * started session takes the effort of the nearest session up its links that
 * has one. A group of linked sessions is named after its epic or ticket, else
 * after its top-most starter or original. A link needs two sessions.
 * `effort_up` in `src-tauri/src/gui/efforts.rs` walks the same links in the same
 * order when a session starts another.
 */
export function effortsOf(sessions: SessionView[]): Map<string, string> {
  const result = new Map<string, string>();
  for (const s of sessions) if (s.effort?.name) result.set(s.key, s.effort.name);

  const byId = new Map(sessions.filter((s) => s.session_id).map((s) => [s.session_id!, s]));
  const byKey = new Map(sessions.map((s) => [s.key, s]));
  const linksOf = (s: SessionView) =>
    [s.forked_from ? byId.get(s.forked_from) : undefined, s.started_by ? byKey.get(s.started_by) : undefined].filter(
      (from): from is SessionView => !!from && from.key !== s.key,
    );
  // The nearest effort up a session's links, looked up in the efforts set
  // above only, so the result does not depend on the list's order.
  const inherited = (s: SessionView): string | undefined => {
    const seen = new Set([s.key]);
    const queue = linksOf(s);
    for (let from = queue.shift(); from; from = queue.shift()) {
      if (seen.has(from.key)) continue;
      seen.add(from.key);
      const name = result.get(from.key);
      if (name) return name;
      queue.push(...linksOf(from));
    }
    return undefined;
  };
  const taken = new Map<string, string>();
  for (const s of sessions) {
    if (result.has(s.key)) continue;
    const name = inherited(s);
    if (name) taken.set(s.key, name);
  }
  for (const [key, name] of taken) result.set(key, name);

  const loose = sessions.filter((s) => !result.has(s.key));
  const parent = new Map(loose.map((s) => [s.key, s.key]));
  const find = (k: string): string => {
    while (parent.get(k) !== k) k = parent.get(k)!;
    return k;
  };
  const join = (a: string, b: string) => parent.set(find(a), find(b));
  const label = new Map<string, string>();
  const linked = new Set<string>();
  const seen = new Map<string, string>();
  for (const s of loose) {
    for (const [kind, value] of [["epic", s.epic], ["ticket", s.ticket_key]] as const) {
      if (!value) continue;
      const id = `${kind}:${value}`;
      const other = seen.get(id);
      if (other) {
        join(s.key, other);
        label.set(s.key, value);
        label.set(other, value);
      } else seen.set(id, s.key);
    }
    for (const from of linksOf(s)) {
      if (!parent.has(from.key)) continue;
      join(s.key, from.key);
      linked.add(s.key);
    }
  }
  const groups = new Map<string, SessionView[]>();
  for (const s of loose) {
    const root = find(s.key);
    groups.set(root, [...(groups.get(root) ?? []), s]);
  }
  for (const members of groups.values()) {
    if (members.length < 2) continue;
    const name =
      members.map((m) => label.get(m.key)).find(Boolean) ?? (members.find((m) => !linked.has(m.key)) ?? members[0]).name;
    for (const m of members) result.set(m.key, name);
  }
  return result;
}

export interface DayStat {
  summaries: number;
  tangent_summaries: number;
  bytes: number;
  tangent_bytes: number;
}

export interface YakReport {
  days: [string, DayStat][];
  total: DayStat;
  sessions: { key: string; name: string; main_effort: string | null; stat: DayStat; yaks_started: number; deleted?: boolean }[];
  yaks: { key: string; session: string; title: string; status: Yak["status"]; first_seen: string; sightings: number; transcript_bytes: number; deleted?: boolean }[];
  first_day: string | null;
}

/** `read` shows what is on disk; `write` writes a missing or stale entry; `rewrite` writes it again. */
export type JournalMode = "read" | "write" | "rewrite";

export interface JournalDayRow {
  day: string;
  headline: string | null;
  sessions: number;
  complete: boolean;
  pending: boolean;
}

export interface JournalDigest {
  headline: string;
  overview: string;
  bullets: string[];
  efforts: { name: string; sessions: string[]; done: string[]; state?: string | null }[];
}

export interface JournalFacts {
  day: string;
  sessions: {
    key: string;
    name: string;
    effort?: string | null;
    ticket?: string | null;
    ticket_title?: string | null;
    main_effort?: string | null;
    headlines: string[];
    prompts: string[];
    replies?: string[];
    notes: string[];
  }[];
  blockers: {
    session: string;
    title: string;
    party?: string | null;
    reference?: string | null;
    since: string;
    opened_today: boolean;
    resolved_today: boolean;
    waiting: boolean;
    events: string[];
  }[];
  yaks: { session: string; title: string; status: Yak["status"]; started_today: boolean }[];
  /** Sessions deleted that day: finished work. */
  wrapped_up?: { session: string; main_effort?: string | null; ticket?: string | null; started?: string }[];
  stat: DayStat;
}

export interface JournalDayRecord {
  day: string;
  generated_at: string;
  complete: boolean;
  facts: JournalFacts;
  digest?: JournalDigest | null;
  error?: string | null;
}

export interface JournalDay {
  record: JournalDayRecord | null;
  path: string | null;
}

export interface JournalPeriod {
  id: string;
  label: string;
  previous: string;
  next: string | null;
  record: {
    id: string;
    kind: "week" | "month" | "year";
    label: string;
    from: string;
    to: string;
    generated_at: string;
    complete: boolean;
    entries: { id: string; label: string; headline: string }[];
    digest?: JournalDigest | null;
    error?: string | null;
  } | null;
  path: string | null;
}

export function formatBytes(n: number): string {
  if (n >= 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  if (n >= 1024) return `${Math.round(n / 1024)} KB`;
  return `${n} B`;
}

/**
 * Paste the update into the session's input and bring its terminal forward,
 * where the user reads the message and presses Enter to send it.
 */
export async function sendToSession(key: string, id: string, onSelect?: (key: string) => void) {
  await hubApi.blockerSend(key, id);
  onSelect?.(key);
  window.dispatchEvent(new CustomEvent("twapp:focus-terminal"));
}

/** One pull request as the review view shows it (`pull_view::PullView`). */
export interface PullView {
  url: string;
  forge: string;
  repo: string;
  number: number;
  title: string;
  body: string;
  state: "open" | "draft" | "merged" | "closed";
  author: string;
  created_at: string;
  updated_at: string;
  base: string;
  head: string;
  labels: string[];
  review: "approved" | "changes_requested" | "review_required" | null;
  conflicts: boolean | null;
  additions: number;
  deletions: number;
  file_count: number;
  checks: { name: string; state: Outcome; url: string | null }[];
  commits: { sha: string; title: string; author: string; at: string }[];
  commit_count: number;
  timeline: PullEvent[];
  threads: PullThread[];
  pictures: PullPicture[];
  deploys: PullDeploy[];
  truncated: string[];
}

/** How a check or a deployment went (`pull_view::Outcome`). */
export type Outcome = "success" | "failure" | "pending" | "inactive";

/** Who wrote a comment (`pull_view::Origin`): automation's and what the forge hides are folded. */
export type PullOrigin = "person" | "automation" | "hidden";

export type PullEvent =
  | { kind: "comment"; author: string; at: string; body: string; url: string; from: PullOrigin }
  | { kind: "review"; author: string; at: string; state: "approved" | "changes_requested" | "commented" | "dismissed"; body: string; url: string; from: PullOrigin };

export interface PullThread {
  path: string;
  line: number | null;
  original_line: number | null;
  resolved: boolean;
  outdated: boolean;
  diff_hunk: string;
  comments: { author: string; from: PullOrigin; at: string; body: string; url: string }[];
}

export interface PullPicture {
  src: string;
  alt: string;
  author: string | null;
  at: string;
  /** The comment or review it is in; null for the description. */
  url: string | null;
}

export interface PullDeploy {
  environment: string;
  state: Outcome;
  at: string;
  includes: boolean | null;
  deployed_at: string | null;
  preview: boolean;
  url: string | null;
  log_url: string | null;
}

export const pullViewApi = {
  fetch: (url: string) => invoke<PullView>("hub_pull_view", { url }),
};
