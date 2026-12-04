import assert from "node:assert/strict";
import { test } from "node:test";
import {
  claudeAdapter,
  codexAdapter,
  genericAdapter,
  getCliAdapter,
  listCliAdapters,
  registerCliAdapter,
  unregisterCliAdapter,
} from "./cliAdapters/index.ts";

test("getCliAdapter resolves built-in claude, codex and generic fallback adapters", () => {
  assert.equal(getCliAdapter("claude"), claudeAdapter);
  assert.equal(getCliAdapter(" CLAUDE "), claudeAdapter);
  assert.equal(getCliAdapter("claude-code"), claudeAdapter);
  assert.equal(getCliAdapter("codex"), codexAdapter);
  assert.equal(getCliAdapter("codex.cmd"), codexAdapter);
  assert.equal(getCliAdapter("C:\\bin\\codex.exe"), codexAdapter);
  assert.equal(getCliAdapter("wsl codex"), codexAdapter);
  assert.equal(getCliAdapter("terminal"), genericAdapter);
  assert.equal(getCliAdapter(undefined), genericAdapter);
  assert.equal(getCliAdapter(null), genericAdapter);

  assert.equal(claudeAdapter.interruptBytes, "\x1b");
  assert.equal(claudeAdapter.skillInvocationPrefix, "/");
  assert.equal(claudeAdapter.iconKey, "claude-code");
  assert.equal(claudeAdapter.modelSwitchSetsEffort, false);
  assert.equal(codexAdapter.interruptBytes, "\x1b");
  assert.equal(codexAdapter.skillInvocationPrefix, "$");
  assert.equal(codexAdapter.iconKey, "codex");
  assert.equal(codexAdapter.modelSwitchSetsEffort, true);
  assert.equal(genericAdapter.interruptBytes, "\x03");
  assert.equal(genericAdapter.supportsConversation, false);
  assert.equal(genericAdapter.supportsModelSwitch, false);
  assert.equal(genericAdapter.modelSwitchSetsEffort, false);
});

test("adapters match CLI interrupt markers and parse runtime model/effort metadata", () => {
  assert.equal(claudeAdapter.isInterruptMessage({ role: "user", text: "[Request interrupted by user]" }), true);
  assert.equal(claudeAdapter.isInterruptMessage({ role: "user", text: "[Request interrupted by user for tool use]" }), true);
  assert.equal(claudeAdapter.isInterruptMessage({ role: "assistant", text: "[Request interrupted by user]" }), false);
  assert.equal(claudeAdapter.isInterruptMessage({ role: "user", text: "please continue" }), false);

  assert.equal(codexAdapter.isInterruptMessage({ role: "user", text: "<turn_aborted>\nreason\n</turn_aborted>" }), true);
  assert.equal(codexAdapter.isInterruptMessage({ role: "user", text: "[Request interrupted by user]" }), true);
  assert.equal(codexAdapter.isInterruptMessage({ role: "user", text: "normal prompt" }), false);
  assert.equal(genericAdapter.isInterruptMessage({ role: "user", text: "[Request interrupted by user]" }), false);

  assert.deepEqual(codexAdapter.parseRuntimeModel("gpt-5.4(high)"), { model: "gpt-5.4", effort: "high" });
  assert.deepEqual(claudeAdapter.parseRuntimeModel("claude-sonnet-4-5(MEDIUM)"), {
    model: "claude-sonnet-4-5",
    effort: "medium",
  });
  assert.deepEqual(claudeAdapter.parseRuntimeModel("claude-opus-4-1"), { model: "claude-opus-4-1" });
  assert.equal(claudeAdapter.parseRuntimeModel("  "), null);
});

test("adapters build validated switch commands and reject injection characters", () => {
  assert.equal(claudeAdapter.buildModelSwitchCommand("claude-opus-4-1"), "/model claude-opus-4-1");
  assert.equal(claudeAdapter.buildEffortSwitchCommand("high"), "/effort high");
  assert.equal(claudeAdapter.buildModelSwitchCommand("bad\n/quit"), null);
  assert.equal(claudeAdapter.buildEffortSwitchCommand("high; rm"), null);

  assert.equal(codexAdapter.buildModelSwitchCommand("gpt-5.4", "xhigh"), "/model gpt-5.4 xhigh");
  assert.equal(codexAdapter.buildModelSwitchCommand("gpt-5.4"), "/model gpt-5.4");
  assert.equal(codexAdapter.buildEffortSwitchCommand("high", "gpt-5.4"), "/model gpt-5.4 high");
  assert.equal(codexAdapter.buildEffortSwitchCommand("high", ""), null);
  assert.equal(codexAdapter.buildModelSwitchCommand("gpt-5\r\nwho"), null);

  assert.equal(genericAdapter.buildModelSwitchCommand("anything"), null);
  assert.equal(genericAdapter.buildEffortSwitchCommand("high", "anything"), null);
});

test("registerCliAdapter allows plugging in new CLI adapters cleanly", () => {
  registerCliAdapter({
    ...genericAdapter,
    id: "gemini",
    displayName: "Gemini CLI",
    shortLabel: "Gemini",
    supportsConversation: true,
    supportsSkills: true,
    supportsModelSwitch: true,
    buildModelSwitchCommand: (id) => `/model ${id}`,
  });
  try {
    const resolved = getCliAdapter("gemini");
    assert.equal(resolved.displayName, "Gemini CLI");
    assert.equal(resolved.shortLabel, "Gemini");
    assert.ok(listCliAdapters().some((item) => item.id === "gemini"));
  } finally {
    unregisterCliAdapter("gemini");
  }
  assert.equal(getCliAdapter("gemini"), genericAdapter);
});
