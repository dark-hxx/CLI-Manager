import assert from "node:assert/strict";
import { test } from "node:test";
import * as cliAdapters from "./cliAdapters/index.ts";
import * as format from "./format.ts";
import * as i18n from "./i18n.ts";
import { deferred, hookHarness, loadModule, nodes, textContent } from "../tests/reactHarness.mjs";

function timers() {
  const pending = new Map();
  let next = 0;
  return {
    setTimeout: (fn) => { const id = ++next; pending.set(id, fn); return id; },
    clearTimeout: (id) => pending.delete(id),
    async flush() {
      const jobs = [...pending.values()];
      pending.clear();
      for (const fn of jobs) void fn();
      await Promise.resolve();
    },
  };
}

test("useSessionModels fetches catalog, builds Claude/Codex commands, and guards stale scopes", async () => {
  const h = hookHarness();
  const t = timers();
  const switched = [];
  const stale = deferred();
  let calls = 0;
  let source = "codex";
  let runtimeModel = { model: "gpt-5.3-codex", effort: "medium" };
  let sessionId = "pty-1";
  let onSwitchResult = true;

  const { useSessionModels } = loadModule("useSessionModels.ts", {
    react: h.react,
    "./cliAdapters/index.ts": cliAdapters,
  }, t);

  let state;
  h.mount(() => {
    state = useSessionModels({
      enabled: true,
      scope: "u:d",
      source,
      sessionId,
      projectId: "proj-1",
      capabilities: ["terminal.models"],
      runtimeModel,
      run: async () => {
        calls += 1;
        if (calls === 1) return stale.promise;
        return {
          available: true,
          source,
          currentModel: "claude-sonnet-4-5",
          currentEffort: "high",
          defaultEfforts: ["low", "medium", "high", "max"],
          models: [
            { id: "claude-sonnet-4-5", label: "Sonnet 4.5", efforts: ["low", "medium", "high"] },
            { id: "claude-opus-4-1", label: "Opus 4.1", efforts: ["low", "high", "max"] },
          ],
        };
      },
      onSwitchCommand: async (command) => {
        switched.push(command);
        return onSwitchResult;
      },
    });
    return null;
  });

  assert.equal(calls, 1);
  assert.equal(state.currentModel, "gpt-5.3-codex");
  assert.equal(state.currentEffort, "medium");

  // Codex switches include model + effort and fall back gracefully on failure.
  assert.equal(await state.switchEffort("xhigh"), true);
  await h.settle();
  assert.equal(switched.at(-1), "/model gpt-5.3-codex xhigh");
  assert.equal(state.currentEffort, "xhigh");

  onSwitchResult = false;
  assert.equal(await state.switchModel("gpt-5.4"), false);
  await h.settle();
  assert.equal(state.currentModel, "gpt-5.3-codex", "failed send must roll back optimistic model");

  // Switching session before first request resolves ignores the stale response.
  onSwitchResult = true;
  sessionId = "pty-2";
  source = "claude";
  runtimeModel = null;
  h.render();
  stale.resolve({
    available: true,
    source: "codex",
    currentModel: "stale-model",
    models: [{ id: "stale-model", label: "Stale" }],
    defaultEfforts: [],
  });
  await h.settle();
  assert.notEqual(state.currentModel, "stale-model");
  assert.equal(state.currentModel, "claude-sonnet-4-5");
  assert.equal(state.models.length, 2);

  // Claude builds separate /model and /effort commands and schedules refresh.
  assert.equal(await state.switchModel("claude-opus-4-1"), true);
  await h.settle();
  assert.equal(switched.at(-1), "/model claude-opus-4-1");
  assert.equal(state.currentModel, "claude-opus-4-1");
  assert.equal(await state.switchEffort("max"), true);
  await h.settle();
  assert.equal(switched.at(-1), "/effort max");
  const countBeforeRefresh = calls;
  await t.flush();
  await h.settle();
  assert.equal(calls, countBeforeRefresh + 1);
  h.dispose();
});

