import { useChat } from "@ai-sdk/react";
import type { UIMessage } from "ai";
import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type MouseEvent, type UIEvent } from "react";
import { ApiError, decodeTabEvent, getAgent, getMessages, type AgentInfo, type AgentState } from "./api";
import { maxSeq, mergeMessages } from "./history";
import type { HostConfig } from "./host";
import { Markdown } from "./Markdown";
import { makeTransport } from "./transport";
import { parseExternalUrl } from "./url";

declare global {
  interface Window {
    __smithagentsOpenExternal?: (href: string) => void;
    __smithagentsOnEvent?: (event: unknown) => void;
  }
}

const LOST = "Lost the connection to the daemon.";

function errorText(error: Error): string {
  if (error instanceof ApiError) {
    if (error.code === "network") return LOST;
    return error.code === "turn_in_progress" ? "This agent is still working on the last message" : error.message;
  }
  if (error instanceof TypeError) return LOST;
  return error.message || "Something went wrong.";
}

function textOf(m: UIMessage): string {
  return m.parts.flatMap((p) => (p.type === "text" ? [p.text] : [])).join("");
}

const POLL_MS = 2000;
const isWorking = (state: AgentState) => state === "working" || state === "quiet";
const isTerminal = (state: AgentState) => state === "stopped" || state === "dead";

function stateStatusNote(state: AgentState, recovering: boolean): string | null {
  if (isWorking(state) || recovering) {
    return "This agent is still working. The reply will appear here when it finishes.";
  }
  switch (state) {
    case "waiting":
      return "This agent is waiting for input.";
    case "blocked":
      return "This agent is blocked.";
    case "done":
      return "This agent finished its run.";
    case "stopped":
      return "This agent has stopped.";
    case "dead":
      return "This agent is closed.";
    case "idle":
      return null;
  }
}

