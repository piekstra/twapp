import { afterEach, expect, it, vi } from "vitest";
import { imageName } from "./ImageStrip";
import { loadClosedImages, saveClosedImages } from "./imageTurns";

afterEach(() => vi.unstubAllGlobals());

it("names a file by its folder and name, and a picture without one by its tool", () => {
  expect(imageName({ path: "/home/me/.cache/designs/espresso/preview.gif", media_type: "image/gif", data: null, tool: "Read" })).toBe("espresso/preview.gif");
  expect(imageName({ path: "~/a.png", media_type: "image/png", data: null, tool: "Read" })).toBe("~/a.png");
  expect(imageName({ path: null, media_type: "image/png", data: "AA==", tool: "mcp__studio__preview" })).toBe("preview image");
});

it("reads back where the strip was closed, and nothing from another version or shape", () => {
  const values = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => values.set(key, value),
  });
  expect(loadClosedImages()).toEqual({});
  saveClosedImages({ "/work/a": "t1" });
  expect(loadClosedImages()).toEqual({ "/work/a": "t1" });
  values.set("twapp-closed-images", JSON.stringify({ version: 1, closed: { "/work/a": "t1", "/work/b": 3 } }));
  expect(loadClosedImages()).toEqual({ "/work/a": "t1" });
  values.set("twapp-closed-images", JSON.stringify({ version: 2, closed: { "/work/a": "t1" } }));
  expect(loadClosedImages()).toEqual({});
  values.set("twapp-closed-images", "not json");
  expect(loadClosedImages()).toEqual({});
});
