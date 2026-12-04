import assert from "node:assert/strict";
import { test } from "node:test";
import * as cliAdapters from "./cliAdapters/index.ts";
import * as format from "./format.ts";
import * as i18n from "./i18n.ts";
import * as modelPicker from "./modelPicker.ts";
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
    "./modelPicker": modelPicker,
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
      "./modelPicker": modelPicker,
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
      react: h.react, "./overlay": overlayMod, "./format": format, "./i18n": i18n, "./modelPicker": modelPicker,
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
    "./modelPicker": modelPicker,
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

test("useSessionModels preserves empty efforts [], never fabricates Claude effort, avoids Codex low downgrade, and times out unconfirmed switches", async () => {
  const h = hookHarness();
  const t = timers();
  const switched = [];
  let source = "claude";
  let catalog = {
    available: true,
    source: "claude",
    currentModel: "claude-haiku-4-5",
    defaultEfforts: ["low", "medium", "high", "xhigh", "max"],
    models: [
      { id: "claude-haiku-4-5", label: "Haiku 4.5", efforts: [] },
      { id: "claude-sonnet-4-6", label: "Sonnet 4.6", efforts: ["low", "medium", "high"] },
    ],
  };

  const { useSessionModels } = loadModule("useSessionModels.ts", {
    react: h.react,
    "./cliAdapters/index.ts": cliAdapters,
    "./modelPicker": modelPicker,
  }, t);

  let state;
  h.mount(() => {
    state = useSessionModels({
      enabled: true,
      scope: "u:d",
      source,
      sessionId: "pty-edge",
      projectId: "proj-1",
      capabilities: ["terminal.models"],
      runtimeModel: null,
      run: async () => catalog,
      onSwitchCommand: async (command) => {
        switched.push(command);
        return true;
      },
    });
    return null;
  });

  await h.settle();
  // Model with explicit efforts: [] must NOT fall back to defaultEfforts.
  assert.deepEqual(state.availableEfforts, []);
  assert.equal(state.effortSupported, false);
  assert.equal(state.canSwitchEffort, false);

  // Switching Claude model when currentEffort is unknown must NOT fabricate optimistic effort "low".
  assert.equal(await state.switchModel("claude-sonnet-4-6"), true);
  await h.settle();
  assert.equal(switched.at(-1), "/model claude-sonnet-4-6");
  assert.equal(state.currentModel, "claude-sonnet-4-6");
  assert.equal(state.currentEffort, "", "Claude /model does not change effort and must not fabricate 'low'");

  // Catalog refresh still shows old model -> arms confirmation timeout -> firing timeout clears stale optimistic state and surfaces switchError.
  await t.flush();
  await h.settle();
  assert.equal(state.currentModel, "claude-sonnet-4-6", "still waiting for confirmation timeout");
  await t.flush();
  await h.settle();
  assert.equal(state.currentModel, "claude-haiku-4-5", "unconfirmed switch reverts stale optimistic state");
  assert.equal(state.switchError, "modelSwitchUnconfirmed");

  // Switch to Codex: unknown currentEffort uses target defaultEffort if present, otherwise omits effort (never downgrades to "low").
  source = "codex";
  catalog = {
    available: true,
    source: "codex",
    currentModel: "gpt-5.3-codex",
    defaultEfforts: ["low", "medium", "high", "xhigh"],
    models: [
      { id: "gpt-5.4", label: "GPT-5.4", efforts: ["low", "medium", "high", "xhigh"], defaultEffort: "medium" },
      { id: "gpt-5.3-codex", label: "GPT-5.3 Codex", efforts: ["low", "medium", "high", "xhigh"] },
    ],
  };
  h.render();
  await h.settle();
  assert.equal(state.switchError, undefined);

  assert.equal(await state.switchModel("gpt-5.4"), true);
  await h.settle();
  assert.equal(switched.at(-1), "/model gpt-5.4 medium", "uses target model defaultEffort instead of 'low'");
  assert.equal(state.currentEffort, "medium");

  // Reset to unknown effort and switch to model without defaultEffort -> omits effort rather than sending "low".
  await t.flush();
  await h.settle();
  await t.flush();
  await h.settle();
  assert.equal(state.currentEffort, "");
  assert.equal(await state.switchModel("gpt-5.3-codex"), true);
  await h.settle();
  assert.equal(switched.at(-1), "/model gpt-5.3-codex", "omits effort when unknown and no defaultEffort");
  assert.equal(state.currentEffort, "");
  h.dispose();
});

