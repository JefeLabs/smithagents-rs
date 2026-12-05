/** Mirrors `crates/center-host/src/lib.rs::external_target`. */
export const MAX_EXTERNAL_LEN = 8 * 1024;

const encoder = new TextEncoder();

/**
 * Normalizes and validates an external URL for `openExternal`:
 * only `http:` or `https:` with a non-empty host, no embedded credentials,
 * and UTF-8 byte length <= 8 KiB. Returns `null` if rejected.
 */
export function parseExternalUrl(raw: string | null | undefined): string | null {
  if (!raw || encoder.encode(raw).length > MAX_EXTERNAL_LEN) {
    return null;
  }
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    return null;
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    return null;
  }
  if (!parsed.hostname || parsed.username !== "" || parsed.password !== "") {
    return null;
  }
  return parsed.toString();
}
