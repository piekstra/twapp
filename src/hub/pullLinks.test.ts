import { describe, expect, it } from "vitest";
import { pullUrl } from "./pullLinks";

describe("pullUrl", () => {
  it("names a pull request with or without a tab or anchor after it", () => {
    expect(pullUrl("https://github.com/acme/web/pull/12")).toBe("https://github.com/acme/web/pull/12");
    expect(pullUrl("https://github.com/../web/pull/1")).toBeNull();
    expect(pullUrl("https://github.com/acme/./pull/1")).toBeNull();
    expect(pullUrl("https://github.com/acme/web.js/pull/12/files#diff-1")).toBe("https://github.com/acme/web.js/pull/12");
    expect(pullUrl("https://github.com/acme/web/pull/12#issuecomment-4")).toBe("https://github.com/acme/web/pull/12");
  });

  it("leaves other links alone", () => {
    expect(pullUrl("https://github.com/acme/web/issues/12")).toBeNull();
    expect(pullUrl("https://github.com/acme/web/pull/12abc")).toBeNull();
    expect(pullUrl("https://github.com/acme/web/pulls")).toBeNull();
    expect(pullUrl("https://example.com/acme/web/pull/12")).toBeNull();
  });
});
