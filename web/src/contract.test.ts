// @vitest-environment node
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { readUIMessageStream, type UIMessage } from "ai";
import { describe, expect, it } from "vitest";
import { decodeTabEvent } from "./api";
import { AGENT_STATES, ROLES, isAgentProgram, isAgentState, isRole } from "./generated/wire";
import { makeTransport } from "./transport";

const SSE_FIXTURE = fileURLToPath(new URL("../../crates/server/tests/fixtures/ui_stream_golden.sse", import.meta.url));
const WIRE_GOLDEN = fileURLToPath(new URL("../../crates/server/tests/fixtures/wire_golden.json", import.meta.url));

describe("wire contract with the Rust encoder", () => {
  it("the SDK's own transport parser turns the golden stream into one assistant message", async () => {
    const bytes = readFileSync(SSE_FIXTURE);
    const text = bytes.toString("utf8");
    const expected = text
      .split("\n")
      .filter((l) => l.startsWith("data: {"))
      .map((l) => JSON.parse(l.slice(6)) as { type: string; delta?: string })
      .filter((c) => c.type === "text-delta")
      .map((c) => c.delta)
      .join("");
    expect(expected.length).toBeGreaterThan(0);

    const realFetch = globalThis.fetch;
    globalThis.fetch = (async () =>
      new Response(bytes, {
        status: 200,
        headers: { "content-type": "text/event-stream", "x-vercel-ai-ui-message-stream": "v1" },
      })) as typeof fetch;
    try {
      const transport = makeTransport({ baseUrl: "http://127.0.0.1:1", token: "t", agentId: "a" });
      const chunks = await transport.sendMessages({
        chatId: "c",
        messageId: undefined,
        trigger: "submit-message",
        messages: [{ id: "u", role: "user", parts: [{ type: "text", text: "hi" }] }],
        abortSignal: undefined,
      });
      const errors: unknown[] = [];
      let last: UIMessage | undefined;
      let count = 0;
      for await (const m of readUIMessageStream({ stream: chunks, onError: (e) => errors.push(e), terminateOnError: true })) {
        last = m;
        count++;
      }
      expect(count).toBeGreaterThan(0);
      expect(errors).toEqual([]);
      expect(last?.role).toBe("assistant");
      expect(last?.id).toBe("msg_golden");
      const parts = last!.parts.filter((p) => p.type === "text");
      expect(parts).toHaveLength(1);
      expect((parts[0] as { text: string }).text).toBe(expected);
    } finally {
      globalThis.fetch = realFetch;
    }
  });

  it("validates golden JSON fixtures generated from Rust wire types", () => {
    const doc = JSON.parse(readFileSync(WIRE_GOLDEN, "utf8")) as {
      agents: Array<{ state: unknown; program?: unknown }>;
      messages: Array<{ role: unknown }>;
      events: Array<{ kind: { type: string; data: unknown } }>;
      error: { error: unknown; message: unknown };
      health: { schema_hash?: unknown };
    };
    expect(doc.agents.map((a) => a.state)).toEqual([...AGENT_STATES]);
    for (const a of doc.agents) {
      expect(isAgentState(a.state)).toBe(true);
      expect(isAgentProgram(a.program)).toBe(true);
    }
    expect(doc.messages.map((m) => m.role)).toEqual([...ROLES]);
    for (const m of doc.messages) {
      expect(isRole(m.role)).toBe(true);
    }
    const decoded = doc.events.map((e) => decodeTabEvent(e.kind));
    expect(decoded.filter((d) => d !== null)).toHaveLength(3); // agent_updated, message_appended, agent_closed
    expect(typeof doc.error.error).toBe("string");
    expect(typeof doc.error.message).toBe("string");
    expect(typeof doc.health.schema_hash).toBe("string");
  });
});
