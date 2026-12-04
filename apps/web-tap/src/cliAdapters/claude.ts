import {
  parseParenthesizedRuntimeModel,
  sanitizeEffort,
  sanitizeModelId,
  type CliAdapter,
} from "./types.ts";

const CLAUDE_INTERRUPT_PATTERN = /^\[Request interrupted by user(?:\s+for\s+tool\s+use)?\]\.?$/i;

export const claudeAdapter: CliAdapter = {
  id: "claude",
  displayName: "Claude Code",
  shortLabel: "Claude",
  iconKey: "claude-code",
  supportsConversation: true,
  supportsSkills: true,
  supportsModelSwitch: true,
  supportsEffortSwitch: true,
  modelSwitchSetsEffort: false,
  interruptBytes: "\x1b",
  skillInvocationPrefix: "/",
  defaultEfforts: ["low", "medium", "high", "xhigh", "max"],
  isInterruptMessage: (message) =>
    message.role === "user" && CLAUDE_INTERRUPT_PATTERN.test(message.text.trim()),
  parseRuntimeModel: parseParenthesizedRuntimeModel,
  buildModelSwitchCommand: (modelId) => {
    const id = sanitizeModelId(modelId);
    return id ? `/model ${id}` : null;
  },
  buildEffortSwitchCommand: (effort) => {
    const level = sanitizeEffort(effort);
    return level ? `/effort ${level}` : null;
  },
};
