import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import ts from "typescript";

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
const ast = (path) => ts.createSourceFile(path, read(path), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);

function findNode(node, predicate) {
  if (predicate(node)) return node;
  return ts.forEachChild(node, (child) => findNode(child, predicate));
}

function loadHookListener(settings) {
  const events = [];
  const sourceFile = ast("src/app/App.tsx");
  const listenerCall = findNode(
    sourceFile,
    (node) => ts.isCallExpression(node) && node.arguments[0]?.text === "claude-hook-notification",
  );
  assert.ok(listenerCall, "claude-hook-notification listener should exist in App.tsx");
  const listenerCode = listenerCall.arguments[1].getText(sourceFile);
  const compiled = ts.transpileModule(`exports.callback = ${listenerCode}`, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;

  const terminalState = {
    sessions: [{ id: "tab-1", title: "Managed Tab" }],
    handleCliHookEvent: (payload) => {
      events.push(`bind:${payload.tabId}:${payload.event}`);
      return payload.tabId === "tab-1" ? "tab-1" : null;
    },
    openSubagentTranscript: (payload) => {
      events.push(`subagent-open:${payload.tabId}:${payload.event}`);
      return Promise.resolve();
    },
    finishSubagentTranscript: (payload) => {
      events.push(`subagent-finish:${payload.tabId}:${payload.event}`);
    },
  };

  const exports = {};
  runInNewContext(compiled, {
    exports,
    useSettingsStore: { getState: () => settings },
    useTerminalStore: { getState: () => terminalState },
    useReplayStore: {
      getState: () => ({
        recordCliHookEvent: (payload) => {
          events.push(`replay:${payload.tabId}:${payload.event}`);
          return Promise.resolve();
        },
      }),
    },
    resolveCliHookStatus: () => ({ status: "done", goalStatus: null, suppressCompletionNotification: false }),
    claimCodexGoalNotification: () => true,
    sendTaskbarAttention: (payload) => {
      events.push(`taskbar:${payload.tabId}:${payload.event}`);
    },
    showClaudeHookToast: (payload, tabId) => {
      events.push(`toast:${tabId}:${payload.event}`);
    },
    sendSystemNotification: (payload, tabId) => {
      events.push(`system:${tabId}:${payload.event}`);
    },
    handleActivateHookNotificationTarget: () => {},
  });

  return {
    events,
    deliver: (payload) => exports.callback({ payload }),
  };
}

test("外部 Hook 默认关闭、严格布尔迁移、同步归属 preferences 且双语文案齐备", () => {
  const settingsSource = read("src/shared/preferences/settingsStore.ts");
  const syncSource = read("src/features/sync/lib/syncSettings.ts");
  const zhMessages = read("src/shared/i18n/messages/agent-integrations.zh-CN.ts");
  const enMessages = read("src/shared/i18n/messages/agent-integrations.en-US.ts");
  const pageSource = read("src/features/settings/components/HookSettingsPage.tsx");

  assert.match(settingsSource, /hookAcceptExternalEvents:\s*boolean;/);
  assert.match(settingsSource, /hookAcceptExternalEvents:\s*false,/);
  assert.match(settingsSource, /entries\.hookAcceptExternalEvents\s*=\s*entries\.hookAcceptExternalEvents\s*===\s*true;/);
  assert.match(syncSource, /hookAcceptExternalEvents:\s*"preferences",/);

  for (const key of [
    "settings.hooks.notificationsSection.description",
    "settings.hooks.externalEvents.title",
    "settings.hooks.externalEvents.description",
  ]) {
    const escaped = key.replaceAll(".", "\\.");
    const zhMatch = zhMessages.match(new RegExp(`"${escaped}":\\s*"([^"]+)"`));
    const enMatch = enMessages.match(new RegExp(`"${escaped}":\\s*"([^"]+)"`));
    assert.ok(zhMatch?.[1], `missing zh-CN translation for ${key}`);
    assert.ok(enMatch?.[1], `missing en-US translation for ${key}`);
    assert.notEqual(zhMatch[1], enMatch[1]);
  }

  assert.match(pageSource, /useSettingsStore\(\(s\)\s*=>\s*s\.hookAcceptExternalEvents\)/);
  assert.match(pageSource, /updateSetting\("hookAcceptExternalEvents",\s*checked\)/);
});

test("默认关闭时前端拦截 external:*（含大小写变体与子任务），仅放行托管终端；开启后恢复外部通知", () => {
  const settings = { hookAcceptExternalEvents: false };
  const { events, deliver } = loadHookListener(settings);

  deliver({ source: "codex", event: "Stop", tabId: "external:codex:session-1" });
  deliver({ source: "codex", event: "PermissionRequest", tabId: "external:codex:session-1" });
  deliver({ source: "claude", event: "SubagentStart", tabId: "external:claude:s2", agentId: "child-1" });
  deliver({ source: "claude", event: "Stop", tabId: "  EXTERNAL:claude:s2  " });
  assert.deepEqual(events, []);

  deliver({ source: "codex", event: "Stop", tabId: "tab-1" });
  assert.deepEqual(events, [
    "replay:tab-1:Stop",
    "bind:tab-1:Stop",
    "taskbar:tab-1:Stop",
    "toast:tab-1:Stop",
    "system:tab-1:Stop",
  ]);

  events.length = 0;
  settings.hookAcceptExternalEvents = true;
  deliver({ source: "codex", event: "Stop", tabId: "external:codex:session-1" });
  assert.deepEqual(events, [
    "replay:external:codex:session-1:Stop",
    "bind:external:codex:session-1:Stop",
    "taskbar:external:codex:session-1:Stop",
    "toast:external:codex:session-1:Stop",
    "system:external:codex:session-1:Stop",
  ]);
});
