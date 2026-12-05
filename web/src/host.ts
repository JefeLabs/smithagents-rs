export interface SmithBridge {
  request(method: string, path: string, body?: unknown): Promise<unknown>;
  openChatStream(agentId: string, text: string, signal?: AbortSignal): Promise<Response>;
  openExternal?: (href: string) => void;
}

export type HostConfig = {
  baseUrl: string;
  token: string;
  agentId: string;
  pushEvents?: boolean;
  bridge?: SmithBridge;
};

export class HostConfigError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "HostConfigError";
  }
}

const LOOPBACK = /^http:\/\/(127\.0\.0\.1|localhost):\d{1,5}$/;

function isBridge(raw: unknown): raw is SmithBridge {
  if (typeof raw !== "object" || raw === null) return false;
  const b = raw as Partial<SmithBridge>;
  return typeof b.request === "function" && typeof b.openChatStream === "function";
}

function consumeInjectedHost(): unknown {
  const win = window as unknown as { __SMITH_HOST__?: unknown };
  const injected = win.__SMITH_HOST__;
  if (injected !== undefined) {
    try {
      delete win.__SMITH_HOST__;
    } catch {
      // Ignore non-configurable property if defined externally in a test.
    }
  }
  return injected;
}

function validate(raw: unknown): HostConfig {
  if (typeof raw !== "object" || raw === null) {
    throw new HostConfigError("Host configuration is missing. Open this view from the SmithAgents desktop app.");
  }
  const o = raw as Record<string, unknown>;
  for (const key of ["baseUrl", "token", "agentId"] as const) {
    if (typeof o[key] !== "string" || o[key] === "") {
      throw new HostConfigError(`Host configuration is invalid: "${key}" must be a non-empty string.`);
    }
  }
  const { baseUrl, token, agentId } = o as HostConfig;
  const port = Number(baseUrl.slice(baseUrl.lastIndexOf(":") + 1));
  if (!LOOPBACK.test(baseUrl) || port < 1 || port > 65535) {
    throw new HostConfigError('Host configuration is invalid: "baseUrl" must be http://127.0.0.1:<port> or http://localhost:<port>.');
  }
  const cfg: HostConfig = { baseUrl, token, agentId };
  if (o.pushEvents === true) cfg.pushEvents = true;
  return cfg;
}

export function getHostConfig(): HostConfig {
  const win = window as unknown as {
    __SMITH_BRIDGE__?: unknown;
    __SMITH_AGENT_ID__?: unknown;
  };
  const injected = consumeInjectedHost();
  if (isBridge(win.__SMITH_BRIDGE__)) {
    const rawAgentId =
      (typeof injected === "object" && injected !== null
        ? (injected as { agentId?: unknown }).agentId
        : undefined) ??
      win.__SMITH_AGENT_ID__ ??
      (win.__SMITH_BRIDGE__ as unknown as { agentId?: unknown }).agentId;
    if (typeof rawAgentId !== "string" || rawAgentId === "") {
      throw new HostConfigError('Host configuration is invalid: "agentId" must be a non-empty string.');
    }
    return {
      baseUrl: "",
      token: "",
      agentId: rawAgentId,
      pushEvents: true,
      bridge: win.__SMITH_BRIDGE__,
    };
  }
  if (injected !== undefined) return validate(injected);
  if (import.meta.env.DEV) {
    const q = new URLSearchParams(window.location.search);
    if (q.has("daemon") || q.has("token") || q.has("agent")) {
      try {
        return validate({ baseUrl: q.get("daemon"), token: q.get("token"), agentId: q.get("agent") });
      } catch (e) {
        // The marker string must survive minification if this branch is ever not eliminated.
        throw new HostConfigError(`smith-dev-query-fallback: ${(e as Error).message}`);
      }
    }
  }
  return validate(undefined);
}
