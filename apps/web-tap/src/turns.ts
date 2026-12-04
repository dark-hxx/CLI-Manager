import { getCliAdapter, listCliAdapters } from "./cliAdapters/index.ts";
import type { TranscriptMessage, TranscriptPart } from "./protocol";

export type Turn = {
  key: string;
  prompt?: TranscriptMessage;
  /** Interim text and canonical activity groups, in source order. */
  steps: TranscriptMessage[];
  answer?: TranscriptMessage;
  recaps?: TranscriptMessage[];
  /** Elapsed time from the prompt to the final answer, when both carry timestamps. */
  elapsed?: number;
  interrupted?: boolean;
  interruptMessage?: TranscriptMessage;
};

export type TurnOptions = {
  source?: string | null;
};

const time = (message?: TranscriptMessage) => {
  const value = message?.at ? Date.parse(message.at) : Number.NaN;
  return Number.isFinite(value) ? value : undefined;
};

function isInterruptUserMessage(message: TranscriptMessage, source?: string | null): boolean {
  if (message.role !== "user") return false;
  if (source !== undefined) return getCliAdapter(source).isInterruptMessage(message);
  return listCliAdapters().some((adapter) => adapter.isInterruptMessage(message));
}

const LOCAL_COMMAND_TAGS = new Set([
  "local-command-caveat",
  "command-name",
  "command-message",
  "command-args",
  "local-command-stdout",
  "local-command-stderr",
]);

function isLocalCommandXmlMessage(message: TranscriptMessage): boolean {
  if (message.role !== "user") return false;
  const trimmed = message.text.trim();
  if (!trimmed.startsWith("<")) return false;
  const openTag = /<([a-z-]+)(?:\s[^>]*)?>/iy;
  let pos = 0;
  let count = 0;
  while (pos < trimmed.length) {
    while (pos < trimmed.length && /\s/.test(trimmed[pos]!)) pos++;
    if (pos >= trimmed.length) break;
    openTag.lastIndex = pos;
    const match = openTag.exec(trimmed);
    if (!match) return false;
    const tag = match[1]!.toLowerCase();
    if (!LOCAL_COMMAND_TAGS.has(tag)) return false;
    const closePattern = new RegExp(`</${tag}\\s*>`, "i");
    const restStart = pos + match[0].length;
    const closeMatch = closePattern.exec(trimmed.slice(restStart));
    if (!closeMatch) return false;
    pos = restStart + closeMatch.index + closeMatch[0].length;
    count++;
  }
  return count > 0;
}

const stripXmlTags = (value: string) =>
  value.replace(/<\/?[a-zA-Z][\w:-]*(?:\s[^>]*)?>/g, "").replace(/\n{3,}/g, "\n\n").trim();

function extractXmlTag(body: string, tag: string): string {
  const match = new RegExp(`<${tag}(?:\\s[^>]*)?>([\\s\\S]*?)<\\/${tag}>`, "i").exec(body);
  return match ? match[1]!.trim() : "";
}

type ParsedTaskNotification = {
  toolUseId?: string;
  text: string;
};

function parseTaskNotification(message: TranscriptMessage): ParsedTaskNotification | undefined {
  if (message.role !== "user") return undefined;
  const trimmed = message.text.trim();
  const match = /^<task-notification\b[^>]*>([\s\S]*)<\/task-notification>$/i.exec(trimmed);
  if (!match) return undefined;
  const inner = match[1]!;
  if (/<\/task-notification>/i.test(inner)) return undefined;
  const toolUseId = stripXmlTags(extractXmlTag(inner, "tool-use-id")) || undefined;
  const summary = stripXmlTags(extractXmlTag(inner, "summary"));
  const status = stripXmlTags(extractXmlTag(inner, "status"));
  const result = stripXmlTags(extractXmlTag(inner, "result"));
  const header = summary && status && !summary.toLowerCase().includes(status.toLowerCase())
    ? `${summary} (${status})`
    : (summary || status);
  const text = [header, result].filter(Boolean).join("\n\n") || stripXmlTags(inner) || "Agent completed";
  return { toolUseId, text };
}

function isRecapMessage(message: TranscriptMessage): boolean {
  if (message.role !== "system" || !message.text.trim()) return false;
  return !message.parts || message.parts.length === 0 || message.parts.some((part) => part.kind === "recap");
}

const sources = new WeakMap<Turn, { messages: TranscriptMessage[]; source?: string | null }>();

/** Rebuild only changed turns; source identity is stable after page reconciliation. */
export function stableTurns(messages: TranscriptMessage[], previous: Turn[], options?: TurnOptions): Turn[] {
  const source = options?.source;
  const old = new Map(previous.map((turn) => [turn.key, turn]));
  const segments: TranscriptMessage[][] = [];
  for (const message of messages) {
    if (isLocalCommandXmlMessage(message)) continue;
    const startsTurn = message.role === "user" && Boolean(message.text.trim())
      && !isInterruptUserMessage(message, source) && !parseTaskNotification(message);
    if (!segments.length || startsTurn) segments.push([]);
    segments.at(-1)!.push(message);
  }
  const next = segments.map((segment) => {
    const cached = old.get(segment[0]!.id);
    const before = cached && sources.get(cached);
    if (
      before &&
      before.source === source &&
      before.messages.length === segment.length &&
      before.messages.every((message, index) => message === segment[index])
    ) return cached!;
    const turn = groupTurns(segment, options)[0]!;
    sources.set(turn, { messages: segment, source });
    return turn;
  });
  return next.length === previous.length && next.every((turn, index) => turn === previous[index]) ? previous : next;
}

