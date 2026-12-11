import { beforeEach, expect, it, vi } from "vitest";
import type { TurnImage } from "./api";
import { loadPicture } from "./pictures";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

/** The files and transcript copies there are to read. */
let files: Record<string, string>;
let copies: Record<string, string>;

beforeEach(() => {
  files = {};
  copies = {};
  invoke.mockReset().mockImplementation(async (command: string, args: { path?: string; call?: string }) => {
    const found = command === "read_file_base64" ? files[args.path!] : copies[args.call!];
    if (found === undefined) throw command === "read_file_base64" ? `File not found: ${args.path}` : "no copy";
    return found;
  });
});

let calls = 0;
const image = (path: string | null): TurnImage => ({ path, media_type: "image/png", tool: "Read", call: `call-${++calls}`, index: 0, at: 7 });

it("loads the file, once for each time the agent showed it", async () => {
  const shown = image("/d/a.gif");
  files["/d/a.gif"] = "ONE";
  expect(await loadPicture(shown, "/work")).toEqual({ src: "data:image/gif;base64,ONE" });
  files["/d/a.gif"] = "TWO";
  expect((await loadPicture(shown, "/work")).src).toContain("ONE");
  expect((await loadPicture(image("/d/a.gif"), "/work")).src).toContain("TWO");
  expect(invoke).toHaveBeenCalledTimes(2);
});

it("shows the copy the agent saw once the file is gone, and for an image with no file", async () => {
  const gone = image("/d/gone.png");
  copies[gone.call] = "data:image/png;base64,COPY";
  expect(await loadPicture(gone, "/work")).toEqual({ src: "data:image/png;base64,COPY", missing: "File not found: /d/gone.png" });
  expect(invoke).toHaveBeenLastCalledWith("hub_turn_image", { key: "/work", at: 7, call: gone.call, index: 0 });

  const drawn = image(null);
  copies[drawn.call] = "data:image/png;base64,DRAWN";
  expect(await loadPicture(drawn, "/work")).toEqual({ src: "data:image/png;base64,DRAWN" });
});

it("says the file is not found when there is no copy either, and tries again next time", async () => {
  const gone = image("/d/late.png");
  await expect(loadPicture(gone, "/work")).rejects.toThrow("File not found: /d/late.png");
  files["/d/late.png"] = "NOW";
  expect((await loadPicture(gone, "/work")).src).toContain("NOW");
});

it("drops the oldest pictures past its size", async () => {
  const first = image("/d/big.png");
  files["/d/big.png"] = "x".repeat(40 * 1024 * 1024);
  await loadPicture(first, "/work");
  await loadPicture(image("/d/big.png"), "/work");
  invoke.mockClear();
  await loadPicture(first, "/work");
  expect(invoke).toHaveBeenCalledTimes(1);
});
