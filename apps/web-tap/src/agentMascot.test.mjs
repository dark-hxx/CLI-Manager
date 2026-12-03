import assert from "node:assert/strict";
import { test } from "node:test";
import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import * as i18n from "./i18n.ts";
import { hookHarness, loadModule, nodes } from "../tests/reactHarness.mjs";

function timers() {
  const pending = new Map();
  let next = 0;
  return {
    setTimeout: (fn) => { const id = ++next; pending.set(id, fn); return id; },
    clearTimeout: (id) => pending.delete(id),
    flush() {
      const jobs = [...pending.values()];
      pending.clear();
      for (const fn of jobs) fn();
    },
  };
}

test("AgentMascot renders distinct crisp pixel sprites per agent variant", () => {
  const { AgentMascot, mascotVariant } = loadModule("AgentMascot.tsx");
  const variants = [
    ["claude", "is-claude"],
    ["claude-code", "is-claude"],
    ["codex", "is-codex"],
    ["gemini", "is-gemini"],
    ["agy", "is-gemini"],
    ["kimi", "is-kimi"],
    ["shell", "is-cli"],
    [null, "is-cli"],
  ];

  assert.equal(mascotVariant("claude-code"), "claude");
  assert.equal(mascotVariant("agy"), "gemini");
  assert.equal(mascotVariant(undefined), "cli");

  const svgs = new Map();
  for (const [source, expectedClass] of variants) {
    const html = renderToStaticMarkup(React.createElement(AgentMascot, { source, mood: "idle", label: source ?? "CLI" }));
    assert.ok(html.includes(expectedClass), `expected ${expectedClass} for ${source}`);
    assert.ok(html.includes("is-idle"));
    assert.ok(html.includes('viewBox="0 0 24 20"'));
    assert.ok(html.includes('shape-rendering="crispEdges"'));
    assert.ok(html.includes('tabindex="-1"'));
    svgs.set(expectedClass, html.slice(html.indexOf("<svg")));
  }
  assert.equal(new Set(svgs.values()).size, 5, "all five agent families render unique pixel sprites");
});

test("AgentMascot renders mood classes, working sparks, sleeping zZ, non-focusing pointerDown, and 450ms boop", () => {
  const h = hookHarness();
  const time = timers();
  const { AgentMascot } = loadModule("AgentMascot.tsx", { react: h.react }, time);

  let mood = "idle";
  h.mount(() => AgentMascot({ source: "codex", mood, label: "Codex" }));

  const btn = () => nodes(h.value).find((n) => n.type === "button");
  assert.match(btn().props.className, /\bis-codex\b/);
  assert.match(btn().props.className, /\bis-idle\b/);
  assert.doesNotMatch(btn().props.className, /\bis-booped\b/);
  assert.equal(btn().props.tabIndex, -1);

  // PointerDown prevents focus stealing from composer textarea.
  let prevented = false;
  btn().props.onPointerDown({ preventDefault() { prevented = true; } });
  assert.equal(prevented, true);

  // Click triggers temporary is-booped hop that resets after 450ms.
  btn().props.onClick();
  h.render();
  assert.match(btn().props.className, /\bis-booped\b/);
  time.flush();
  h.render();
  assert.doesNotMatch(btn().props.className, /\bis-booped\b/);

  // Working mood shows spark dots.
  mood = "working";
  h.render();
  assert.match(btn().props.className, /\bis-working\b/);
  assert.ok(nodes(h.value).some((n) => n.props?.className === "tap-mascot-sparks"));

  // Sleeping mood shows dimmed sleep zZ.
  mood = "sleeping";
  h.render();
  assert.match(btn().props.className, /\bis-sleeping\b/);
  assert.ok(nodes(h.value).some((n) => n.props?.className === "tap-mascot-sleep"));
  h.dispose();
});

test("Composer hides perched mascot whenever completion menu or inline alert is active", async () => {
  const h = hookHarness();
  let menuOpen = false;
  const t = i18n.translator("en-US");
  const { Composer } = loadModule("Composer.tsx", {
    react: h.react,
    "./Menu": { Menu: "Menu" },
    "./ImageLightbox": { ImageLightbox: "ImageLightbox" },
    "./ComposerCompletion": { ComposerCompletion: "Completion" },
    "./useComposerCompletion": { useComposerCompletion: () => ({ open: menuOpen, id: "m", index: 0, items: [], key: () => false }) },
    "./input": { clipboardFiles: () => [], composerAction: () => "none", isImageFile: () => false, modifyCharacter: (k) => k },
    "./attachments": { composePromptWithAttachments: (_, d) => d, extractAttachmentFileName: () => undefined, getAttachmentPreview: () => undefined },
    "./format": { formatFileSize: () => "0 B" },
    "./completion": { DRAFT_LIMIT: 10000 },
    "./i18n": i18n,
  }, {
    localStorage: { getItem: () => null, setItem() {}, removeItem() {} },
  });

  const mascotEl = React.createElement("span", { className: "test-mascot" }, "MASCOT");
  h.mount(() => Composer({
    storageKey: "k", disabled: false, phone: false, cli: "Claude",
    modifiers: { ctrl: false, alt: false }, clearModifiers() {},
    onCharacter: () => false, onSend: async () => false, onInterrupt() {}, onDirect() {},
    mascot: mascotEl, t,
  }));

  const hasMascot = () => nodes(h.value).some((n) => n.props?.className === "tap-composer-mascot");
  assert.equal(hasMascot(), true);

  menuOpen = true;
  h.render();
  assert.equal(hasMascot(), false, "completion menu hides perched mascot");

  menuOpen = false;
  h.render();
  assert.equal(hasMascot(), true);

  // Trigger inline alert error via failed send -> hides mascot until dismissed.
  const field = nodes(h.value).find((n) => n.type === "textarea");
  field.props.onChange({ target: { value: "hi", selectionStart: 2, selectionEnd: 2 } });
  h.render();
  nodes(h.value).find((n) => n.props?.className === "tap-send").props.onClick();
  await h.settle();
  assert.ok(nodes(h.value).some((n) => n.props?.role === "alert"));
  assert.equal(hasMascot(), false, "inline alert hides perched mascot");

  nodes(h.value).find((n) => n.props?.className === "tap-inline-error-close").props.onClick();
  h.render();
  assert.equal(hasMascot(), true, "dismissing alert restores perched mascot");
  h.dispose();
});
