import {
  parseParenthesizedRuntimeModel,
  sanitizeEffort,
  sanitizeModelId,
  type CliAdapter,
} from "./types.ts";

const CODEX_INTERRUPT_PATTERN =
  /^(?:<turn_aborted>[\s\S]*<\/turn_aborted>|\[Request interrupted by user(?:\s+for\s+tool\s+use)?\]\.?)$/i;

export const codexAdapter: CliAdapter = {
  id: "codex",
  displayName: "Codex",
  shortLabel: "Codex",
  iconKey: "codex",
  supportsConversation: true,
  supportsSkills: true,
  supportsModelSwitch: true,
  supportsEffortSwitch: true,
  modelSwitchSetsEffort: true,
  interruptBytes: "\x1b",
  skillInvocationPrefix: "$",
  defaultEfforts: ["low", "medium", "high", "xhigh"],
  isInterruptMessage: (message) =>
    message.role === "user" && CODEX_INTERRUPT_PATTERN.test(message.text.trim()),
  parseRuntimeModel: parseParenthesizedRuntimeModel,
  buildModelSwitchCommand: (modelId, currentEffort) => {
    const id = sanitizeModelId(modelId);
    if (!id) return null;
    const effort = sanitizeEffort(currentEffort);
    return effort ? `/model ${id} ${effort}` : `/model ${id}`;
  },
  buildEffortSwitchCommand: (effort, currentModel) => {
    const level = sanitizeEffort(effort);
    const model = sanitizeModelId(currentModel);
    return level && model ? `/model ${model} ${level}` : null;
  },
};
