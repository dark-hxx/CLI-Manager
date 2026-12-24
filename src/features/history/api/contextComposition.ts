import { invoke } from "@tauri-apps/api/core";
import type { HistorySource } from "../../../shared/types/index";
import { getHistoryPathArgs } from "./historyPathArgs";

export const CONTEXT_COMPOSITION_KINDS = [
  "system", "tools", "mcp", "skills", "memory", "files", "toolResults", "conversation", "inferred",
] as const;
export type ContextCompositionKind = (typeof CONTEXT_COMPOSITION_KINDS)[number];

const ITEM_KEYS = [
  "systemPrompt", "agents", "environment", "hookContext", "skillListing", "otherFiles", "otherTools",
  "user", "assistant", "thinking", "toolCalls", "summary", "images", "inferred", "rest",
] as const;
export type ContextCompositionItemKey = (typeof ITEM_KEYS)[number];

// 与后端 new_log 及 OpenCode 分支保持一致，由 scripts/contextComposition.test.mjs 校验。
const SUPPORTED_SOURCES: readonly HistorySource[] = ["claude", "codex", "pi", "grok", "antigravity", "opencode"];

export function supportsContextComposition(source: HistorySource): boolean {
  return SUPPORTED_SOURCES.includes(source);
}

export interface ContextCompositionItem {
  /** 有 key 时 label 为空，由界面翻译；否则 label 是路径、服务器名或工具名。 */
  key: ContextCompositionItemKey | null;
  label: string;
  count: number;
  tokens: number;
}

export interface ContextCompositionSegment {
  kind: ContextCompositionKind;
  tokens: number;
  items: ContextCompositionItem[];
}

export interface ContextComposition {
  status: "ready" | "noRequest" | "unsupported";
  coverage: "full" | "partial";
  totalTokens: number;
  segments: ContextCompositionSegment[];
}

export interface ContextCompositionRef {
  filePath: string;
  source: HistorySource;
  projectKey: string;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function toCount(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) ? Math.max(0, value) : 0;
}

function normalizeItem(value: unknown): ContextCompositionItem[] {
  if (!isRecord(value)) return [];
  const key = ITEM_KEYS.find((candidate) => candidate === value.key) ?? null;
  const label = typeof value.label === "string" ? value.label : "";
  if (!key && !label) return [];
  return [{ key, label, count: toCount(value.count), tokens: toCount(value.tokens) }];
}

// 未知分类会被丢弃，因此总量取各分段之和，保证占比始终合计 100%。
export function normalizeContextComposition(value: unknown): ContextComposition {
  const raw = isRecord(value) ? value : {};
  const entries: unknown[] = Array.isArray(raw.segments) ? raw.segments : [];
  const segments = entries.flatMap((entry): ContextCompositionSegment[] => {
    if (!isRecord(entry)) return [];
    const kind = CONTEXT_COMPOSITION_KINDS.find((candidate) => candidate === entry.kind);
    const tokens = toCount(entry.tokens);
    if (!kind || tokens === 0) return [];
    return [{ kind, tokens, items: Array.isArray(entry.items) ? entry.items.flatMap(normalizeItem) : [] }];
  });
  const ready = raw.status === "ready" && segments.length > 0;
  return {
    status: raw.status === "unsupported" ? "unsupported" : ready ? "ready" : "noRequest",
    coverage: raw.coverage === "full" ? "full" : "partial",
    totalTokens: segments.reduce((sum, segment) => sum + segment.tokens, 0),
    segments,
  };
}

export async function fetchContextComposition(ref: ContextCompositionRef): Promise<ContextComposition> {
  const pathArgs = await getHistoryPathArgs();
  return normalizeContextComposition(await invoke<unknown>("history_get_context_composition", { ...pathArgs, ...ref }));
}
