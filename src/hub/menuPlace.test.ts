import { describe, expect, it } from "vitest";
import { placeMenu, wrapIndex } from "./menuPlace";

const viewport = { width: 800, height: 600 };
const box = { width: 160, height: 120 };

describe("placeMenu", () => {
  it("keeps the asked position when the menu fits", () => {
    expect(placeMenu({ x: 100, y: 50 }, box, viewport)).toEqual({ left: 100, top: 50 });
  });
  it("moves left and up at the right and bottom edges", () => {
    expect(placeMenu({ x: 790, y: 590 }, box, viewport)).toEqual({ left: 636, top: 476 });
  });
  it("keeps the margin at the left and top edges", () => {
    expect(placeMenu({ x: -20, y: -5 }, box, viewport)).toEqual({ left: 4, top: 4 });
  });
});

describe("wrapIndex", () => {
  it("wraps forward and back", () => {
    expect(wrapIndex(3, 1, 4)).toBe(0);
    expect(wrapIndex(0, -1, 4)).toBe(3);
    expect(wrapIndex(-1, 1, 4)).toBe(0);
  });
});
