import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { runInNewContext } from "node:vm";
import ts from "typescript";

const read = (path) => readFileSync(new URL(`../src/${path}`, import.meta.url), "utf8");
const transpile = (source) => ts.transpileModule(source, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
}).outputText;
// 沙箱内的对象原型不同，比较前转成普通 JSON。
const plain = (value) => JSON.parse(JSON.stringify(value));

const composition = {};
runInNewContext(transpile(read("features/history/api/contextComposition.ts")), { exports: composition, require: () => ({}) });

const settingsSource = read("shared/preferences/settingsStore.ts");
const keysSource = settingsSource.match(/export const TERMINAL_STATS_CARD_KEYS[\s\S]*?\];/u)[0];
const migrateSource = settingsSource.match(/export function migrateTerminalStatsCardOrder[\s\S]*?\n\}/u)[0];
const settings = {};
runInNewContext(
  transpile(`${keysSource}\nconst DEFAULTS = { terminalStatsCardOrder: [...TERMINAL_STATS_CARD_KEYS] };\n${migrateSource}`),
  { exports: settings },
);
const migrate = (value) => plain(settings.migrateTerminalStatsCardOrder(value));

test("existing card orders gain the composition card right after model context", () => {
  assert.deepEqual(
    migrate(["todayUsage", "modelContext", "session", "tokenUsage", "tokenTrend", "tools", "agentCapabilities", "latestChanges"]),
    ["todayUsage", "modelContext", "contextComposition", "session", "tokenUsage", "tokenTrend", "tools", "agentCapabilities", "latestChanges"],
  );
});

test("a saved composition position is kept and invalid orders fall back to defaults", () => {
  const custom = ["contextComposition", ...plain(settings.TERMINAL_STATS_CARD_KEYS).filter((key) => key !== "contextComposition")];
  assert.deepEqual(migrate(custom), custom);
  assert.deepEqual(migrate(null), plain(settings.TERMINAL_STATS_CARD_KEYS));
  assert.deepEqual(migrate([]), plain(settings.TERMINAL_STATS_CARD_KEYS));
});

test("composition payloads are normalized and keep shares summing to the total", () => {
  const result = plain(composition.normalizeContextComposition({
    status: "ready", coverage: "full", totalTokens: 999,
    segments: [
      { kind: "mcp", tokens: 30, items: [{ label: "docs", count: 2, tokens: 30 }, { label: "", count: 1, tokens: 1 }, null] },
      { kind: "conversation", tokens: 70, items: [{ key: "user", label: "", count: 1, tokens: 70 }] },
      { kind: "future", tokens: 5, items: [] },
      { kind: "files", tokens: Number.NaN, items: [] },
    ],
  }));
  assert.equal(result.totalTokens, 100);
  assert.deepEqual(result.segments.map((segment) => segment.kind), ["mcp", "conversation"]);
  assert.deepEqual(result.segments[0].items, [{ key: null, label: "docs", count: 2, tokens: 30 }]);
  assert.equal(result.segments[1].items[0].key, "user");
  assert.equal(composition.normalizeContextComposition(null).status, "noRequest");
  assert.equal(composition.normalizeContextComposition({ status: "ready", segments: [] }).status, "noRequest");
  assert.equal(composition.normalizeContextComposition({ status: "unsupported" }).status, "unsupported");
});

const rustRoot = new URL("../src-tauri/src/features/history/", import.meta.url);
const parserFiles = readdirSync(new URL("context_composition/", rustRoot)).map((name) => `context_composition/${name}`);
const rust = ["context_composition.rs", ...parserFiles].map((path) => readFileSync(new URL(path, rustRoot), "utf8")).join("\n");

test("the frontend requests exactly the sources the backend can parse", () => {
  const parsers = rust.match(/fn new_log\([\s\S]*?\n\}/u)[0];
  const backend = [...parsers.matchAll(/"(\w+)" => Box::new/gu)].map((match) => match[1]);
  assert.match(rust, /source == "opencode"/u);
  const sourceIds = read("shared/lib/historySources.ts").match(/export type HistorySourceId =([\s\S]*?);/u)[1];
  const known = [...sourceIds.matchAll(/"(\w+)"/gu)].map((match) => match[1]);
  assert.deepEqual(known.filter((source) => composition.supportsContextComposition(source)).sort(), [...backend, "opencode"].sort());
});

test("every item key emitted by the backend is known to the frontend", () => {
  const emitted = new Set([...rust.matchAll(/(?:Label::Key\(|key: Some\(|conversation\()"(\w+)"/gu)].map((match) => match[1]));
  assert.ok(emitted.size > 10);
  const segments = [{ kind: "system", tokens: 1, items: [...emitted].map((key) => ({ key, label: "", count: 1, tokens: 1 })) }];
  const items = composition.normalizeContextComposition({ status: "ready", segments }).segments[0].items;
  assert.deepEqual(plain(items.map((item) => item.key)), [...emitted]);
});
