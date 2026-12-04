import assert from "node:assert/strict";
import { test } from "node:test";
import { agentKey, agentName, clock, duration, formatFileSize, modelName, readerLines, splitPath } from "./format.ts";
import { groupTurns, stableTurns } from "./turns.ts";

test("model IDs read like the CLIs show them", () => {
  assert.equal(modelName("claude-opus-4-1"), "Opus 4.1");
  assert.equal(modelName("claude-sonnet-4-5-20250929"), "Sonnet 4.5");
  assert.equal(modelName("claude-3-5-haiku-20241022"), "Haiku 3.5");
  assert.equal(modelName("gpt-5-codex"), "GPT-5 Codex");
  assert.equal(modelName("custom-model"), "custom-model");
  assert.equal(modelName(undefined), "");
});

test("footer times are 24-hour and dated when not today", () => {
  const now = new Date(2026, 9, 16, 22, 0);
  assert.equal(clock(new Date(2026, 9, 16, 9, 5).toISOString(), now), "09:05");
  assert.equal(clock(new Date(2026, 9, 15, 23, 40).toISOString(), now), "10/15 23:40");
  assert.equal(clock("not a date", now), "");
  assert.equal(duration(41_000), "41s");
  assert.equal(duration(137_000), "2m 17s");
  assert.deepEqual(splitPath("apps/web-tap/src/App.tsx"), { dir: "apps/web-tap/src", name: "App.tsx" });
});

test("reading view clips drawn rules and trims padded box borders", () => {
  const [top, body, plain] = readerLines(["╭──────────╮", "│ Welcome to Claude Code!        │", "plain text"]);
  assert.deepEqual(top, { text: "╭──────────╮", rule: true });
  assert.deepEqual(body, { text: "│ Welcome to Claude Code!", rule: false });
  assert.deepEqual(plain, { text: "plain text", rule: false });
});

test("interim replies fold under the final answer of each turn", () => {
  const turns = groupTurns([
    { id: "a:0", role: "user", text: "fix it", at: "2026-10-16T10:00:00Z" },
    { id: "a:1", role: "assistant", text: "looking", at: "2026-10-16T10:00:10Z" },
    { id: "a:2", role: "assistant", text: "done", at: "2026-10-16T10:02:17Z", model: "claude-opus-4-1" },
    { id: "a:3", role: "user", text: "thanks" },
  ]);
  assert.equal(turns.length, 2);
  assert.deepEqual(turns[0].steps.map((message) => message.id), ["a:1"]);
  assert.equal(turns[0].answer.id, "a:2");
  assert.equal(turns[0].elapsed, 137_000);
  assert.equal(turns[1].answer, undefined);
});

test("agent labels delegate to cliAdapters and formatFileSize formats B/KB/MB cleanly", () => {
  assert.equal(agentName("claude"), "Claude Code");
  assert.equal(agentName("codex"), "Codex");
  assert.equal(agentName("unknown"), "CLI");
  assert.equal(agentKey("claude"), "claude");
  assert.equal(agentKey("codex"), "codex");
  assert.equal(agentKey("unknown"), "cli");

  assert.equal(formatFileSize(0), "0 B");
  assert.equal(formatFileSize(512), "512 B");
  assert.equal(formatFileSize(1024), "1 KB");
  assert.equal(formatFileSize(12_698), "12.4 KB");
  assert.equal(formatFileSize(1024 * 1024 * 3.5), "3.5 MB");
});

test("interrupt markers attach to current or leading turn without creating user prompt bubbles", () => {
  const claudeMessages = [
    { id: "c:0", role: "user", text: "refactor router" },
    { id: "c:1", role: "assistant", text: "", parts: [{ id: "p1", kind: "tool_call", text: "pwd", toolName: "Bash" }] },
    { id: "c:2", role: "user", text: "[Request interrupted by user for tool use]" },
    { id: "c:3", role: "user", text: "continue please" },
  ];
  const claudeTurns = groupTurns(claudeMessages, { source: "claude" });
  assert.equal(claudeTurns.length, 2);
  assert.equal(claudeTurns[0].prompt.text, "refactor router");
  assert.equal(claudeTurns[0].steps.length, 1);
  assert.equal(claudeTurns[0].interrupted, true);
  assert.equal(claudeTurns[0].interruptMessage.id, "c:2");
  assert.equal(claudeTurns[0].answer, undefined);
  assert.equal(claudeTurns[1].prompt.text, "continue please");

  // stableTurns keeps interrupt messages in the same segment and caches by turn key & source.
  const stableFirst = stableTurns(claudeMessages.slice(0, 2), [], { source: "claude" });
  const stableWithInterrupt = stableTurns(claudeMessages.slice(0, 3), stableFirst, { source: "claude" });
  assert.equal(stableWithInterrupt.length, 1);
  assert.equal(stableWithInterrupt[0].interrupted, true);
  assert.equal(stableTurns(claudeMessages.slice(0, 3), stableWithInterrupt, { source: "claude" }), stableWithInterrupt);

  // Leading Codex <turn_aborted> never renders a fake user bubble.
  const orphan = groupTurns([
    { id: "x:0", role: "user", text: "<turn_aborted>\nuser cancelled\n</turn_aborted>" },
    { id: "x:1", role: "user", text: "next prompt" },
  ], { source: "codex" });
  assert.equal(orphan.length, 2);
  assert.equal(orphan[0].prompt, undefined);
  assert.equal(orphan[0].interrupted, true);
  assert.equal(orphan[1].prompt.text, "next prompt");
});
