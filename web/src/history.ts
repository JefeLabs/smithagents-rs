import type { UIMessage } from "ai";
import type { ChatMessage } from "./api";

function textOfUiMessage(m: UIMessage): string {
  return m.parts.flatMap((p) => (p.type === "text" ? [p.text] : [])).join("");
}

function toUiMessage(m: ChatMessage): UIMessage {
  return { id: m.id, role: m.role as "user" | "assistant", parts: [{ type: "text", text: m.text }] };
}

export function toUiMessages(messages: ChatMessage[]): UIMessage[] {
  return [...messages]
    .sort((a, b) => a.seq - b.seq)
    .flatMap((m): UIMessage[] => (m.role === "tool" ? [] : [toUiMessage(m)]));
}

export function maxSeq(messages: readonly ChatMessage[]): number {
  let max = 0;
  for (const m of messages) {
    if (m.seq > max) max = m.seq;
  }
  return max;
}

/**
 * Merges incoming daemon `ChatMessage` rows into the current `UIMessage[]` list:
 * - ignores `tool` rows,
 * - sorts incoming rows by `seq`,
 * - updates existing items by `id`,
 * - replaces an optimistic local user message matching an incoming `user` row's trimmed text,
 * - appends remaining unseen rows.
 */
export function mergeMessages(current: readonly UIMessage[], incoming: readonly ChatMessage[]): UIMessage[] {
  if (incoming.length === 0) return [...current];
  const sorted = [...incoming].sort((a, b) => a.seq - b.seq).filter((m) => m.role !== "tool");
  if (sorted.length === 0) return [...current];

  const next = current.map((m) => ({ ...m, parts: [...m.parts] }));
  const indexById = new Map<string, number>();
  next.forEach((m, idx) => indexById.set(m.id, idx));

  for (const raw of sorted) {
    const ui = toUiMessage(raw);
    const existingIdx = indexById.get(ui.id);
    if (existingIdx !== undefined) {
      next[existingIdx] = ui;
      continue;
    }
    if (ui.role === "user") {
      const incomingText = raw.text.trim();
      const optimisticIdx = next.findIndex(
        (m, idx) =>
          m.role === "user" &&
          !sorted.some((s) => s.id === m.id) &&
          textOfUiMessage(m).trim() === incomingText &&
          idx >= 0,
      );
      if (optimisticIdx >= 0) {
        indexById.delete(next[optimisticIdx]!.id);
        next[optimisticIdx] = ui;
        indexById.set(ui.id, optimisticIdx);
        continue;
      }
    }
    indexById.set(ui.id, next.length);
    next.push(ui);
  }
  return next;
}