test("ModelControls renders switchError feedback and minimal/none effort labels in both locales", () => {
  for (const language of ["zh-CN", "en-US"]) {
    const h = hookHarness();
    const t = i18n.translator(language);
    const matchMedia = () => ({ matches: false });
    const doc = { activeElement: null, addEventListener() {}, removeEventListener() {} };
    const overlayMod = loadModule("overlay.ts", { react: h.react }, { document: doc, matchMedia, HTMLElement: class {} });
    const { ModelControls } = loadModule("ModelControls.tsx", {
      react: h.react, "./overlay": overlayMod, "./format": format, "./i18n": i18n, "./modelPicker": modelPicker,
    }, { matchMedia });

    const models = {
      supported: true, canListModels: true, effortSupported: true, canSwitchEffort: true,
      loading: false, switching: false, catalogAvailable: true,
      switchError: "modelSwitchUnconfirmed",
      currentModel: "gpt-5.4", currentEffort: "minimal",
      models: [{ id: "gpt-5.4", label: "GPT-5.4", efforts: ["none", "minimal", "low", "medium"] }],
      availableEfforts: ["none", "minimal", "low", "medium"],
      switchModel: async () => true, switchEffort: async () => true, refresh() {},
    };

    h.mount(() => ModelControls({ models, disabled: false, executing: false, t }));
    const modelBtn = () => nodes(h.value).find((n) => n.type === "button" && n.props["aria-label"] === t("selectModel"));
    const effortBtn = () => nodes(h.value).find((n) => n.type === "button" && n.props["aria-label"] === t("selectEffort"));
    assert.equal(textContent(effortBtn()), t("effortMinimal"));
    assert.ok(modelBtn().props.title.includes(t("modelSwitchUnconfirmed")));

    modelBtn().props.onClick();
    h.render();
    assert.ok(nodes(h.value).some((n) => n.props?.role === "status" && n.props.children === t("modelSwitchUnconfirmed")));

    effortBtn().props.onClick();
    h.render();
    const optionTexts = nodes(h.value).filter((n) => n.props?.role === "option").map((n) => textContent(n));
    assert.ok(optionTexts.some((text) => text.includes(t("effortNone"))));
    assert.ok(optionTexts.some((text) => text.includes(t("effortMinimal"))));
    h.dispose();
  }
});

