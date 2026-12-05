import { describe, expect, it, vi } from "vitest";
import { ApiError, decodeTabEvent, getAgent, getMessages } from "./api";
import type { HostConfig } from "./host";

const cfg: HostConfig = { baseUrl: "http://127.0.0.1:1", token: "secret", agentId: "a1" };

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

function stub(fn: (url: string) => Response | Promise<Response>) {
  const f = vi.fn((url: string, _init?: RequestInit) => Promise.resolve(fn(url)));
  vi.stubGlobal("fetch", f);
  return f;
}

const agent = (id: string, extra = {}) => ({
  id, name: `n-${id}`, color: { l: 0.7, c: 0.1, h: 123 }, state: "idle",
  repo_id: "r", worktree_path: "/w", branch: "b", harness_session_id: null,
  created_at: "t", closed_at: null, ...extra,
});
const msg = (seq: number) => ({
  id: `m${seq}`, agent_id: "a1", seq, role: "user", text: `t${seq}`, created_at: "t",
});

describe("getAgent", () => {
  it("fetches GET /v1/agents/{id}, keeps only hue, sends bearer", async () => {
    const f = stub(() => json(agent("a1")));
    const a = await getAgent(cfg);
    expect(a).toEqual({ id: "a1", name: "n-a1", color: { h: 123 }, state: "idle" });
    const [url, init] = f.mock.calls[0]!;
    expect(url).toBe("http://127.0.0.1:1/v1/agents/a1");
    expect(new Headers(init?.headers).get("authorization")).toBe("Bearer secret");
  });

  it("propagates 404 not_found ApiError when the agent is absent", async () => {
    stub(() => json({ error: "not_found", message: "agent not found" }, 404));
    await expect(getAgent(cfg)).rejects.toMatchObject({ status: 404, code: "not_found" });
  });

  it("uses bridge.request when bridge is configured", async () => {
    const f = stub(() => {
      throw new Error("fetch should not be called");
    });
    const request = vi.fn().mockResolvedValue(agent("a1", { state: "waiting" }));
    const a = await getAgent({
      baseUrl: "",
      token: "",
      agentId: "a1",
      pushEvents: true,
      bridge: { request, openChatStream: vi.fn() },
    });
    expect(f).not.toHaveBeenCalled();
    expect(request).toHaveBeenCalledWith("GET", "/v1/agents/a1");
    expect(a.state).toBe("waiting");
  });
});

describe("getAgent validation", () => {
  it("malformed agent becomes bad_response", async () => {
    stub(() => json({ id: "a1", name: "x", color: null, state: "idle" }));
    await expect(getAgent(cfg)).rejects.toMatchObject({ status: 0, code: "bad_response" });
    stub(() => json({ id: "a1", name: "x", color: { h: "1" }, state: "idle" }));
    await expect(getAgent(cfg)).rejects.toMatchObject({ code: "bad_response" });
    stub(() => json({ id: "a1", name: "x", color: { h: 10 }, state: "bogus_state" }));
    await expect(getAgent(cfg)).rejects.toMatchObject({ code: "bad_response" });
  });
});

describe("getMessages", () => {
  it("sends bearer, supports incremental after cursor, and returns messages", async () => {
    const f = stub(() => json([msg(4)]));
    expect(await getMessages(cfg, 3)).toEqual([msg(4)]);
    const [url, init] = f.mock.calls[0]!;
    expect(url).toBe("http://127.0.0.1:1/v1/agents/a1/messages?after=3&limit=1000");
    expect(new Headers(init?.headers).get("authorization")).toBe("Bearer secret");
  });

  it("rejects malformed message role", async () => {
    stub(() => json([{ id: "m1", agent_id: "a1", seq: 1, role: "system", text: "hi", created_at: "t" }]));
    await expect(getMessages(cfg)).rejects.toMatchObject({ status: 0, code: "bad_response" });
  });

  it("pages until a short page", async () => {
    const f = stub((url) => {
      const after = Number(new URL(url).searchParams.get("after"));
      const limit = Number(new URL(url).searchParams.get("limit"));
      expect(limit).toBe(1000);
      if (after === 0) return json(Array.from({ length: 1000 }, (_, i) => msg(i + 1)));
      return json([msg(1001)]);
    });
    const all = await getMessages(cfg);
    expect(all).toHaveLength(1001);
    expect(f).toHaveBeenCalledTimes(2);
    expect(new URL(f.mock.calls[1]![0]).searchParams.get("after")).toBe("1000");
  });

  it("a non-advancing full page is rejected after bounded calls", async () => {
    const page = Array.from({ length: 1000 }, (_, i) => msg(i + 1));
    const f = stub(() => json(page));
    await expect(getMessages(cfg)).rejects.toMatchObject({ status: 0, code: "bad_response" });
    expect(f.mock.calls.length).toBeLessThanOrEqual(2);
  });

  it("caps the page count", async () => {
    let n = 0;
    const f = stub(() => {
      const base = n++ * 1000;
      return json(Array.from({ length: 1000 }, (_, i) => msg(base + i + 1)));
    });
    await expect(getMessages(cfg)).rejects.toMatchObject({ code: "bad_response" });
    expect(f.mock.calls.length).toBe(1000);
  });

  it.each([401, 404, 409])("maps %i daemon error body", async (status) => {
    stub(() => json({ error: "some_code", message: "boom" }, status));
    const e = await getMessages(cfg).catch((x) => x);
    expect(e).toBeInstanceOf(ApiError);
    expect(e).toMatchObject({ status, code: "some_code", message: "boom" });
  });

  it("non-JSON error body becomes unknown", async () => {
    stub(() => new Response("<html>bad gateway</html>", { status: 502 }));
    await expect(getMessages(cfg)).rejects.toMatchObject({ status: 502, code: "unknown" });
  });

  it("network failure becomes status 0 network", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.reject(new TypeError("failed"))));
    await expect(getMessages(cfg)).rejects.toMatchObject({ status: 0, code: "network" });
  });
});

describe("decodeTabEvent", () => {
  it("decodes agent_updated, message_appended, and agent_closed; rejects unknown", () => {
    expect(decodeTabEvent({ type: "agent_updated", data: agent("a1", { state: "blocked" }) })).toEqual({
      type: "agent_updated",
      data: { id: "a1", name: "n-a1", color: { h: 123 }, state: "blocked" },
    });
    expect(decodeTabEvent({ type: "message_appended", data: msg(5) })).toEqual({
      type: "message_appended",
      data: msg(5),
    });
    expect(decodeTabEvent({ type: "agent_closed", data: { agent_id: "a1" } })).toEqual({
      type: "agent_closed",
      data: { agent_id: "a1" },
    });
    expect(decodeTabEvent({ type: "agent_updated", data: agent("a1", { state: "nope" }) })).toBeNull();
    expect(decodeTabEvent({ type: "unknown", data: {} })).toBeNull();
  });
});
