import { afterEach, expect, it, vi } from "vitest";
import { loadLayout, saveLayout } from "./layout";

afterEach(() => vi.unstubAllGlobals());

it("introduces Parked folded without losing existing lane choices, then preserves unfolding", () => {
  const values = new Map([["twapp-layout", JSON.stringify({
    collapsedLanes: ["priority"], switcherCollapsedLanes: [], sidebarWidth: 480,
  })]]);
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => values.set(key, value),
  });
  const upgraded = loadLayout();
  expect(upgraded.collapsedLanes).toEqual(["priority", "parked"]);
  expect(upgraded.switcherCollapsedLanes).toEqual(["parked"]);
  expect(upgraded.sidebarWidth).toBe(480);
  saveLayout({ ...upgraded, collapsedLanes: ["priority"], switcherCollapsedLanes: [] });
  expect(loadLayout().collapsedLanes).toEqual(["priority"]);
  expect(loadLayout().switcherCollapsedLanes).toEqual([]);
});

it("starts with every stopped session showing, and keeps the lanes chosen to hide them", () => {
  const values = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => values.set(key, value),
  });
  expect(loadLayout().hideStoppedLanes).toEqual([]);
  saveLayout({ ...loadLayout(), hideStoppedLanes: ["priority", "background"] });
  expect(loadLayout().hideStoppedLanes).toEqual(["priority", "background"]);
  values.set("twapp-layout", JSON.stringify({ version: 2, hideStoppedLanes: ["priority", "nonsense"] }));
  expect(loadLayout().hideStoppedLanes).toEqual(["priority"]);
});
