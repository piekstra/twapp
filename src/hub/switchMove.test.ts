import { describe, expect, it } from "vitest";
import { moveStands, moveTo } from "./switchMove";

describe("moveTo", () => {
  it("records where the move came from and counts moves", () => {
    const first = moveTo(null, "b", "a");
    expect(first).toEqual({ to: "b", from: "a", n: 1 });
    expect(moveTo(first, "c", "b")).toEqual({ to: "c", from: "b", n: 2 });
  });

  it("is no move when the session is already on screen", () => {
    const prev = { to: "b", from: "a", n: 3 };
    expect(moveTo(prev, "b", "b")).toBe(prev);
    expect(moveTo(null, "b", "b")).toBeNull();
  });
});

describe("moveStands", () => {
  const move = { to: "b", from: "a", n: 1 };
  it("stands while its session's terminal is on screen", () => {
    expect(moveStands(move, "b", true)).toBe(true);
  });
  it("ends on a move elsewhere or when the overview shows", () => {
    expect(moveStands(move, "c", true)).toBe(false);
    expect(moveStands(move, "b", false)).toBe(false);
    expect(moveStands(null, "b", true)).toBe(false);
  });
});
