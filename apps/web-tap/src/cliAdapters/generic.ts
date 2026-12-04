import { parseParenthesizedRuntimeModel, type CliAdapter } from "./types.ts";

export const genericAdapter: CliAdapter = {
  id: "cli",
  displayName: "CLI",
  shortLabel: null,
  iconKey: null,
  supportsConversation: false,
  supportsSkills: false,
  supportsModelSwitch: false,
  supportsEffortSwitch: false,
  modelSwitchSetsEffort: false,
  interruptBytes: "\x03",
  skillInvocationPrefix: "/",
  defaultEfforts: [],
  isInterruptMessage: () => false,
  parseRuntimeModel: parseParenthesizedRuntimeModel,
  buildModelSwitchCommand: () => null,
  buildEffortSwitchCommand: () => null,
};
