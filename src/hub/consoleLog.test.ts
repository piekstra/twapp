import { describe as group, expect, it } from "vitest";
import { describe, rateLimit } from "./consoleLog";

group("describe", () => {
  it("describes bytes instead of writing them, at any depth", () => {
    const secret = new TextEncoder().encode("export TOKEN=abc123");
    expect(describe(secret)).toBe(`<Uint8Array ${secret.byteLength} bytes>`);
    expect(describe(secret.buffer)).toBe(`<ArrayBuffer ${secret.byteLength} bytes>`);
    const nested = describe({ message: secret, index: 3 });
    expect(nested).toBe(`{"message":"<Uint8Array ${secret.byteLength} bytes>","index":3}`);
    expect(nested).not.toContain("abc123");
  });

  it("keeps errors and clips long text, nested strings too", () => {
    expect(describe(new TypeError("Load failed"))).toBe("TypeError: Load failed");
    expect(describe("x".repeat(600))).toBe(`${"x".repeat(500)}...(100 more)`);
    const nested = describe({ text: "y".repeat(5000) });
    expect(nested.startsWith(`{"text":"${"y".repeat(491)}`)).toBe(true);
    expect(nested).toMatch(/^.{500}\.\.\.\(\d+ more\)$/);
  });

  it("survives what JSON cannot write", () => {
    const loop: Record<string, unknown> = {};
    loop.self = loop;
    expect(describe(loop)).toBe("[object Object]");
    expect(describe(undefined)).toBe("undefined");
  });
});

group("rateLimit", () => {
  it("lets through the limit each window and starts over after it", () => {
    const allow = rateLimit(20, 60_000);
    const first = Array.from({ length: 21 }, (_, i) => allow(1_000 + i));
    expect(first.filter(Boolean)).toHaveLength(20);
    expect(first[20]).toBe(false);
    expect(allow(61_000)).toBe(false);
    expect(allow(61_001)).toBe(true);
  });
});
