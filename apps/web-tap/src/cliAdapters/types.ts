import type { CliToolIconKey } from "../../../../src/shared/lib/cliTools.ts";
import type { TranscriptMessage } from "../protocol.ts";

export type RuntimeModelInfo = {
  model: string;
  effort?: string;
};

export type CliAdapter = {
  readonly id: string;
  readonly displayName: string;
  readonly shortLabel: string | null;
  readonly iconKey: CliToolIconKey | null;
  readonly supportsConversation: boolean;
  readonly supportsSkills: boolean;
  readonly supportsModelSwitch: boolean;
  readonly supportsEffortSwitch: boolean;
  readonly modelSwitchSetsEffort: boolean;
  readonly interruptBytes: string;
  readonly skillInvocationPrefix: "/" | "$";
  readonly defaultEfforts: readonly string[];
  isInterruptMessage: (message: Pick<TranscriptMessage, "role" | "text">) => boolean;
  parseRuntimeModel: (raw: string | null | undefined) => RuntimeModelInfo | null;
  buildModelSwitchCommand: (modelId: string, currentEffort?: string) => string | null;
  buildEffortSwitchCommand: (effort: string, currentModel?: string) => string | null;
};

const SAFE_MODEL_ID = /^[^\s\x00-\x1f\x7f]+$/;
const SAFE_EFFORT = /^[a-z0-9_-]+$/i;

export function sanitizeModelId(value: string | null | undefined): string | null {
  const trimmed = (value ?? "").trim();
  return trimmed && SAFE_MODEL_ID.test(trimmed) ? trimmed : null;
}

export function sanitizeEffort(value: string | null | undefined): string | null {
  const trimmed = (value ?? "").trim().toLowerCase();
  return trimmed && SAFE_EFFORT.test(trimmed) ? trimmed : null;
}

export function parseParenthesizedRuntimeModel(raw: string | null | undefined): RuntimeModelInfo | null {
  const trimmed = (raw ?? "").trim();
  if (!trimmed) return null;
  const match = /^([^\s()]+)\(([^()\s]+)\)$/.exec(trimmed);
  if (match) {
    return { model: match[1]!, effort: match[2]!.toLowerCase() };
  }
  return { model: trimmed };
}
