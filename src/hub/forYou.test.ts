import { expect, it } from "vitest";
import type { Ask, AskKind, SessionView } from "./api";
import { forYou, forYouParts, forYouPressing, forYouSummary } from "./forYou";

const ask = (kind: AskKind, title: string) => ({ id: title, kind, title }) as Ask;
const command = { record: null, label: "Approve the apply", command: "shipit approve 1", url: null };
const page = { record: null, label: "Sign in", command: null, url: "https://id.example.com" };

function session(actions: object[], asks: Ask[] = []): SessionView {
  const feed = { run: "r", app: "shipit", version: "1.2.0", title: null, root: null, records: [], actions, children: [] };
  return { key: "/work/a", asks, status: { runs: [{ id: "r", feed }] } } as unknown as SessionView;
}

it("totals and counts what waits across sessions", () => {
  const list = forYou([session([command], [ask("decision", "Which one?"), ask("action", "Sign in")]), session([], [ask("action", "Sign in")])]);
  expect(list.total).toBe(4);
  expect(forYouParts(list)).toEqual(["1 waiting program", "1 decision", "2 actions"]);
  expect(forYouParts(list, ["action", "followup"])).toEqual(["2 actions"]);
});

it("names the one item that presses, and counts several in one line", () => {
  const line = (actions: object[], asks: Ask[] = []) => forYouSummary(forYou([session(actions, asks)]));
  expect(line([])).toBeNull();
  expect(line([command])).toBe("shipit 1.2.0 waits: Approve the apply");
  expect(line([command], [ask("followup", "Later")])).toBe("shipit 1.2.0 waits: Approve the apply");
  expect(line([], [ask("approval", "Run it"), ask("action", "Sign in")])).toBe("Approve: Run it");
  expect(line([], [ask("decision", "Which one?")])).toBe("Decide: Which one?");
  expect(line([command], [ask("decision", "Which one?")])).toBe("For you: 1 waiting program · 1 decision");
  expect(line([], [ask("decision", "Which one?"), ask("action", "Sign in")])).toBe("For you: 1 decision · 1 action");
});

it("presses for a command, an approval or a decision, not a link or an action", () => {
  const presses = (actions: object[], asks: Ask[] = []) => forYouPressing(forYou([session(actions, asks)]));
  expect(presses([command])).toBe(true);
  expect(presses([page])).toBe(false);
  expect(presses([], [ask("action", "Sign in")])).toBe(false);
  expect(presses([], [ask("decision", "Which one?")])).toBe(true);
});
