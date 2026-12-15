import { expect, it } from "vitest";
import { commandLabel } from "./commandLabel";

it.each([
  ["cd /tmp/work && npm test", "npm test"],
  ["cd '/tmp/a; b' ; npm ci && npm test", "npm ci && npm test"],
  ["cd /tmp/work\n# the slow one\nnpm test\nnpm run lint", "npm test"],
  ['cd /tmp; S=$(git -C api rev-parse HEAD); (cr review 12 > out.log 2>&1; echo "done")', 'cr review 12 > out.log 2>&1; echo "done")'],
  ['A=1 B="$(echo "x; y")" ./run --fast', "./run --fast"],
  ["for x in a/1 b/2; do r=${x%/*}; n=${x#*/}; ./check $r $n; done", "./check $r $n; done"],
  ['r=""; for i in $(seq 1 60); do r=$(gh run list); [ -n "$r" ] && break; sleep 10; done; gh run watch $r', "gh run watch $r"],
  ["set -euo pipefail; export CI=1; mkdir -p out && make", "make"],
  ["npm test", "npm test"],
  ["cdk deploy", "cdk deploy"],
])("labels %j by what it does", (command, label) => {
  expect(commandLabel(command)).toBe(label);
});

it("shows a command that is only setup as it is", () => {
  expect(commandLabel("cd /tmp/work")).toBe("cd /tmp/work");
  expect(commandLabel("sleep 30")).toBe("sleep 30");
  expect(commandLabel("")).toBe("command");
});

it("takes a command cut off inside quotes as far as it goes", () => {
  expect(commandLabel('cd /tmp; gh api graphql -f query="{repo…')).toBe('gh api graphql -f query="{repo…');
  expect(commandLabel('cd /tmp; S=$(git rev-parse "HE…')).toBe('cd /tmp; S=$(git rev-parse "HE…');
});

it("shortens links to pull requests and issues", () => {
  expect(commandLabel("cr review https://github.com/example/api.svc/pull/748 --rerun")).toBe("cr review api.svc#748 --rerun");
  expect(commandLabel("open https://github.com/example/api/issues/3#issuecomment-1")).toBe("open api#3");
});
