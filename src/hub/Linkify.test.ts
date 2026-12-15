import { describe, expect, it } from "vitest";
import { linkHost, shortUrl } from "./Linkify";

describe("shortUrl", () => {
  it("keeps the host and the last path segment", () => {
    expect(shortUrl("https://support.example.com/support/ticket/case-53658")).toBe("support.example.com…/case-53658");
    expect(shortUrl("https://git.example.com/group/project/-/merge_requests/228")).toBe("git.example.com…/228");
    expect(shortUrl("https://www.example.com/docs")).toBe("example.com/docs");
    expect(shortUrl("https://example.com")).toBe("example.com");
    expect(shortUrl("not a url")).toBe("not a url");
  });
});

it("names the host a feed link opens, and refuses anything but http(s)", () => {
  expect(linkHost("https://ci.example.com/runs/1")).toBe("ci.example.com");
  expect(linkHost("http://localhost:8080/x")).toBe("localhost:8080");
  expect(linkHost("https://github.com@evil.example/login")).toBe("evil.example");
  expect(linkHost("file:///etc/passwd")).toBeNull();
  expect(linkHost("javascript:alert(1)")).toBeNull();
  expect(linkHost("not a url")).toBeNull();
});
