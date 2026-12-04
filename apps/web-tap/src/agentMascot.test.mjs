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

test("AgentMascot uses authentic Clawd geometry for Claude and blossom-prompt buddy for Codex", () => {
  const { AgentMascot } = loadModule("AgentMascot.tsx");

  const claudeHtml = renderToStaticMarkup(React.createElement(AgentMascot, { source: "claude", mood: "sleeping", label: "Claude Code" }));
  assert.ok(claudeHtml.includes('fill="#d97757"'), "Claude mascot uses official terracotta #d97757");
  assert.ok(claudeHtml.includes('x="0" y="11" width="3" height="3"'), "Claude mascot includes left Clawd stub arm");
  assert.ok(claudeHtml.includes('x="21" y="11" width="3" height="3"'), "Claude mascot includes right Clawd stub arm");
  assert.ok(claudeHtml.includes('x="6" y="8" width="2" height="3" fill="#1c1410"'), "Claude mascot renders crisp charcoal left eye");
  assert.ok(claudeHtml.includes('x="16" y="8" width="2" height="3" fill="#1c1410"'), "Claude mascot renders crisp charcoal right eye");
  assert.equal((claudeHtml.match(/y="17" width="2" height="3" fill="#d97757"/g) ?? []).length, 4, "Claude mascot has 4 legs flush on y=20");
  assert.ok(claudeHtml.includes('x="18" y="4" width="3" height="1"'), "sleep zZ sits above y=5 to clear Clawd's top-right edge");

  const codexHtml = renderToStaticMarkup(React.createElement(AgentMascot, { source: "codex", mood: "idle", label: "Codex" }));
  assert.ok(codexHtml.includes('fill="#9e95ff"'), "Codex mascot uses upper periwinkle blossom lobes");
  assert.ok(codexHtml.includes('fill="#687eff"'), "Codex mascot uses mid indigo blossom body");
  assert.ok(codexHtml.includes('x="12" y="11" width="6" height="2" fill="#ffffff"'), "Codex mascot includes white _ prompt bar");
  assert.ok(codexHtml.includes('x="8" y="10" width="2" height="1" fill="#ffffff"'), "Codex mascot includes white > prompt apex");
  assert.equal((codexHtml.match(/y="18" width="2" height="2" fill="#3941e8"/g) ?? []).length, 2, "Codex mascot has 2 perched feet flush on y=20");
});

test("AgentIcon renders inline Claude Code Clawd and frameless Codex blossom SVGs with unique gradient ids", () => {
  const { AgentIcon } = loadModule("AgentIcon.tsx", {
    "lucide-react": { TerminalSquare: ({ size }) => React.createElement("span", { "data-fallback": "terminal", "data-size": size }) },
    "../../../src/shared/ui/CliToolIcon": {
      CliToolIcon: ({ icon, size }) => React.createElement("span", { "data-cli-tool-icon": icon, "data-size": size }),
    },
    "./cliAdapters/index.ts": {
      getCliAdapter: (source) => {
        if (source === "claude") return { iconKey: "claude-code" };
        if (source === "codex") return { iconKey: "codex" };
        if (source === "kimi") return { iconKey: "kimi" };
        return { iconKey: null };
      },
    },
  });

  const claudeHtml = renderToStaticMarkup(React.createElement(AgentIcon, { source: "claude", size: 15 }));
  assert.ok(claudeHtml.includes('class="tap-agent-glyph"'));
  assert.ok(claudeHtml.includes('width="15" height="15"'));
  assert.ok(claudeHtml.includes('fill="#D97757"'));
  assert.ok(claudeHtml.includes('fill-rule="evenodd"'));
  assert.ok(!claudeHtml.includes("data-cli-tool-icon"), "Claude uses inline Clawd SVG instead of generic starburst");

  const codexPairHtml = renderToStaticMarkup(React.createElement(
    React.Fragment,
    null,
    React.createElement(AgentIcon, { source: "codex", size: 14 }),
    React.createElement(AgentIcon, { source: "codex", size: 18 }),
  ));
  const ids = [...codexPairHtml.matchAll(/<linearGradient id="([^"]+)"/g)].map((m) => m[1]);
  assert.equal(ids.length, 2, "renders two Codex linearGradients");
  assert.notEqual(ids[0], ids[1], "each Codex icon instance scopes its linearGradient id via useId");
  assert.ok(codexPairHtml.includes(`fill="url(#${ids[0]})"`));
  assert.ok(codexPairHtml.includes('transform="translate(2 2) scale(0.833333)"'));
  assert.ok(!codexPairHtml.includes('fill="#fff"'), "Codex icon stays frameless without a white squircle background");

  const kimiHtml = renderToStaticMarkup(React.createElement(AgentIcon, { source: "kimi", size: 16 }));
  assert.ok(kimiHtml.includes('data-cli-tool-icon="kimi"'), "other registered CLI icons continue delegating to CliToolIcon");

  const unknownHtml = renderToStaticMarkup(React.createElement(AgentIcon, { source: undefined, size: 12 }));
  assert.ok(unknownHtml.includes('data-fallback="terminal"'), "unknown CLI sources fall back to TerminalSquare");
});
