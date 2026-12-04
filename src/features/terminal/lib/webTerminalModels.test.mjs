import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";
import ts from "typescript";

const transpile = (file) => ts.transpileModule(readFileSync(new URL(file, import.meta.url), "utf8"), {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
}).outputText;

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

test("getProviderSwitchAppType recognizes Codex executable/wrapper variants without false positives", () => {
  const { getProviderSwitchAppType, isExactCodexProject } = providerSwitching;
  for (const cliTool of [
    "codex",
    "CODEX",
    "codex.cmd",
    "codex.exe",
    "C:\\Users\\me\\AppData\\Roaming\\npm\\codex.cmd",
    "\"C:\\Tools\\codex.exe\" --no-alt-screen",
    "wsl codex",
    "codex --profile work",
    "/usr/local/bin/codex",
  ]) {
    assert.equal(getProviderSwitchAppType({ cli_tool: cliTool }), "codex", cliTool);
  }
  assert.equal(isExactCodexProject({ cli_tool: "codex" }), true);
  assert.equal(isExactCodexProject({ cli_tool: "codex.cmd" }), false);

  assert.equal(getProviderSwitchAppType({ cli_tool: "claude" }), "claude");
  assert.equal(getProviderSwitchAppType({ cli_tool: "claude-code" }), "claude");
  assert.equal(getProviderSwitchAppType({ cli_tool: "my-codex-wrapper" }), null);
  assert.equal(getProviderSwitchAppType({ cli_tool: "none" }), null);
  assert.equal(getProviderSwitchAppType({ cli_tool: "" }), null);
});