test("modelPicker normalizes IDs, matches unique suffix, cleans metadata and groups large catalogs", () => {
  assert.equal(modelPicker.sameModelId("cc-ds/deepseek-v4.1-flash[1m]", "CC-DS/deepseek-v4.1-flash(high)"), true);
  const catalog = [
    { id: "cc-ds/deepseek/deepseek-v4.1-flash", label: "DeepSeek V4.1 Flash · 站CC-DS", description: "via magpie" },
    { id: "clim/gpt-6.2-astra", label: "GPT-6.2 Astra · 站", description: "via magpie" },
    { id: "clim/gpt-6.1-sol", label: "GPT-6.1 Sol · 站", description: "via magpie" },
    { id: "anyrouter/claude-fable-5.2", label: "Claude Fable 5.2 · Anyrouter", description: "Anyrouter · via magpie" },
    { id: "anyrouter/claude-opus-5.5", label: "Claude Opus 5.5 · Anyrouter", description: "via magpie" },
    { id: "google/gemini-3-pro", label: "Gemini 3 Pro", description: "Google" },
    { id: "qwen/qwen3-coder", label: "Qwen3 Coder", description: "Alibaba" },
  ];
  // Suffix match resolves when unique across catalog, refuses ambiguous suffixes.
  assert.equal(
    modelPicker.findMatchingModel(catalog, "deepseek/deepseek-v4.1-flash[1m]")?.id,
    "cc-ds/deepseek/deepseek-v4.1-flash",
  );
  assert.equal(
    modelPicker.findMatchingModel([
      ...catalog,
      { id: "other/deepseek/deepseek-v4.1-flash", label: "Other" },
    ], "deepseek/deepseek-v4.1-flash"),
    undefined,
  );
  // Splits label provider tag & deduplicates "via magpie" clutter.
  assert.deepEqual(modelPicker.formatModelMeta(catalog[3]), {
    title: "Claude Fable 5.2",
    tag: "Anyrouter",
    sub: "via magpie",
  });
  assert.deepEqual(modelPicker.formatModelMeta({ id: "vendor/model-x", label: "Model X", description: "via magpie" }), {
    title: "Model X",
    tag: "magpie",
    sub: "vendor/model-x",
  });
  const groups = modelPicker.groupModelOptions(catalog, "Other");
  assert.deepEqual(groups.map((g) => g.label), ["Claude", "GPT / Codex", "DeepSeek", "Gemini", "Qwen"]);
});

test("ModelControls echoes normalized/custom current model, groups families, clears search, and scrolls selected item into view", async () => {
  const h = hookHarness();
  const t = i18n.translator("zh-CN");
  const matchMedia = () => ({ matches: false });
  const doc = { activeElement: null, addEventListener() {}, removeEventListener() {} };
  const overlayMod = loadModule("overlay.ts", { react: h.react }, { document: doc, matchMedia, HTMLElement: class {} });
  const { ModelControls } = loadModule("ModelControls.tsx", {
    react: h.react, "./overlay": overlayMod, "./format": format, "./i18n": i18n, "./modelPicker": modelPicker,
  }, {
    matchMedia,
    requestAnimationFrame: (fn) => { fn(); return 1; },
    cancelAnimationFrame() {},
  });

  const catalogModels = [
    { id: "clim/gpt-6.2-astra", label: "GPT-6.2 Astra · 站", description: "via magpie" },
    { id: "clim/gpt-6.1-sol", label: "GPT-6.1 Sol · 站", description: "via magpie" },
    { id: "anyrouter/claude-fable-5.2", label: "Claude Fable 5.2 · Anyrouter", description: "Anyrouter · via magpie" },
    { id: "anyrouter/claude-opus-5.5", label: "Claude Opus 5.5 · Anyrouter", description: "via magpie" },
    { id: "cc-ds/deepseek/deepseek-v4.1-flash", label: "DeepSeek V4.1 Flash · 站CC-DS", description: "via magpie" },
    { id: "google/gemini-3-pro", label: "Gemini 3 Pro", description: "via magpie" },
    { id: "qwen/qwen3-coder", label: "Qwen3 Coder", description: "via magpie" },
  ];
  const models = {
    supported: true, canListModels: true, effortSupported: false, canSwitchEffort: false,
    loading: false, switching: false, catalogAvailable: true,
    currentModel: "deepseek/deepseek-v4.1-flash[1m]", currentEffort: "",
    models: catalogModels, availableEfforts: [],
    switchModel: async () => true, switchEffort: async () => true, refresh() {},
  };

  h.mount(() => ModelControls({ models, disabled: false, executing: false, t }));
  const pill = () => nodes(h.value).find((n) => n.type === "button" && n.props["aria-label"] === t("selectModel"));
  assert.equal(textContent(pill()), "DeepSeek V4.1 Flash", "pill reflects clean resolved catalog label");

  pill().props.onClick();
  h.render();
  const banner = () => nodes(h.value).find((n) => n.props?.className === "tap-model-current");
  assert.ok(banner());
  assert.ok(textContent(banner()).includes("DeepSeek V4.1 Flash"));
  assert.ok(textContent(banner()).includes("站CC-DS"));

  const selected = nodes(h.value).find((n) => n.props?.role === "option" && n.props["aria-selected"] === true);
  assert.equal(selected.props.title, "cc-ds/deepseek/deepseek-v4.1-flash");
  assert.ok(nodes(selected).some((n) => n.props?.className === "tap-model-tag" && textContent(n) === "站CC-DS"));
  const groupLabels = nodes(h.value).filter((n) => n.props?.className === "tap-model-group-label").map((n) => textContent(n));
  assert.deepEqual(groupLabels, ["Claude", "GPT / Codex", "DeepSeek", "Gemini", "Qwen"]);

  // Auto-scroll effect invokes scrollIntoView on the selected option.
  let scrolledArgs = null;
  const listbox = nodes(h.value).find((n) => n.props?.className === "tap-model-list");
  assert.ok(listbox.props.ref);
  listbox.props.ref.current = {
    querySelector: (selector) => selector === '[aria-selected="true"]'
      ? { scrollIntoView: (opts) => { scrolledArgs = opts; } }
      : null,
  };
  models.currentModel = "anyrouter/claude-opus-5.5";
  h.render();
  await h.settle();
  assert.deepEqual(JSON.parse(JSON.stringify(scrolledArgs)), { block: "nearest" });

  // Search clear button resets filter cleanly, and custom unlisted currentModel still displays in banner.
  const searchInput = nodes(h.value).find((n) => n.type === "input" && n.props?.type === "search");
  searchInput.props.onChange({ target: { value: "Gemini" } });
  h.render();
  assert.equal(nodes(h.value).filter((n) => n.props?.role === "option").length, 1);
  const clearBtn = nodes(h.value).find((n) => n.props?.className === "tap-model-search-clear");
  clearBtn.props.onClick();
  h.render();
  assert.equal(nodes(h.value).filter((n) => n.props?.role === "option").length, 7);

  models.currentModel = "custom-proxy/my-model";
  h.render();
  assert.ok(textContent(banner()).includes("my-model"));
  assert.ok(textContent(banner()).includes("custom-proxy/my-model"));
  h.dispose();
});

