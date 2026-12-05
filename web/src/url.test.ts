import { describe, expect, it } from "vitest";
import { MAX_EXTERNAL_LEN, parseExternalUrl } from "./url";

describe("parseExternalUrl", () => {
  it("accepts http and https with a host and normalizes", () => {
    expect(parseExternalUrl("https://example.com")).toBe("https://example.com/");
    expect(parseExternalUrl("http://127.0.0.1:8080/a?b=1#c")).toBe("http://127.0.0.1:8080/a?b=1#c");
  });

  it("rejects non-http(s), relative, empty, credentials, and >8 KiB targets", () => {
    for (const bad of [
      null,
      undefined,
      "",
      "/relative/path",
      "//evil.example/path",
      "javascript:alert(1)",
      "data:text/html,hi",
      "mailto:a@b.c",
      "file:///etc/passwd",
      "https://user@example.com/a",
      "https://user:pass@example.com/a",
      "https://:pass@example.com/a",
      "https://",
      `https://example.com/${"a".repeat(MAX_EXTERNAL_LEN)}`,
    ]) {
      expect(parseExternalUrl(bad)).toBeNull();
    }
  });

  it("accepts a URL of exactly 8 KiB", () => {
    const prefix = "https://example.com/";
    const exact = prefix + "a".repeat(MAX_EXTERNAL_LEN - prefix.length);
    expect(parseExternalUrl(exact)).toBe(exact);
  });
});
