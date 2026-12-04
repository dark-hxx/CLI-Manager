import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";
import ts from "typescript";
import { terminalTranscriptPage } from "./webTerminalTranscript.ts";

const transpile = (file) => ts.transpileModule(readFileSync(new URL(file, import.meta.url), "utf8"), {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
}).outputText;
const gitRead = {};
vm.runInNewContext(transpile("./webGitRead.ts"), { exports: gitRead, require: () => ({}) });
const wslPaths = {};
vm.runInNewContext(transpile("../../../shared/lib/wslPaths.ts"), { exports: wslPaths, require: () => ({}) });
const agentCapabilities = {};
vm.runInNewContext(transpile("../../agents/api/agentCapabilities.ts"), {
  exports: agentCapabilities,
  require: (id) => (id.endsWith("wslPaths") ? wslPaths : {}),
});
const providerSwitching = {};
vm.runInNewContext(transpile("../../providers/api/providerSwitching.ts"), {
  exports: providerSwitching,
  require: () => ({}),
});

function fixture(load) {
  const projects = { loaded: true, projects: [{ id: "p1", path: "C:/repo", cli_tool: "claude", environment_type: "local" }], worktrees: [] };
  const terminals = { sessions: [{ id: "pty-a", projectId: "p1", cliSessionId: "cli-a", cliTool: "claude", environmentType: "local" }] };
  const exports = {};
  vm.runInNewContext(transpile("./webManagement.ts"), { exports, TextEncoder, require: (id) => {
    if (id.endsWith("webGitRead")) return gitRead;
    if (id.endsWith("agentCapabilities")) return agentCapabilities;
    if (id.endsWith("providerSwitching")) return providerSwitching;
    if (id.endsWith("projectStore")) return { useProjectStore: { getState: () => projects } };
    if (id.endsWith("/state")) return { useTerminalStore: { getState: () => terminals } };
    if (id === "@tauri-apps/api/core") return { invoke: async (command, { request }) => {
      assert.equal(command, "history_read_live_transcript");
      const value = await load(request);
      return terminalTranscriptPage({ id: request.sessionId, cliSessionId: request.cliSessionId }, value, request.before, request.includeDetails);
    } };
    if (id.endsWith("historyPathArgs")) return { getHistoryPathArgs: async () => ({ claudeConfigDir: "fixture-home", codexConfigDir: "fixture-codex" }) };
    if (id.endsWith("terminalProject")) return { normalizeProjectPath: (value) => value };
    if (id.endsWith("webDevice")) return { webDeviceApi: { validateContext: async (root, cwd) => {
      if (root !== cwd) throw Error("canonical context mismatch");
    } } };
    if (id.endsWith("webTerminalTranscript")) return { terminalTranscriptPage };
    return {};
  } });
  const run = (extra = {}) => exports.executeWebManagementOperation({ kind: "terminal.transcript", payload: { projectId: "p1", sessionId: "pty-a", ...extra } });
  return { run, projects, terminals };
}
const detail = { session_id: "cli-a", source: "claude", cwd: "C:/repo", messages: [{ role: "assistant", parts: [{ kind: "text", content: "bound reply" }] }] };

test("native transcript resolves only the selected PTY and rejects a foreign project before history I/O", async () => {
  let reads = 0;
  const f = fixture(async () => { reads++; return detail; });
  assert.equal((await f.run()).messages[0].text, "bound reply");
  await assert.rejects(f.run({ projectId: "foreign" }), (error) => error.code === "project_not_found");
  await assert.rejects(f.run({ sessionId: "foreign" }), (error) => error.code === "history_context_not_found");
  assert.equal(reads, 1);
});
test("native read never falls back from an unbound terminal to a recent cwd conversation", async () => {
  const f = fixture(async () => { throw Error("unbound terminals must not query history"); });
  delete f.terminals.sessions[0].cliSessionId;
  assert.equal((await f.run()).reason, "unbound");
});
test("a project moving while history is loading invalidates its old transcript result", async () => {
  let release;
  const f = fixture(() => new Promise((resolve) => { release = resolve; }));
  const pending = f.run();
  while (!release) await new Promise((resolve) => setImmediate(resolve));
  f.projects.projects[0].path = "C:/another-repo";
  release(detail);
  assert.equal((await pending).available, false);
});
test("changing either CLI identity or source during history I/O withholds the previous transcript", async () => {
  for (const [field, value] of [["cliSessionId", "cli-other"], ["cliTool", "codex"]]) {
    let release;
    const f = fixture(() => new Promise((resolve) => { release = resolve; }));
    const pending = f.run();
    while (!release) await new Promise((resolve) => setImmediate(resolve));
    f.terminals.sessions[0][field] = value;
    release(detail);
    assert.equal((await pending).available, false, `changed ${field}`);
  }
});