test("useSessionModels confirms model switches via normalized suffix/context tags", async () => {
  const h = hookHarness();
  const t = timers();
  let runtimeModel = { model: "clim/gpt-6-astra", effort: "high" };
  let catalogModel = "clim/gpt-6-astra";
  const { useSessionModels } = loadModule("useSessionModels.ts", {
    react: h.react,
    "./cliAdapters/index.ts": cliAdapters,
    "./modelPicker": modelPicker,
  }, t);

  let state;
  h.mount(() => {
    state = useSessionModels({
      enabled: true, scope: "u:d", source: "claude", sessionId: "pty-norm", projectId: "proj-1",
      capabilities: ["terminal.models"], runtimeModel,
      run: async () => ({
        available: true, source: "claude", currentModel: catalogModel, currentEffort: "high", defaultEfforts: ["high"],
        models: [
          { id: "clim/gpt-6-astra", label: "GPT 6 Astra", efforts: ["low", "high"] },
          { id: "cc-ds/deepseek/deepseek-v4.1-flash", label: "DeepSeek V4.1 Flash", efforts: ["high"] },
        ],
      }),
      onSwitchCommand: async () => true,
    });
    return null;
  });

  await h.settle();
  assert.equal(await state.switchModel("cc-ds/deepseek/deepseek-v4.1-flash"), true);
  await h.settle();
  // Host confirms normalized model with context tag.
  catalogModel = "CC-DS/deepseek/deepseek-v4.1-flash[1m]";
  await t.flush();
  await h.settle();
  await t.flush();
  await h.settle();
  assert.equal(state.switchError, undefined);
  assert.equal(state.currentModel, "CC-DS/deepseek/deepseek-v4.1-flash[1m]");
  h.dispose();
});