export function Chat({
  cfg,
  agent,
  initialMessages,
  initialLastSeq = 0,
}: {
  cfg: HostConfig;
  agent: AgentInfo;
  initialMessages: UIMessage[];
  initialLastSeq?: number;
}) {
  const transport = useMemo(() => makeTransport(cfg), [cfg]);
  const [draft, setDraft] = useState("");
  const lastSent = useRef("");
  const pollNow = useRef(false);
  const pendingText = useRef("");
  const lastSeqRef = useRef(initialLastSeq);
  const [agentState, setAgentState] = useState<AgentState>(agent.state);
  useEffect(() => {
    setAgentState(agent.state);
  }, [agent.state]);
  const [recovering, setRecovering] = useState(false);
  const [pollError, setPollError] = useState<string | null>(null);

  const { messages, sendMessage, setMessages, status, error, clearError } = useChat({
    transport,
    messages: initialMessages,
    onError: (e) => {
      if (e instanceof ApiError && e.status > 0) {
        // The daemon answered with a rejection before any stream: it did not accept the message.
        setMessages((ms) => (ms[ms.length - 1]?.role === "user" ? ms.slice(0, -1) : ms));
        setDraft(lastSent.current);
        // Another client's turn is running: follow it with resync / host events.
        if (e.code !== "turn_in_progress") return;
      }
      // Stream error, dropped connection or a running turn: resync with the daemon.
      pollNow.current = true;
      setRecovering(true);
    },
  });
  const errorRef = useRef(error);
  errorRef.current = error;
  const agentWorking = isWorking(agentState) || recovering;
  const busy = status === "submitted" || status === "streaming" || agentWorking || isTerminal(agentState) || pollError !== null;

  const reconcileHistory = useCallback(async () => {
    const delta = await getMessages(cfg, lastSeqRef.current);
    const nextMax = maxSeq(delta);
    if (nextMax > lastSeqRef.current) lastSeqRef.current = nextMax;
    const pending = pendingText.current;
    pendingText.current = "";
    const pendingConfirmed =
      pending !== "" && delta.some((m) => m.role === "user" && m.text.trim() === pending);
    setMessages((cur) => {
      const base =
        pending && !pendingConfirmed
          ? cur.filter((m) => !(m.role === "user" && textOf(m).trim() === pending))
          : cur;
      return mergeMessages(base, delta);
    });
    if (pending && !pendingConfirmed) {
      setDraft((d) => d || pending);
    }
    const err = errorRef.current;
    if (err instanceof ApiError && err.code === "turn_in_progress") clearError();
    setRecovering(false);
  }, [cfg, setMessages, clearError]);

  useEffect(() => {
    let live = true;
    const handler = (raw: unknown) => {
      if (!live) return;
      const ev = decodeTabEvent(raw);
      if (!ev) return;
      if (ev.type === "agent_closed") {
        if (ev.data.agent_id === cfg.agentId) {
          setAgentState("dead");
          setRecovering(false);
        }
        return;
      }
      if (ev.type === "message_appended") {
        const msg = ev.data;
        if (msg.agent_id !== cfg.agentId) return;
        if (msg.seq > lastSeqRef.current) lastSeqRef.current = msg.seq;
        if (msg.role !== "tool") {
          setMessages((cur) => mergeMessages(cur, [msg]));
        }
        if (msg.role === "user" && msg.text.trim() === pendingText.current) {
          pendingText.current = "";
        }
        return;
      }
      if (ev.type === "agent_updated") {
        const next = ev.data;
        if (next.id !== cfg.agentId) return;
        setAgentState(next.state);
        if (!isWorking(next.state)) {
          void reconcileHistory().catch((e) => {
            if (!live) return;
            if (e instanceof ApiError && (e.status === 401 || e.status === 404)) {
              setPollError(e.message);
            }
          });
        }
      }
    };
    window.__smithagentsOnEvent = handler;
    return () => {
      live = false;
      if (window.__smithagentsOnEvent === handler) {
        delete window.__smithagentsOnEvent;
      }
    };
  }, [cfg, setMessages, reconcileHistory]);

  useEffect(() => {
    if (!agentWorking || pollError !== null) return;
    if (cfg.pushEvents && !pollNow.current) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const tick = async () => {
      try {
        const a = await getAgent(cfg);
        if (!live) return;
        setAgentState(a.state);
        if (!isWorking(a.state)) {
          await reconcileHistory();
          return;
        }
        if (cfg.pushEvents) return;
      } catch (e) {
        if (!live) return;
        if (e instanceof ApiError && (e.status === 401 || e.status === 404)) {
          setPollError(e.message);
          setRecovering(false);
          return;
        }
        if (cfg.pushEvents) {
          setRecovering(false);
          return;
        }
        // transient in polling fallback mode: keep polling
      }
      timer = setTimeout(() => void tick(), POLL_MS);
    };
    const first = pollNow.current ? 0 : POLL_MS;
    pollNow.current = false;
    timer = setTimeout(() => void tick(), first);
    return () => {
      live = false;
      if (timer !== undefined) clearTimeout(timer);
    };
  }, [agentWorking, pollError, cfg, reconcileHistory]);

  const stick = useRef(true);
  const bottom = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (stick.current) bottom.current?.scrollIntoView?.({ block: "end" });
  }, [messages]);
  const onScroll = (e: UIEvent<HTMLDivElement>) => {
    const el = e.currentTarget;
    stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
  };

  const openExternal = (event: MouseEvent) => {
    const anchor = (event.target as Element).closest("a");
    if (!anchor) return;
    event.preventDefault();
    // auxclick also fires for the right button: only the middle button opens the link.
    if (event.type === "auxclick" && event.button !== 1) return;
    const safe = parseExternalUrl(anchor.getAttribute("href"));
    if (!safe) return;
    if (cfg.bridge?.openExternal) cfg.bridge.openExternal(safe);
    else if (window.__smithagentsOpenExternal) window.__smithagentsOpenExternal(safe);
    else window.open(safe, "_blank", "noopener,noreferrer");
  };

  const submit = () => {
    const text = draft.trim();
    if (!text || busy) return;
    lastSent.current = text;
    pendingText.current = text;
    setDraft("");
    clearError();
    stick.current = true;
    void sendMessage({ text });
  };
  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      submit();
    }
  };

  const statusNote = stateStatusNote(agentState, recovering);

  return (
    <div
      className="bg-center-pane text-center-pane-foreground border-agent flex h-screen flex-col border-l-4"
      style={{ "--agent-h": agent.color.h } as CSSProperties}
      onClick={openExternal}
      onAuxClick={openExternal}
    >
      <header className="border-border bg-card text-card-foreground border-b px-4 py-2 font-semibold">{agent.name}</header>
      <div className="flex-1 space-y-3 overflow-y-auto p-4" onScroll={onScroll}>
        {messages.filter((m) => m.role !== "assistant" || textOf(m) !== "").map((m) => (
          <div key={m.id} className={m.role === "user" ? "flex justify-end" : "flex justify-start"}>
            <div className={m.role === "user" ? "bg-muted max-w-[80%] rounded-lg px-3 py-2 whitespace-pre-wrap" : "max-w-[80%] px-1 py-2"}>
              {m.role === "user" ? textOf(m) : <Markdown text={textOf(m)} />}
            </div>
          </div>
        ))}
        <div ref={bottom} />
      </div>
      {statusNote !== null && pollError === null && (
        <div role="status" className="text-muted-foreground border-border border-t px-4 py-2 text-sm">
          {statusNote}
        </div>
      )}
      {pollError !== null && (
        <div role="alert" className="text-status-error border-border border-t px-4 py-2 text-sm">
          {pollError}
        </div>
      )}
      {error && (
        <div role="alert" className="text-status-error border-border border-t px-4 py-2 text-sm">
          {errorText(error)}
        </div>
      )}
      <div className="border-border border-t p-3">
        <textarea
          aria-label="Message"
          className="bg-card border-border focus-visible:ring-ring w-full resize-none rounded-md border p-2 outline-none focus-visible:ring-2 disabled:opacity-60"
          rows={2}
          value={draft}
          disabled={busy}
          placeholder="Message the agent (Enter to send, Shift+Enter for a new line)"
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={onKeyDown}
        />
      </div>
    </div>
  );
}