test("detailed transcript request crosses the native operation boundary only when requested", async () => {
  for (const source of ["claude", "codex"]) {
    const f = fixture(async () => ({ ...detail, source, messages: [
      { role: "assistant", parts: [{ kind: "tool_call", tool_name: "Bash", call_id: "c1", content: "git status" }] },
      { role: "tool", parts: [{ kind: "tool_result", call_id: "c1", content: "clean" }] },
    ] }));
    f.terminals.sessions[0].cliTool = source;
    assert.equal((await f.run()).messages.length, 0);
    const page = await f.run({ includeDetails: true });
    assert.equal(page.messages.length, 2);
    assert.equal(page.messages[1].parts[0].kind, "tool_result");
    assert.equal((await f.run({ includeDetails: "yes" })).messages.length, 0, "only a boolean opt-in exports details");
  }
});

test("native transcript forwards session-scoped config root and WSL distro name", async () => {
  const requests = [];
  const f = fixture(async (request) => {
    requests.push(request);
    return detail;
  });

  // Session env CLAUDE_CONFIG_DIR overrides global claudeConfigDir.
  f.terminals.sessions[0].envVars = { CLAUDE_CONFIG_DIR: "D:/custom-claude" };
  await f.run();
  assert.equal(requests.at(-1).claudeConfigDir, "D:/custom-claude");
  assert.equal(requests.at(-1).codexConfigDir, "fixture-codex");
  assert.equal(requests.at(-1).wslDistroName, null);

  // Codex project cli_config_root + WSL distro are forwarded accurately.
  f.terminals.sessions[0].cliTool = "codex";
  f.terminals.sessions[0].envVars = {};
  f.terminals.sessions[0].environmentType = "wsl";
  f.terminals.sessions[0].wslDistroName = "Ubuntu-24.04";
  f.projects.projects[0].environment_type = "wsl";
  f.projects.projects[0].path = "\\\\wsl.localhost\\Ubuntu-24.04\\home\\me\\repo";
  f.projects.projects[0].cli_config_root = "/home/me/.codex-work";
  await f.run();
  assert.equal(requests.at(-1).codexConfigDir, "/home/me/.codex-work");
  assert.equal(requests.at(-1).claudeConfigDir, "fixture-home");
  assert.equal(requests.at(-1).wslDistroName, "Ubuntu-24.04");

  // Raw session.cliTool variants (codex.cmd, wsl codex, >64-byte full path) normalize to canonical "codex".
  const longCodexPath = "C:\\Users\\Administrator\\AppData\\Roaming\\npm\\node_modules\\@openai\\codex\\bin\\codex.cmd";
  assert.ok(longCodexPath.length > 64);
  for (const rawTool of ["codex.cmd", "wsl codex", longCodexPath]) {
    f.terminals.sessions[0].cliTool = rawTool;
    await f.run();
    assert.equal(requests.at(-1).source, "codex", rawTool);
  }
});

test("native transcript preserves >1 MiB untruncated assistant replies through webManagement result boundary", async () => {
  const longReply = `${"Markdown 段落内容 **重点。**继续 ".repeat(35_000)}`; // ~1.2 MiB
  const f = fixture(async () => ({
    ...detail,
    messages: [
      { role: "user", parts: [{ kind: "text", content: "Long question" }] },
      { role: "assistant", parts: [{ kind: "text", content: longReply }] },
    ],
  }));
  const page = await f.run({ includeDetails: true });
  assert.equal(page.messages.length, 1);
  assert.equal(page.messages[0].truncated, false);
  assert.equal(page.messages[0].text, longReply);
  assert.equal(page.messages[0].parts[0].text, "");
});
