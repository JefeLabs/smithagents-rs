import type { HostConfig } from "./host";
import {
  isAgentState,
  isRole,
  type AgentState,
  type ChatMessage,
  type Role,
} from "./generated/wire";

export { isAgentState, isRole, type AgentState, type ChatMessage, type Role };

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  constructor(status: number, code: string, message: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
  }
}

/** Only the hue is exposed: lightness and chroma come from the theme. */
export type AgentInfo = { id: string; name: string; color: { h: number }; state: AgentState };

export type TabEvent =
  | { type: "agent_updated"; data: AgentInfo }
  | { type: "message_appended"; data: ChatMessage }
  | { type: "agent_closed"; data: { agent_id: string } };

const PAGE_LIMIT = 1000; // daemon MAX_MESSAGE_LIMIT
const MAX_PAGES = 1000;

const bad = (what: string) => new ApiError(0, "bad_response", `The daemon returned a malformed ${what}.`);

/** Turns a non-2xx daemon response (`{error, message}` JSON) into an ApiError. */
export async function apiErrorFromResponse(res: Response): Promise<ApiError> {
  let code = "unknown";
  let message = `Request failed (${res.status}).`;
  try {
    const body: unknown = await res.json();
    if (typeof body === "object" && body !== null) {
      const b = body as { error?: unknown; message?: unknown };
      if (typeof b.error === "string") code = b.error;
      if (typeof b.message === "string") message = b.message;
    }
  } catch {
    // non-JSON body: keep defaults
  }
  return new ApiError(res.status, code, message);
}

async function request(cfg: HostConfig, path: string): Promise<unknown> {
  if (cfg.bridge) {
    try {
      return await cfg.bridge.request("GET", path);
    } catch (e) {
      if (e instanceof ApiError) throw e;
      if (typeof e === "object" && e !== null) {
        const err = e as { status?: unknown; code?: unknown; message?: unknown };
        if (typeof err.status === "number" && typeof err.code === "string" && typeof err.message === "string") {
          throw new ApiError(err.status, err.code, err.message);
        }
      }
      throw new ApiError(0, "network", "Could not reach the daemon.");
    }
  }
  let res: Response;
  try {
    res = await fetch(`${cfg.baseUrl}${path}`, { headers: { Authorization: `Bearer ${cfg.token}` } });
  } catch {
    throw new ApiError(0, "network", "Could not reach the daemon.");
  }
  if (!res.ok) throw await apiErrorFromResponse(res);
  try {
    return await res.json();
  } catch {
    throw new ApiError(res.status, "unknown", "The daemon returned an unreadable response.");
  }
}

function parseAgentInfo(raw: unknown, fallbackId?: string): AgentInfo | null {
  if (typeof raw !== "object" || raw === null) return null;
  const a = raw as Record<string, unknown>;
  const id = typeof a.id === "string" && a.id !== "" ? a.id : fallbackId;
  const color = a.color as { h?: unknown } | null | undefined;
  if (
    !id ||
    typeof a.name !== "string" ||
    !isAgentState(a.state) ||
    typeof color !== "object" ||
    color === null ||
    typeof color.h !== "number" ||
    !Number.isFinite(color.h)
  ) {
    return null;
  }
  return { id, name: a.name, color: { h: color.h }, state: a.state };
}

function parseChatMessage(raw: unknown): ChatMessage | null {
  if (typeof raw !== "object" || raw === null) return null;
  const m = raw as Record<string, unknown>;
  if (
    typeof m.id !== "string" ||
    typeof m.agent_id !== "string" ||
    typeof m.seq !== "number" ||
    !Number.isFinite(m.seq) ||
    !isRole(m.role) ||
    typeof m.text !== "string" ||
    typeof m.created_at !== "string"
  ) {
    return null;
  }
  return {
    id: m.id,
    agent_id: m.agent_id,
    seq: m.seq,
    role: m.role,
    text: m.text,
    created_at: m.created_at,
  };
}

export function decodeTabEvent(raw: unknown): TabEvent | null {
  if (typeof raw !== "object" || raw === null) return null;
  const ev = raw as { type?: unknown; data?: unknown };
  if (ev.type === "agent_updated") {
    const agent = parseAgentInfo(ev.data);
    return agent ? { type: "agent_updated", data: agent } : null;
  }
  if (ev.type === "message_appended") {
    const msg = parseChatMessage(ev.data);
    return msg ? { type: "message_appended", data: msg } : null;
  }
  if (ev.type === "agent_closed") {
    const d = ev.data as { agent_id?: unknown } | null | undefined;
    if (typeof d === "object" && d !== null && typeof d.agent_id === "string") {
      return { type: "agent_closed", data: { agent_id: d.agent_id } };
    }
    return null;
  }
  return null;
}

export async function getAgent(cfg: HostConfig): Promise<AgentInfo> {
  const raw = await request(cfg, `/v1/agents/${encodeURIComponent(cfg.agentId)}`);
  const parsed = parseAgentInfo(raw, cfg.agentId);
  if (!parsed) throw bad("agent");
  return parsed;
}

export async function getMessages(cfg: HostConfig, after = 0): Promise<ChatMessage[]> {
  const all: ChatMessage[] = [];
  let cursor = after;
  for (let pages = 0; pages < MAX_PAGES; pages++) {
    const rawPage = await request(
      cfg,
      `/v1/agents/${encodeURIComponent(cfg.agentId)}/messages?after=${cursor}&limit=${PAGE_LIMIT}`,
    );
    if (!Array.isArray(rawPage)) throw bad("message list");
    const page: ChatMessage[] = [];
    for (const item of rawPage) {
      const parsed = parseChatMessage(item);
      if (!parsed) throw bad("message");
      page.push(parsed);
    }
    all.push(...page);
    if (page.length < PAGE_LIMIT) return all;
    const last = page[page.length - 1]!.seq;
    if (last <= cursor) throw bad("message page (no progress)");
    cursor = last;
  }
  throw bad("message history (too many pages)");
}