/** Bounded response pages overlap; reuse identical rows instead of repainting old Markdown. */
export function mergeTranscript(old: TranscriptMessage[], page: { messages: TranscriptMessage[]; total: number }, reset: boolean): TranscriptMessage[] {
  const existing = new Map((reset ? [] : old).filter((m) => Number(m.id.slice(m.id.lastIndexOf(":") + 1)) < page.total).map((m) => [m.id, m]));
  for (const message of page.messages) {
    const cached = existing.get(message.id);
    if (!cached || JSON.stringify(cached) !== JSON.stringify(message)) existing.set(message.id, message);
  }
  const next = [...existing.values()].sort((a, b) => Number(a.id.slice(a.id.lastIndexOf(":") + 1)) - Number(b.id.slice(b.id.lastIndexOf(":") + 1)));
  return next.length === old.length && next.every((m, index) => m === old[index]) ? old : next;
}

/** Tool results never start a user turn; pair tools only by an explicit call ID. */
export function groupTurns(messages: TranscriptMessage[], options?: TurnOptions): Turn[] {
  const source = options?.source;
  const turns: Turn[] = [];
  let current: Turn | undefined;
  let replies: TranscriptMessage[] = [];
  let calls = new Map<string, TranscriptMessage>();
  const close = () => {
    if (!current) return;
    const last = replies.at(-1);
    current.answer = last?.role === "assistant" && last.text.trim() ? last : undefined;
    current.steps = current.answer ? replies.slice(0, -1) : replies;
    const start = time(current.prompt);
    const end = time(current.answer);
    if (start !== undefined && end !== undefined && end >= start && end - start < 86_400_000) current.elapsed = end - start;
    turns.push(current);
  };
  for (const message of messages) {
    if (isLocalCommandXmlMessage(message)) continue;
    if (isRecapMessage(message)) {
      if (!current) current = { key: message.id, steps: [] };
      (current.recaps ??= []).push(message);
      continue;
    }
    const notification = parseTaskNotification(message);
    if (notification) {
      if (!current) current = { key: message.id, steps: [] };
      const part: TranscriptPart = {
        id: `${message.id}:task-notification`,
        kind: "tool_result",
        text: notification.text,
        toolName: "Agent",
        ...(notification.toolUseId ? { callId: notification.toolUseId } : {}),
      };
      const paired = notification.toolUseId ? calls.get(notification.toolUseId) : undefined;
      if (paired) {
        paired.parts!.push(part);
      } else {
        const activity: TranscriptMessage = {
          ...message,
          id: notification.toolUseId ? `tool:${notification.toolUseId}` : `${message.id}:task-notification`,
          role: "tool",
          text: "",
          parts: [part],
          truncated: false,
          partsTruncated: undefined,
        };
        if (notification.toolUseId) calls.set(notification.toolUseId, activity);
        replies.push(activity);
      }
      continue;
    }
    const interrupt = isInterruptUserMessage(message, source);
    const prompt = !interrupt && message.role === "user" && Boolean(message.text.trim());
    if (prompt) {
      close();
      current = { key: message.id, prompt: message, steps: [] };
      replies = [];
      calls = new Map();
    }
    if (!current) current = { key: message.id, steps: [] };
    if (interrupt) {
      current.interrupted = true;
      current.interruptMessage = message;
      continue;
    }
    const parts = message.parts ?? [];
    let textIndex = -1;
    parts.forEach((part, index) => { if (part.kind === "text") textIndex = index; });
    const appendText = () => {
      if (!prompt && message.role === "assistant" && message.text.trim())
        replies.push({ ...message, parts: undefined, partsTruncated: undefined });
    };
    if (message.partsTruncated) replies.push({ ...message, id: `${message.id}:omitted`, role: "tool", text: "", parts: [] });
    for (let index = 0; index < parts.length; index++) {
      const part = parts[index]!;
      if (part.kind === "text") { if (index === textIndex) appendText(); continue; }
      if (part.kind !== "tool_call" && part.kind !== "tool_result" && part.kind !== "reasoning") continue;
      const key = part.kind !== "reasoning" ? part.callId : undefined;
      const paired = key ? calls.get(key) : undefined;
      if (paired) { paired.parts!.push(part); continue; }
      const activity: TranscriptMessage = { ...message, id: key ? `tool:${key}` : part.id,
        role: "tool", text: "", parts: [part], truncated: false, partsTruncated: undefined };
      if (key) calls.set(key, activity);
      replies.push(activity);
    }
    // Old hosts return no parts; a bounded detailed page may also omit text blocks.
    if (textIndex < 0) appendText();
  }
  close();
  return turns;
}
