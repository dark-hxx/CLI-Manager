import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";
import ts from "typescript";

const barPath = "src/features/terminal/components/TerminalStatusBar.tsx";
const formatterPath = "src/features/terminal/api/terminalStatusBarItems.ts";

// Execute the real presentation hook with inert React hooks, without starting
// Tauri, polling processes, trimming memory, or touching a user's running tasks.
function declaration(file, name) {
  const source = ts.createSourceFile(file, readFileSync(file, "utf8"), ts.ScriptTarget.Latest, true);
  const node = source.statements.find((item) => ts.isFunctionDeclaration(item) && item.name?.text === name);
  assert.ok(node, `Missing production declaration: ${name}`);
  return node.getText(source).replace(/^export\s+/, "");
}

const source = [
  "const APP_MEMORY_FLASH_MS = 3000, APP_MEMORY_OPTIMIZE_COOLDOWN_MS = 30000;",
  'const MEGABYTE = 1024 * 1024, PLACEHOLDER = "—";',
  declaration(formatterPath, "formatStatusBarBytes"),
  declaration(barPath, "formatClockTime"),
  declaration(barPath, "useAppMemoryItemModel"),
  "globalThis.inspectMemory = useAppMemoryItemModel;",
].join("\n");
const javascript = ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext },
}).outputText;

function harness() {
  const notices = [];
  const context = vm.createContext({
    Date,
    useState: (initial) => [typeof initial === "function" ? initial() : initial, () => {}],
    useEffect: () => {},
    useCallback: (callback) => callback,
    useI18n: () => ({ t: (key, values) => values ? `${key} ${JSON.stringify(values)}` : key }),
    toast: Object.fromEntries(["success", "info", "error"].map((kind) => [
      kind, (title, options) => notices.push({ kind, title, ...options }),
    ])),
  });
  new vm.Script(javascript, { filename: barPath }).runInContext(context);
  return { inspect: context.inspectMemory, notices };
}

const GiB = 1024 ** 3;
function usage() {
  return {
    totalBytes: 9.8 * GiB, totalWorkingSetBytes: 2.2 * GiB,
    main: { bytes: 8 * GiB, workingSetBytes: 1.4 * GiB, processCount: 1 },
    webview: { bytes: 1.8 * GiB, workingSetBytes: 0.79 * GiB, processCount: 21 },
    daemon: { bytes: 4.2 * 1024 ** 2, workingSetBytes: 10 * 1024 ** 2, processCount: 1 },
    terminal: { bytes: 443 * 1024 ** 2, workingSetBytes: 120 * 1024 ** 2, processCount: 18 },
    orphan: { bytes: 0, workingSetBytes: 0, processCount: 0 },
  };
}

function state(overrides = {}) {
  return { usage: usage(), optimizing: false, lastOptimization: null, optimize: async () => {}, ...overrides };
}

test("headline and process rows use physical working sets, not private commit", () => {
  const { inspect } = harness();
  const model = inspect(state());
  assert.equal(model.value, "2.2 GB");
  const rows = Object.fromEntries(model.rows.map((row) => [row.label.split(" ")[0], row.value]));
  assert.equal(rows["terminalStatusBar.appMemory.main"], "1.4 GB");
  assert.equal(rows["terminalStatusBar.appMemory.webview"], "809 MB");
  assert.equal(rows["terminalStatusBar.appMemory.daemon"], "10 MB");
  assert.equal(rows["terminalStatusBar.appMemory.terminal"], "120 MB");
  assert.match(model.hint, /physicalBasis/);
  assert.doesNotMatch(JSON.stringify(model), /9\.8 GB|8\.0 GB|443 MB|commitBasis/);
});

test("changing only commit counters cannot change the physical-memory display", () => {
  const { inspect } = harness();
  const first = usage();
  const second = structuredClone(first);
  second.totalBytes = 40 * GiB;
  for (const group of ["main", "webview", "daemon", "terminal"]) second[group].bytes *= 10;
  assert.equal(JSON.stringify(inspect(state({ usage: first }))), JSON.stringify(inspect(state({ usage: second }))));
});

test("an optimization reports working-set recovery even when commit is unchanged", async () => {
  const { inspect, notices } = harness();
  const before = usage();
  const after = { ...usage(), totalWorkingSetBytes: GiB };
  const model = inspect(state({ optimize: async () => ({
    before, after, freedBytes: 0, trimmedWorkingSetBytes: 1.2 * GiB, orphanKilledCount: 0,
  }) }));
  model.onClick();
  await new Promise(setImmediate);
  assert.equal(notices.length, 1);
  assert.equal(notices[0].kind, "success");
  assert.match(notices[0].title, /1\.2 GB/);
  assert.match(notices[0].description, /"before":"2\.2 GB","after":"1\.0 GB"/);
  assert.match(notices[0].description, /120 MB/);
  assert.doesNotMatch(notices[0].description, /9\.8 GB|443 MB/);
});

test("last result and highlight use physical recovery and preserve the cooldown", () => {
  const { inspect } = harness();
  const model = inspect(state({ lastOptimization: {
    trimmedWorkingSetBytes: 1.2 * GiB, beforeBytes: 2.2 * GiB, afterBytes: GiB,
    orphanKilledCount: 0, finishedAt: Date.now() - 100,
  } }));
  assert.equal(model.value, "−1.2 GB");
  assert.equal(model.tone, "success");
  assert.equal(model.onClick, undefined);
  assert.match(model.rows.at(-1).label, /1\.2 GB/);
});

test("unavailable and in-progress values are not fabricated or clickable", () => {
  const { inspect } = harness();
  assert.equal(inspect(state({ usage: null })).value, "—");
  const busy = inspect(state({ optimizing: true }));
  assert.equal(busy.value, "terminalStatusBar.appMemory.optimizing");
  assert.equal(busy.onClick, undefined);
});
