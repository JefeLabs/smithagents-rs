import { DefaultChatTransport, type UIMessage } from "ai";
import { ApiError, apiErrorFromResponse } from "./api";
import type { HostConfig } from "./host";

function lastUserText(messages: UIMessage[]): string {
  const last = [...messages].reverse().find((m) => m.role === "user");
  return (last?.parts ?? []).flatMap((p) => (p.type === "text" ? [p.text] : [])).join("");
}

export function makeTransport(cfg: HostConfig): DefaultChatTransport<UIMessage> {
  return new DefaultChatTransport<UIMessage>({
    api: cfg.bridge
      ? `/v1/agents/${encodeURIComponent(cfg.agentId)}/chat`
      : `${cfg.baseUrl}/v1/agents/${encodeURIComponent(cfg.agentId)}/chat`,
    headers: (): Record<string, string> => (cfg.bridge ? {} : { Authorization: `Bearer ${cfg.token}` }),
    prepareSendMessagesRequest: ({ messages }) => ({ body: { text: lastUserText(messages) } }),
    fetch: (async (input: RequestInfo | URL, init?: RequestInit) => {
      let res: Response;
      try {
        if (cfg.bridge) {
          let text = "";
          if (typeof init?.body === "string") {
            const parsed = JSON.parse(init.body) as { text?: unknown };
            if (typeof parsed.text === "string") text = parsed.text;
          }
          res = await cfg.bridge.openChatStream(cfg.agentId, text, init?.signal ?? undefined);
        } else {
          res = await globalThis.fetch(input, init);
        }
      } catch (e) {
        if (e instanceof ApiError) throw e;
        if (e instanceof DOMException && e.name === "AbortError") throw e;
        throw new ApiError(0, "network", "Could not reach the daemon.");
      }
      if (!res.ok) throw await apiErrorFromResponse(res);
      return res;
    }) as typeof fetch,
  });
}