test("ModelControls renders bilingual model/effort popovers, search (>6 items), custom apply and disables while running", async () => {
  for (const language of ["zh-CN", "en-US"]) {
    const h = hookHarness();
    const listeners = new Map();
    const doc = {
      activeElement: null,
      addEventListener: (type, fn) => listeners.set(type, fn),
      removeEventListener: (type) => listeners.delete(type),
    };
    const matchMedia = () => ({ matches: false });
    const overlayMod = loadModule("overlay.ts", { react: h.react }, { document: doc, matchMedia, HTMLElement: class {} });
    const { ModelControls } = loadModule("ModelControls.tsx", {
      react: h.react,
      "./overlay": overlayMod,
      "./format": format,
      "./i18n": i18n,
    }, { matchMedia });

    const switchedModels = [];
    const switchedEfforts = [];
    const t = i18n.translator(language);
    let executing = false;
    const manyModels = Array.from({ length: 8 }, (_, index) => ({
      id: `model-${index + 1}`,
      label: `Model ${index + 1}`,
      description: `Tier ${index + 1}`,
      efforts: ["low", "medium", "high"],
    }));

    const models = {
      supported: true,
      canListModels: true,
      effortSupported: true,
      canSwitchEffort: true,
      loading: false,
      switching: false,
      catalogAvailable: true,
      currentModel: "model-1",
      currentEffort: "high",
      models: manyModels,
      availableEfforts: ["low", "medium", "high"],
      switchModel: async (id) => { switchedModels.push(id); return true; },
      switchEffort: async (level) => { switchedEfforts.push(level); return true; },
      refresh() {},
    };

    h.mount(() => ModelControls({ models, disabled: false, executing, t }));

    const modelBtn = () => nodes(h.value).find((n) => n.type === "button" && n.props["aria-label"] === t("selectModel"));
    const effortBtn = () => nodes(h.value).find((n) => n.type === "button" && n.props["aria-label"] === t("selectEffort"));
    assert.equal(textContent(modelBtn()), "Model 1");
    assert.equal(textContent(effortBtn()), t("effortHigh"));

    // Open model popover -> search box visible because > 6 models, no native <dialog> or inert.
    modelBtn().props.onClick();
    h.render();
    assert.equal(nodes(h.value).some((n) => n.type === "dialog"), false);
    assert.equal(nodes(h.value).some((n) => Boolean(n.props?.inert)), false);

    const searchInput = nodes(h.value).find((n) => n.type === "input" && n.props?.type === "search");
    assert.ok(searchInput, "search input appears when > 6 models");
    searchInput.props.onChange({ target: { value: "Model 7" } });
    h.render();
    const options = nodes(h.value).filter((n) => n.props?.role === "option");
    assert.equal(options.length, 1);
    options[0].props.onClick();
    h.render();
    assert.deepEqual(switchedModels, ["model-7"]);

    // Custom model ID apply row.
    modelBtn().props.onClick();
    h.render();
    const customInput = nodes(h.value).find((n) => n.type === "input" && n.props?.className === "tap-model-custom-input");
    customInput.props.onChange({ target: { value: "claude-custom-4" } });
    h.render();
    nodes(h.value).find((n) => n.props?.className === "tap-model-custom-apply").props.onClick();
    h.render();
    assert.equal(switchedModels.at(-1), "claude-custom-4");

    // Effort popover selection.
    effortBtn().props.onClick();
    h.render();
    const effortOptions = nodes(h.value).filter((n) => n.props?.role === "option");
    assert.equal(effortOptions.length, 3);
    effortOptions[0].props.onClick();
    h.render();
    assert.deepEqual(switchedEfforts, ["low"]);

    // While executing=true, both pills become disabled.
    executing = true;
    h.render();
    assert.equal(modelBtn().props.disabled, true);
    assert.equal(effortBtn().props.disabled, true);
    h.dispose();
  }
});