test("executeTerminalModels forwards providerSnapshot overrides, preserves empty efforts [], and propagates defaultEffort", async () => {
  const requests = [];
  let response = {
    available: true,
    source: "claude",
    currentModel: "deepseek-chat",
    currentEffort: "high",
    defaultEfforts: ["low", "medium", "high"],
    models: [
      { id: "deepseek-chat", label: "DeepSeek Chat", efforts: ["low", "medium", "high"], defaultEffort: "medium" },
      { id: "claude-haiku-4-5", label: "Haiku 4.5", efforts: [] },
    ],
  };

  const modelsMod = {};
  vm.runInNewContext(transpile("./webTerminalModels.ts"), {
    exports: modelsMod,
    require: (id) => {
      if (id === "@tauri-apps/api/core") {
        return {
          invoke: async (cmd, { request }) => {
            assert.equal(cmd, "agent_model_catalog_read");
            requests.push(request);
            return response;
          },
        };
      }
      if (id.endsWith("agentCapabilities")) return agentCapabilities;
      if (id.endsWith("providerSwitching")) return providerSwitching;
      return {};
    },
  });

  const claudeContext = {
    project: { id: "p1", path: "F:\\repo", cli_tool: "claude", cli_args: "--model sonnet", environment_type: "local" },
    rootPath: "F:\\repo",
    session: {
      id: "pty-1",
      cliSessionId: "cli-1",
      cliTool: "claude",
      environmentType: "local",
      providerSnapshot: {
        appType: "claude",
        providerId: "deepseek",
        providerName: "DeepSeek",
        source: "cli-manager",
        snapshotId: "snap-1",
        claudeSettingsPath: "C:\\temp\\deepseek-settings.json",
        generatedHome: null,
        grokModel: null,
        codexProfileName: null,
        configOverrides: [],
      },
    },
  };

  const claudeCatalog = await modelsMod.executeTerminalModels(async () => claudeContext);
  assert.equal(requests.at(-1).claudeSettingsPath, "C:\\temp\\deepseek-settings.json");
  assert.equal(requests.at(-1).codexProfileName, null);
  assert.deepEqual([...requests.at(-1).codexConfigOverrides], []);
  assert.equal(claudeCatalog.available, true);
  assert.equal(claudeCatalog.models[0].defaultEffort, "medium");
  assert.equal(Array.isArray(claudeCatalog.models[1].efforts), true, "explicit empty efforts [] must be preserved");
  assert.deepEqual([...claudeCatalog.models[1].efforts], [], "explicit empty efforts [] must stay empty");

  // Codex profile + overrides + codex.cmd project cli_tool.
  response = {
    available: true,
    source: "codex",
    currentModel: "gpt-5.4",
    defaultEfforts: ["low", "medium", "high", "xhigh"],
    models: [
      { id: "gpt-5.4", label: "GPT-5.4", efforts: ["low", "medium", "high", "xhigh"], defaultEffort: "medium" },
    ],
  };
  const codexContext = {
    project: { id: "p2", path: "F:\\repo", cli_tool: "codex.cmd", cli_args: "", environment_type: "local" },
    rootPath: "F:\\repo",
    session: {
      id: "pty-2",
      cliSessionId: "cli-2",
      environmentType: "local",
      providerSnapshot: {
        appType: "codex",
        providerId: "p-codex",
        providerName: "Custom Codex",
        source: "cli-manager",
        snapshotId: "snap-2",
        claudeSettingsPath: null,
        generatedHome: null,
        grokModel: null,
        codexProfileName: "work-profile",
        configOverrides: ["model=\"gpt-5.4\""],
      },
    },
  };
  const codexCatalog = await modelsMod.executeTerminalModels(async () => codexContext);
  assert.equal(requests.at(-1).agent, "codex");
  assert.equal(requests.at(-1).codexProfileName, "work-profile");
  assert.deepEqual([...requests.at(-1).codexConfigOverrides], ["model=\"gpt-5.4\""]);
  assert.equal(codexCatalog.models[0].defaultEffort, "medium");

  // Raw session.cliTool variants (codex.cmd, wsl codex, >64-byte full path) normalize to canonical "codex".
  const longCodexPath = "C:\\Users\\Administrator\\AppData\\Roaming\\npm\\node_modules\\@openai\\codex\\bin\\codex.cmd";
  assert.ok(longCodexPath.length > 64);
  for (const rawTool of ["codex.cmd", "wsl codex", longCodexPath]) {
    const rawContext = {
      ...codexContext,
      project: { ...codexContext.project, cli_tool: rawTool },
      session: { ...codexContext.session, cliTool: rawTool },
    };
    const res = await modelsMod.executeTerminalModels(async () => rawContext);
    assert.equal(res.available, true, rawTool);
    assert.equal(requests.at(-1).agent, "codex", rawTool);
  }

  // Explicit unsupported session.cliTool ("shell") must not fall back to project.cli_tool.
  const shellRes = await modelsMod.executeTerminalModels(async () => ({
    ...codexContext,
    session: { ...codexContext.session, cliTool: "shell" },
  }));
  assert.equal(shellRes.available, false);
  assert.equal(shellRes.reason, "unsupported");

  // Changing codexConfigOverrides during async catalog read invalidates stale result.
  let reads = 0;
  await assert.rejects(
    () => modelsMod.executeTerminalModels(async () => {
      reads += 1;
      return {
        ...codexContext,
        session: {
          ...codexContext.session,
          providerSnapshot: {
            ...codexContext.session.providerSnapshot,
            configOverrides: reads === 1 ? ["model=\"gpt-5.4\""] : ["model=\"gpt-5.3-codex\""],
          },
        },
      };
    }),
    /model_context_changed/,
  );

  // webTerminalSkills also normalizes raw session.cliTool variants to canonical "codex".
  const skillRequests = [];
  const skillsMod = {};
  vm.runInNewContext(transpile("./webTerminalSkills.ts"), {
    exports: skillsMod,
    require: (id) => {
      if (id === "@tauri-apps/api/core") {
        return {
          invoke: async (cmd, { request }) => {
            assert.equal(cmd, "agent_capabilities_inspect");
            skillRequests.push(request);
            return {
              terminalSessionId: request.terminalSessionId,
              cliSessionId: request.cliSessionId,
              agent: request.agent,
              environment: request.environment,
              bridgeStatus: "ready",
              skills: [],
            };
          },
        };
      }
      if (id.endsWith("agentCapabilities")) return agentCapabilities;
      if (id.endsWith("providerSwitching")) return providerSwitching;
      return {};
    },
  });
  for (const rawTool of ["codex.cmd", "wsl codex", longCodexPath]) {
    const skillRes = await skillsMod.executeTerminalSkills(async () => ({
      ...codexContext,
      project: { ...codexContext.project, cli_tool: rawTool },
      session: { ...codexContext.session, cliTool: rawTool },
    }));
    assert.equal(skillRes.available, true, rawTool);
    assert.equal(skillRequests.at(-1).agent, "codex", rawTool);
  }
});
