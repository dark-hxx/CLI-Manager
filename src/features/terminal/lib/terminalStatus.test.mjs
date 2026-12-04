import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";
import ts from "typescript";

const compiled = ts.transpileModule(
  readFileSync(new URL("./terminalStatus.ts", import.meta.url), "utf8"),
  { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } },
).outputText;

const mod = {};
vm.runInNewContext(compiled, {
  exports: mod,
  module: { exports: mod },
  require: (id) => {
    if (id.includes("projectStore")) return { useProjectStore: { getState: () => ({ projects: [], worktrees: [] }) } };
    if (id.includes("i18n")) return { translateCurrent: (k) => k };
    if (id.includes("logger")) return { logInfo() {}, recordCrashActivity() {} };
    if (id.includes("terminalProject")) return { findProjectByPath: () => null, findWorktreeByPath: () => null };
    return {};
  },
});

test("resolveDaemonAttachTaskStatus returns none for alive daemon sessions without an explicit hook status", () => {
  const { resolveDaemonAttachTaskStatus } = mod;
  assert.equal(resolveDaemonAttachTaskStatus({ alive: true, taskStatus: null }), "none");
  assert.equal(resolveDaemonAttachTaskStatus({ alive: true, taskStatus: undefined }), "none");
  assert.equal(resolveDaemonAttachTaskStatus({ alive: false, taskStatus: null }), "done");
  assert.equal(resolveDaemonAttachTaskStatus({ alive: true, taskStatus: "running" }), "running");
  assert.equal(resolveDaemonAttachTaskStatus({ alive: true, taskStatus: "done" }), "done");
  assert.equal(resolveDaemonAttachTaskStatus({ alive: true, taskStatus: "attention" }), "attention");
  assert.equal(resolveDaemonAttachTaskStatus({ alive: true, taskStatus: "failed" }), "failed");
});
