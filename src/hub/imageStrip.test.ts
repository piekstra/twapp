import { afterEach, expect, it, vi } from "vitest";
import { imageName } from "./ImageStrip";
import { loadClosedTurns } from "./imageTurns";

afterEach(() => vi.unstubAllGlobals());

it("names a file by its folder and name, and a picture without one by its tool", () => {
  expect(imageName({ path: "/home/me/.cache/designs/espresso/preview.gif", media_type: "image/gif", data: null, tool: "Read" })).toBe("espresso/preview.gif");
  expect(imageName({ path: "~/a.png", media_type: "image/png", data: null, tool: "Read" })).toBe("~/a.png");
  expect(imageName({ path: null, media_type: "image/png", data: "AA==", tool: "mcp__studio__preview" })).toBe("preview image");
});

it("reads back the closed turns and drops anything else stored there", () => {
  const values = new Map([["twapp-closed-image-turns", JSON.stringify({ "/work/a": "t1", "/work/b": 3 })]]);
  vi.stubGlobal("localStorage", { getItem: (key: string) => values.get(key) ?? null });
  expect(loadClosedTurns()).toEqual({ "/work/a": "t1" });
  values.set("twapp-closed-image-turns", "not json");
  expect(loadClosedTurns()).toEqual({});
});