test("ModelControls auto-refreshes empty catalog on open, renders manual refresh button and clear status hints", () => {
  for (const language of ["zh-CN", "en-US"]) {
    const h = hookHarness();
    const t = i18n.translator(language);
    const matchMedia = () => ({ matches: false });
    const doc = { activeElement: null, addEventListener() {}, removeEventListener() {} };
    const overlayMod = loadModule("overlay.ts", { react: h.react }, { document: doc, matchMedia, HTMLElement: class {} });
    const { ModelControls } = loadModule("ModelControls.tsx", {
      react: h.react, "./overlay": overlayMod, "./format": format, "./i18n": i18n,
    }, { matchMedia });

    let refreshes = 0;
    const models = {
      supported: true, canListModels: true, effortSupported: false, canSwitchEffort: false,
      loading: false, switching: false, catalogAvailable: false,
      currentModel: "", currentEffort: "", models: [], availableEfforts: [],
      switchModel: async () => true, switchEffort: async () => true,
      refresh: () => { refreshes += 1; },
    };

    h.mount(() => ModelControls({ models, disabled: false, executing: false, t }));
    const modelBtn = () => nodes(h.value).find((n) => n.type === "button" && n.props["aria-label"] === t("selectModel"));
    modelBtn().props.onClick();
    h.render();
    assert.equal(refreshes, 1, "opening empty catalog popover auto-refreshes");
    assert.ok(nodes(h.value).some((n) => n.props?.className === "tap-model-note" && n.props.children === t("modelCatalogRetryHint")));

    const refreshBtn = nodes(h.value).find((n) => n.type === "button" && n.props["aria-label"] === t("refreshModels"));
    assert.ok(refreshBtn);
    refreshBtn.props.onClick();
    assert.equal(refreshes, 2);

    models.canListModels = false;
    h.render();
    assert.ok(nodes(h.value).some((n) => n.props?.className === "tap-model-note" && n.props.children === t("modelCatalogNeedsHostUpdate")));
    h.dispose();
  }
});

test("useSessionModels keeps switched model/effort when catalog refreshes before next reply and yields to new runtimeModel", async () => {
  const h = hookHarness();
  const t = timers();
  const switched = [];
  let catalogModel = "clim/gpt-6-astra";
  let catalogEffort = "high";
  let runtimeModel = { model: "clim/gpt-6-astra", effort: "high" };

  const { useSessionModels } = loadModule("useSessionModels.ts", {
    react: h.react,
    "./cliAdapters/index.ts": cliAdapters,
  }, t);

  let state;
  h.mount(() => {
    state = useSessionModels({
      enabled: true,
      scope: "u:d",
      source: "claude",
      sessionId: "pty-1",
      projectId: "proj-1",
      capabilities: ["terminal.models"],
      runtimeModel,
      run: async () => ({
        available: true,
        source: "claude",
        currentModel: catalogModel,
        currentEffort: catalogEffort,
        defaultEfforts: ["low", "medium", "high"],
        models: [
          { id: "clim/gpt-6-astra", label: "GPT 6 Astra", efforts: ["low", "high"] },
          { id: "deepseek-v4.1-flash", label: "DeepSeek V4.1 Flash", efforts: ["low", "medium", "high"] },
        ],
      }),
      onSwitchCommand: async (command) => {
        switched.push(command);
        return true;
      },
    });
    return null;
  });

  await h.settle();
  assert.equal(state.currentModel, "clim/gpt-6-astra");
  assert.equal(state.currentEffort, "high");

  // Switch model while runtimeModel still reflects the previous reply.
  assert.equal(await state.switchModel("deepseek-v4.1-flash"), true);
  await h.settle();
  assert.equal(switched.at(-1), "/model deepseek-v4.1-flash");
  assert.equal(state.currentModel, "deepseek-v4.1-flash");

  // Scheduled catalog refresh updates catalog.currentModel while runtimeModel is still old -> must NOT revert.
  catalogModel = "deepseek-v4.1-flash";
  await t.flush();
  await h.settle();
  assert.equal(state.currentModel, "deepseek-v4.1-flash");

  // Switch effort while runtimeModel.effort is still old "high" and catalog refreshes to "medium" -> must NOT revert.
  assert.equal(await state.switchEffort("medium"), true);
  await h.settle();
  assert.equal(switched.at(-1), "/effort medium");
  assert.equal(state.currentEffort, "medium");
  catalogEffort = "medium";
  await t.flush();
  await h.settle();
  assert.equal(state.currentModel, "deepseek-v4.1-flash");
  assert.equal(state.currentEffort, "medium");

  // Once a new reply arrives with a new runtimeModel, runtimeModel takes over.
  runtimeModel = { model: "claude-opus-4-1", effort: "low" };
  h.render();
  assert.equal(state.currentModel, "claude-opus-4-1");
  assert.equal(state.currentEffort, "low");
  h.dispose();
});
