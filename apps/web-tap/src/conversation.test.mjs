import assert from "node:assert/strict";
import { test } from "node:test";
import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { translator, fill } from "./i18n.ts";
import { groupTurns, stableTurns, mergeTranscript } from "./turns.ts";
import * as format from "./format.ts";
import * as tools from "./tools.ts";
import * as chatFind from "./chatFind.ts";
import * as rail from "./rail.ts";
import * as chatScroll from "./chatScroll.ts";
import * as attachments from "./attachments.ts";
import * as cliAdapters from "./cliAdapters/index.ts";
import { deferred, hookHarness, loadModule, nodes, textContent } from "../tests/reactHarness.mjs";

const noTimers = { setTimeout: () => 1, clearTimeout() {} };
const markdownMod = loadModule("markdown.ts");
const conversationDeps = {
  "react-markdown": { default: Markdown, __esModule: true }, "remark-gfm": { default: remarkGfm, __esModule: true },
  "./i18n": { fill }, "./turns": { groupTurns, stableTurns, mergeTranscript }, "./format": format,
  "./AgentIcon": { AgentIcon: "AgentIcon" },
  "./markdown": markdownMod,
  "./ConversationActivity": loadModule("ConversationActivity.tsx"),
  // 工具步驟摘要、對話搜尋與跳轉點：純邏輯用實際模組，畫面元件以名稱代替（各自另有測試）。
  "./tools": tools, "./chatFind": chatFind, "./rail": rail, "./chatScroll": chatScroll,
  "./attachments": attachments, "./ImageLightbox": { ImageLightbox: "ImageLightbox" },
  "./cliAdapters/index.ts": cliAdapters,
  "./ConversationStep": { ConversationStep: "Step" }, "./ConversationTurnRail": { TurnRail: "TurnRail" },
  "./ChatSearch": { SearchProvider: "SearchProvider", useChatSearch: () => ({ hits: null, bar: null, button: null, layer: null }) },
};

test("conversation entry remains visible for old hosts, on desktop and phone, in both languages", () => {
  for (const language of ["zh-CN", "en-US"]) for (const phone of [false, true]) {
    const h = hookHarness(), changes = [], t = translator(language);
    const { SessionHeader } = loadModule("SessionHeader.tsx", {
      react: h.react, "./AgentIcon": { AgentIcon: "AgentIcon" }, "./Menu": { Menu: "Menu" },
      "./preferences": { TERMINAL_SIZES: { min: 9, max: 22 } }, "./format": format,
    });
    h.mount(() => SessionHeader({ sessionId: "pty-a", active: true, title: "Session", project: "Project", agent: "codex",
      status: "running", linkOk: true, view: "terminal", size: "80×24", chatAvailable: false, phone, fontSize: 13,
      onView: (view) => changes.push(view), t }));
    const tabs = nodes(h.value).filter((node) => node.props.role === "tab");
    assert.equal(tabs.length, 2, "unsupported capability must not hide the view switch");
    assert.deepEqual(tabs.map((tab) => tab.props["aria-label"]), [t("chat"), t("terminal")]);
    tabs[0].props.onClick();
    assert.deepEqual(changes, ["chat"]);
    assert.equal(tabs[0].props["aria-controls"], "chat-pty-a");
    h.dispose();
  }
});

test("selecting conversation on an old host preserves terminal, composer and registered worktree context", () => {
  const h = hookHarness(), saved = [];
  const { SessionView } = loadModule("SessionView.tsx", {
    react: { ...h.react, lazy: () => "Conversation" }, "react-dom": { flushSync: (run) => run() },
    "./Terminal": { Terminal: "Terminal" }, "./Composer": { Composer: "Composer", MAX_ATTACHMENT_BYTES: 20 * 1024 * 1024 },
    "./KeyBar": { KeyBar: "KeyBar" }, "./SessionHeader": { SessionHeader: "Header" },
    "./Dock": { DockStatus: "Dock", TerminalCompactBar: "CompactBar" },
    "./ModelControls": { ModelControls: "ModelControls" },
    "./TaskDrawer": { TaskDrawer: "TaskDrawer", TerminalTaskPill: "TerminalTaskPill" },
    "./AgentMascot": { AgentMascot: "AgentMascot" },
    "./useSessionModels": { useSessionModels: () => ({ supported: false, canListModels: false, effortSupported: false, canSwitchEffort: false, loading: false, switching: false, catalogAvailable: false, currentModel: "", currentEffort: "", models: [], availableEfforts: [], switchModel: async () => false, switchEffort: async () => false, refresh() {} }) },
    "./cliAdapters/index.ts": cliAdapters,
    "./protocol": { api: { uploadAttachment: async () => ({ uploadId: "u", fileName: "f", sizeBytes: 1 }) } },
    "./input": { isImageFile: (file) => Boolean(file?.type?.startsWith("image/") || /\.(png|jpe?g|webp|gif|bmp)$/i.test(file?.name ?? "")) },
    "./git": { gitKey: () => "git", useGit: () => ({ summary: null }) }, "./format": format,
    "./attachments": attachments,
    "../../../src/shared/lib/webImageUpload": {},
    "./preferences": { resolved: (prefs) => ({ view: "terminal", fontSize: 13, chatSize: 15, chatWidth: 840, keys: false, terminalSize: "auto", terminalComposerOpen: false, sidebarOpen: true, uiFont: "system", monoFont: "system", mascot: true, ...prefs }), TERMINAL_SIZES: { min: 9, max: 22 }, CHAT_WIDTHS: { min: 600, max: 1440, default: 840 } },
  }, noTimers);
  const model = { workspace: {
    terminals: [{ sessionId: "pty-a", projectId: "p", worktreeId: "wt" }],
    projects: [{ id: "p", name: "Project", source: "codex" }], worktrees: [{ id: "wt", name: "Branch" }],
  }, states: { "pty-a": { status: "running" } }, link: "open", device: { status: "online", capabilities: [] },
  user: { id: "u" }, deviceId: "host", reconnect() {} };
  h.mount(() => SessionView({ id: "pty-a", active: true, model, prefs: {}, setPrefs: (value) => saved.push(value), t: translator("zh-CN") }));
  nodes(h.value).find((node) => node.type === "Header").props.onView("chat");
  h.render();
  assert.match(h.value.props.className, /is-chat/);
  assert.equal(nodes(h.value).find((node) => node.props.id === "chat-pty-a").props.hidden, false);
  assert.equal(nodes(h.value).filter((node) => node.type === "Terminal").length, 1);
  assert.equal(nodes(h.value).filter((node) => node.type === "Composer").length, 1);
  const chat = nodes(h.value).find((node) => node.type === "Conversation");
  assert.equal(chat.props.supported, false);
  assert.equal(chat.props.context.projectId, "p");
  assert.equal(chat.props.context.worktreeId, "wt");
  assert.equal(saved[0].view, "chat");
  model.device.capabilities = ["terminal.transcript"];
  h.render();
  assert.equal(nodes(h.value).find((node) => node.type === "Conversation").props.supported, true);
  h.dispose();
});

test("old host explains update/reconnect, sends no unsupported request, and loads after capability arrives", async () => {
  const h = hookHarness(), calls = [];
  const stream = { subscribe: () => () => {} };
  let supported = false, reconnected = 0;
  const { Conversation } = loadModule("Conversation.tsx", {
    ...conversationDeps, react: h.react, "./ConversationCodeBlock": { ConversationCodeBlock: "CodeBlock" },
  }, { ...noTimers, document: { visibilityState: "visible", addEventListener() {}, removeEventListener() {} } });
  h.mount(() => Conversation({ sessionId: "pty-a", context: { projectId: "p" }, supported, active: true, chatSize: 15,
    t: translator("zh-CN"), onReconnect: () => reconnected++, onTerminal() {}, stream,
    run: async (kind, payload) => {
      calls.push({ kind, payload });
      return { available: true, cliSessionId: "cli-a", start: 0, total: 2,
        messages: [{ id: "cli-a:0", role: "user", text: "Question" }, { id: "cli-a:1", role: "assistant", text: "Answer" }] };
    },
  }));
  await h.settle();
  assert.equal(calls.length, 0);
  assert.match(textContent(h.value), /切换到标注「支持对话」的设备/);
  nodes(h.value).find((node) => node.type === "button" && textContent(node) === "重新连接").props.onClick();
  assert.equal(reconnected, 1);
  supported = true; h.render(); await h.settle();
  assert.equal(calls.length, 1);
  assert.equal(calls[0].kind, "terminal.transcript");
  assert.equal(calls[0].payload.sessionId, "pty-a");
  assert.equal(calls[0].payload.includeDetails, true);
  const turn = nodes(h.value).find((node) => (node.type?.name ?? node.type?.type?.name) === "TurnView").props.turn;
  assert.equal(turn.prompt.text, "Question");
  assert.equal(turn.answer.text, "Answer");
  h.dispose();
});

test("Markdown renders headings, lists, tables and escaped code with bilingual controls", () => {
  const codeBlock = loadModule("ConversationCodeBlock.tsx", { "./i18n": { translator } });
  const { Message } = loadModule("Conversation.tsx", {
    ...conversationDeps, "./ConversationCodeBlock": codeBlock,
  }, {}, ["Message"]);
  for (const language of ["zh-CN", "en-US"]) {
    const t = translator(language);
    const html = renderToStaticMarkup(React.createElement(Message, { t, message: {
      id: "m", role: "assistant", text: "## Answer\n\n- One\n- Two\n\n| Key | Value |\n| --- | --- |\n| a | b |\n\n```powershell\n<script>alert('x')</script>\n```\n\n[unsafe](javascript:alert)\n",
    } }));
    assert.match(html, /<h2>Answer<\/h2>/);
    assert.match(html, /<li>One<\/li>/);
    assert.match(html, /<table>/);
    assert.match(html, /powershell/);
    assert.ok(html.includes(t("copyCode")));
    assert.ok(html.includes(t("collapseCode")));
    assert.ok(html.includes("&lt;script&gt;"));
    assert.ok(!html.includes("<script>"));
    assert.ok(!html.includes('href="javascript:'));
  }
  const message = { id: "m", role: "assistant", text: "```ts\ncode();\n```" };
  const before = nodes(Message({ t: translator("en-US"), message })).find((node) => node.type === Markdown);
  const after = nodes(Message({ t: translator("en-US"), message: { ...message, text: `${message.text}\nmore text` } }))
    .find((node) => node.type === Markdown);
  assert.equal(before.props.components.pre, after.props.components.pre, "transcript refresh must not remount code blocks and lose folding state");
});

test("code folding preserves source and clipboard failure remains visible", async () => {
  const h = hookHarness(), copied = [];
  let fail = false;
  const { ConversationCodeBlock } = loadModule("ConversationCodeBlock.tsx", {
    react: { ...h.react, useContext: () => translator("en-US") }, "./i18n": { translator },
  }, {
    ...noTimers, navigator: { clipboard: { writeText: async (text) => { if (fail) throw Error("denied"); copied.push(text); } } },
  });
  const source = "  indented();\n\tsecond();\n";
  h.mount(() => ConversationCodeBlock({ children: React.createElement("code", { className: "language-ts" }, source) }));
  const button = (label) => nodes(h.value).find((node) => node.props["aria-label"] === label);
  button("Collapse code").props.onClick(); h.render();
  assert.equal(nodes(h.value).find((node) => node.type === "pre").props.hidden, true);
  button("Copy code").props.onClick(); await h.settle();
  assert.deepEqual(copied, [source]);
  assert.ok(button("Copied"));
  button("Expand code").props.onClick(); h.render();
  assert.equal(nodes(h.value).find((node) => node.type === "pre").props.hidden, false);
  fail = true; button("Copied").props.onClick(); await h.settle();
  assert.match(textContent(h.value), /Copy failed/);
  h.dispose();
});

test("SessionView caches uploaded image previews and forwards canReadAttachment and lastSentAt", async () => {
  const h = hookHarness();
  const { SessionView } = loadModule("SessionView.tsx", {
    react: { ...h.react, lazy: () => "Conversation" }, "react-dom": { flushSync: (run) => run() },
    "./Terminal": { Terminal: "Terminal" }, "./Composer": { Composer: "Composer", MAX_ATTACHMENT_BYTES: 20 * 1024 * 1024 },
    "./KeyBar": { KeyBar: "KeyBar" }, "./SessionHeader": { SessionHeader: "Header" },
    "./Dock": { DockStatus: "Dock", TerminalCompactBar: "CompactBar" },
    "./ModelControls": { ModelControls: "ModelControls" },
    "./TaskDrawer": { TaskDrawer: "TaskDrawer", TerminalTaskPill: "TerminalTaskPill" },
    "./AgentMascot": { AgentMascot: "AgentMascot" },
    "./useSessionModels": { useSessionModels: () => ({ supported: false, canListModels: false, effortSupported: false, canSwitchEffort: false, loading: false, switching: false, catalogAvailable: false, currentModel: "", currentEffort: "", models: [], availableEfforts: [], switchModel: async () => false, switchEffort: async () => false, refresh() {} }) },
    "./cliAdapters/index.ts": cliAdapters,
    "./protocol": { api: { uploadAttachment: async () => ({ uploadId: "u", fileName: "f", sizeBytes: 1 }) } },
    "./input": { isImageFile: (file) => Boolean(file?.type?.startsWith("image/") || /\.(png|jpe?g|webp|gif|bmp)$/i.test(file?.name ?? "")) },
    "./git": { gitKey: () => "git", useGit: () => ({ summary: null, refresh() {} }) }, "./format": format,
    "./attachments": attachments,
    "../../../src/shared/lib/webImageUpload": {
      prepareWebImage: async (file) => ({ fileName: file.name, dataBase64: "UklGRg==" }),
    },
    "./preferences": { resolved: (prefs) => ({ view: "chat", fontSize: 13, chatSize: 15, chatWidth: 840, keys: false, terminalSize: "auto", terminalComposerOpen: false, sidebarOpen: true, uiFont: "system", monoFont: "system", mascot: true, ...prefs }), TERMINAL_SIZES: { min: 9, max: 22 }, CHAT_WIDTHS: { min: 600, max: 1440, default: 840 } },
  }, noTimers);
  const model = {
    workspace: {
      terminals: [{ sessionId: "pty-a", projectId: "p", worktreeId: "wt" }],
      projects: [{ id: "p", name: "Project", source: "codex" }],
      worktrees: [{ id: "wt", name: "Branch" }],
    },
    states: { "pty-a": { status: "running" } },
    link: "open",
    device: { status: "online", capabilities: ["terminal.transcript", "terminal.read_attachment"] },
    user: { id: "u" },
    deviceId: "host",
    reconnect() {},
    run: async (kind) => ({
      delivery: "browser_paste",
      sessionId: "pty-a",
      pasteText: kind === "terminal.attach_image" ? "'C:\\Users\\1\\.cli-manager\\attachments\\cached-upload.png'" : "",
    }),
  };
  h.mount(() => SessionView({ id: "pty-a", active: true, model, prefs: { view: "chat" }, setPrefs() {}, t: translator("zh-CN") }));
  const chat = () => nodes(h.value).find((node) => node.type === "Conversation").props;
  const composer = () => nodes(h.value).find((node) => node.type === "Composer").props;
  const terminal = nodes(h.value).find((node) => node.type === "Terminal");
  let nextAccept = false;
  terminal.props.ref.current = { message: async () => nextAccept, focus() {}, leaveDirect() {}, command: () => true, key: () => true, toggleSizeOwner() {} };

  assert.equal(chat().canReadAttachment, true);
  assert.equal(chat().lastSentAt, 0);
  const pasteText = await composer().onImage({ name: "cached-upload.png", type: "image/png" });
  assert.equal(pasteText, "'C:\\Users\\1\\.cli-manager\\attachments\\cached-upload.png'");
  assert.equal(attachments.getAttachmentPreview("cached-upload.png"), "data:image/png;base64,UklGRg==");

  assert.equal(await composer().onSend("nope"), false);
  h.render();
  assert.equal(chat().lastSentAt, 0, "failed send must not trigger awaiting state");

  nextAccept = true;
  assert.equal(await composer().onSend("hello"), true);
  h.render();
  assert.ok(chat().lastSentAt > 0);
  h.dispose();
});

test("Conversation and UserBubble render AGY attachment thumbnails, lightbox and fallback pills without leaking raw paths", async () => {
  const h = hookHarness();
  const readCalls = [];
  const previewed = [];
  const { UserBubble } = loadModule("Conversation.tsx", {
    ...conversationDeps, react: h.react, "./ConversationCodeBlock": { ConversationCodeBlock: "CodeBlock" },
  }, noTimers, ["UserBubble"]);
  const message = {
    id: "cli-img:0",
    role: "user",
    text: "'C:\\Users\\1\\.cli-manager\\attachments\\live-shot.png' 'C:\\Users\\1\\.cli-manager\\attachments\\expired-shot.png'\nCheck both images",
  };
  const run = async (kind, payload) => {
    if (kind === "terminal.read_attachment") {
      readCalls.push(payload.fileName);
      if (payload.fileName === "live-shot.png") {
        return { dataBase64: "iVBORw0=", mimeType: "image/png", sizeBytes: 4 };
      }
      throw new Error("attachment_expired");
    }
    return null;
  };
  h.mount(() => UserBubble({
    message, canReadAttachment: true, run, scope: "u:d", onPreview: (img) => previewed.push(img), t: translator("en-US"),
  }));
  await h.settle();

  const bubble = () => nodes(h.value).find((node) => node.props?.className === "tap-bubble");
  const renderedText = textContent(bubble());
  assert.ok(renderedText.includes("Check both images"));
  assert.ok(!renderedText.includes("C:\\Users\\1"), "raw host paths must never appear in the prompt bubble");
  assert.deepEqual(readCalls.sort(), ["expired-shot.png", "live-shot.png"]);

  const thumb = nodes(bubble()).find((node) => node.props?.className === "tap-user-thumb");
  const pill = nodes(bubble()).find((node) => node.props?.className === "tap-attachment-pill");
  assert.ok(thumb, "available attachment renders clickable thumbnail");
  assert.equal(nodes(thumb).find((node) => node.type === "img").props.src, "data:image/png;base64,iVBORw0=");
  assert.ok(pill, "expired attachment falls back to clean filename pill");
  assert.equal(textContent(pill), "expired-shot.png");

  thumb.props.onClick();
  assert.deepEqual(JSON.parse(JSON.stringify(previewed)), [{
    src: "data:image/png;base64,iVBORw0=", alt: "live-shot.png", fileName: "live-shot.png",
  }]);
  h.dispose();

  // Verify Conversation wires preview state into ImageLightbox cleanly.
  const ch = hookHarness();
  const stream = { subscribe: () => () => {} };
  const { Conversation } = loadModule("Conversation.tsx", {
    ...conversationDeps, react: ch.react, "./ConversationCodeBlock": { ConversationCodeBlock: "CodeBlock" },
  }, { ...noTimers, document: { visibilityState: "visible", addEventListener() {}, removeEventListener() {} } });
  ch.mount(() => Conversation({
    sessionId: "pty-img", context: { projectId: "p" }, scope: "u:d", supported: true, canReadAttachment: true,
    active: true, chatSize: 15, t: translator("en-US"), onReconnect() {}, onTerminal() {}, stream,
    run: async (kind) => kind === "terminal.transcript"
      ? { available: true, cliSessionId: "cli-img", start: 0, total: 1, messages: [message] }
      : null,
  }));
  await ch.settle();
  const turnView = nodes(ch.value).find((node) => (node.type?.name ?? node.type?.type?.name) === "TurnView");
  assert.equal(turnView.props.canReadAttachment, true);
  turnView.props.onPreview({ src: "data:image/png;base64,iVBORw0=", alt: "live-shot.png", fileName: "live-shot.png" });
  ch.render();
  const lightbox = () => nodes(ch.value).find((node) => node.type === "ImageLightbox");
  assert.equal(lightbox().props.image.fileName, "live-shot.png");
  lightbox().props.onClose();
  ch.render();
  assert.equal(lightbox().props.image, null);
  ch.dispose();
});

test("Conversation and TurnView show live thinking indicator after send, update with active step and clear on answer or 15s idle timeout", async () => {
  for (const language of ["zh-CN", "en-US"]) {
    const h = hookHarness(), timers = new Map(), visibility = [], t = translator(language);
    let nextTimer = 0, now = 0, lastSentAt = 0;
    const stream = { subscribe: () => () => {} };
    let transcript = { available: true, cliSessionId: "cli-live", start: 0, total: 0, messages: [] };
    const { Conversation, TurnView } = loadModule("Conversation.tsx", {
      ...conversationDeps, react: h.react, "./ConversationCodeBlock": { ConversationCodeBlock: "CodeBlock" },
    }, {
      document: {
        visibilityState: "visible",
        addEventListener: (name, fn) => { if (name === "visibilitychange") visibility.push(fn); },
        removeEventListener() {},
      },
      setTimeout: (fn, delay) => { const id = ++nextTimer; timers.set(id, { at: now + delay, fn }); return id; },
      clearTimeout: (id) => timers.delete(id),
    }, ["TurnView"]);
    const advance = async (ms) => {
      const end = now + ms;
      for (;;) {
        const next = [...timers].filter(([, item]) => item.at <= end).sort((a, b) => a[1].at - b[1].at)[0];
        if (!next) break;
        now = next[1].at; timers.delete(next[0]); next[1].fn(); await h.settle();
      }
      now = end;
    };
    h.mount(() => Conversation({
      sessionId: "pty-live", context: { projectId: "p" }, scope: "u:d", supported: true,
      active: true, chatSize: 15, lastSentAt, t, onReconnect() {}, onTerminal() {}, stream,
      run: async () => transcript,
    }));
    await h.settle();
    assert.ok(nodes(h.value).some((node) => node.props?.className === "tap-chat-empty"));

    // Send before first message appears in transcript -> shows Thinking indicator instead of empty placeholder.
    lastSentAt = 1;
    h.render();
    const trailingLive = () => nodes(h.value).find((node) => typeof node.props?.className === "string" && node.props.className.includes("tap-turn-live"));
    assert.equal(textContent(trailingLive()), t("thinking"));
    assert.equal(nodes(h.value).some((node) => node.props?.className === "tap-chat-empty"), false);

    // Step appears without answer -> Conversation sets awaiting=true on the latest TurnView and TurnView renders active step summary.
    transcript = {
      available: true, cliSessionId: "cli-live", start: 0, total: 2,
      messages: [
        { id: "cli-live:0", role: "user", text: "Run tests" },
        { id: "cli-live:1", role: "assistant", text: "", parts: [
          { id: "p1", kind: "tool_call", callId: "c1", toolName: "Bash", text: JSON.stringify({ command: "npm test" }) },
        ] },
      ],
    };
    visibility.forEach((fn) => fn());
    await h.settle();
    const turnNode = () => nodes(h.value).find((node) => (node.type?.name ?? node.type?.type?.name) === "TurnView");
    assert.equal(trailingLive(), undefined, "no duplicate trailing indicator once new turn exists");
    assert.equal(turnNode().props.awaiting, true);

    const th = hookHarness();
    th.mount(() => TurnView(turnNode().props));
    const turnLive = nodes(th.value).find((node) => node.props?.className === "tap-turn-live");
    assert.equal(textContent(turnLive), `${t("toolBash")} · npm test`);
    th.dispose();

    // Final answer arrives -> clears awaiting state immediately.
    transcript = {
      available: true, cliSessionId: "cli-live", start: 0, total: 3,
      messages: [
        ...transcript.messages,
        { id: "cli-live:2", role: "assistant", text: "All tests pass." },
      ],
    };
    visibility.forEach((fn) => fn());
    await h.settle();
    assert.equal(turnNode().props.awaiting, false);
    assert.equal(trailingLive(), undefined);

    // New send followed by 15s idle clears awaiting indicator cleanly.
    lastSentAt = 2;
    h.render();
    assert.equal(textContent(trailingLive()), t("thinking"));
    await advance(14_999);
    assert.equal(textContent(trailingLive()), t("thinking"));
    await advance(1);
    assert.equal(trailingLive(), undefined);
    h.dispose();
  }
});

test("UserBubble quiet copy-prompt action copies cleaned prompt text in both locales", async () => {
  const copied = [];
  const globals = {
    ...noTimers,
    window: { isSecureContext: true },
    navigator: { clipboard: { writeText: async (text) => copied.push(text) } },
  };
  for (const language of ["zh-CN", "en-US"]) {
    const h = hookHarness(), t = translator(language);
    const { UserBubble } = loadModule("Conversation.tsx", {
      ...conversationDeps, react: h.react, "./ConversationCodeBlock": { ConversationCodeBlock: "CodeBlock" },
    }, globals, ["UserBubble"]);
    h.mount(() => UserBubble({
      message: { id: "u1", role: "user", text: "'C:\\Users\\1\\.cli-manager\\attachments\\shot.png'\nCheck this prompt" },
      t,
    }));
    const copyBtn = () => nodes(h.value).find((node) => node.props?.className === "tap-user-action");
    assert.equal(copyBtn().props["aria-label"], t("copyPrompt"));
    copyBtn().props.onClick();
    await h.settle();
    assert.equal(copied.at(-1), "Check this prompt");
    assert.equal(copyBtn().props["aria-label"], t("promptCopied"));
    h.dispose();
  }
});

test("ImageLightbox supports Escape, scrim click, close button and avoids dialog.showModal or inert", () => {
  const h = hookHarness(), listeners = new Map(), t = translator("zh-CN");
  let closed = 0;
  const doc = {
    activeElement: null,
    addEventListener: (type, fn) => listeners.set(type, fn),
    removeEventListener: (type) => listeners.delete(type),
  };
  const matchMedia = () => ({ matches: false });
  const overlayMod = loadModule("overlay.ts", { react: h.react }, { document: doc, matchMedia, HTMLElement: class {} });
  const { ImageLightbox } = loadModule("ImageLightbox.tsx", {
    react: h.react,
    "react-dom": { createPortal: (node) => node },
    "./overlay": overlayMod,
    "./viewport": { overlayHost: () => ({}) },
  }, { document: doc });
  h.mount(() => ImageLightbox({ image: { src: "data:image/png;base64,AA==", alt: "pic.png", fileName: "pic.png" }, onClose: () => { closed += 1; }, t }));
  assert.equal(nodes(h.value).some((node) => node.type === "dialog"), false);
  assert.equal(nodes(h.value).some((node) => Boolean(node.props?.inert)), false);
  const dialog = nodes(h.value).find((node) => node.props?.role === "dialog");
  assert.equal(dialog.props["aria-modal"], "true");
  assert.equal(textContent(nodes(dialog).find((node) => node.type === "figcaption")), "pic.png");

  nodes(h.value).find((node) => node.props?.className === "tap-lightbox-scrim").props.onClick();
  assert.equal(closed, 1);

  nodes(dialog).find((node) => node.props?.className === "tap-lightbox-close").props.onClick();
  assert.equal(closed, 2);

  let prevented = false;
  listeners.get("keydown")?.({ key: "Escape", defaultPrevented: false, isComposing: false, repeat: false, preventDefault() { prevented = true; } });
  assert.equal(prevented, true);
  assert.equal(closed, 3);
  h.dispose();
});

test("Conversation clears thinking immediately on interrupt or settled hostActivity and reports busy + runtime model", async () => {
  for (const language of ["zh-CN", "en-US"]) {
    const h = hookHarness(), timers = new Map(), streamListeners = new Set(), visibility = [];
    const t = translator(language);
    let nextTimer = 0, now = 1000, lastSentAt = 0, interruptedAt = 0, hostActivity = "idle";
    const busyEvents = [], runtimeModels = [];
    let transcript = { available: true, cliSessionId: "cli-int", start: 0, total: 0, messages: [] };
    const { Conversation, TurnView } = loadModule("Conversation.tsx", {
      ...conversationDeps, react: h.react, "./ConversationCodeBlock": { ConversationCodeBlock: "CodeBlock" },
    }, {
      Date: { now: () => now },
      document: {
        visibilityState: "visible",
        addEventListener: (_, fn) => visibility.push(fn),
        removeEventListener() {},
      },
      setTimeout: (fn, delay) => { const id = ++nextTimer; timers.set(id, { at: now + delay, fn }); return id; },
      clearTimeout: (id) => timers.delete(id),
    }, ["TurnView"]);

    h.mount(() => Conversation({
      sessionId: "pty-int", context: { projectId: "p" }, scope: "u:d", source: "codex",
      supported: true, active: true, chatSize: 15, t,
      hostActivity, lastSentAt, interruptedAt,
      onBusyChange: (busy) => busyEvents.push(busy),
      onRuntimeModelChange: (info) => runtimeModels.push(info),
      onReconnect() {}, onTerminal() {},
      stream: { subscribe: (_, fn) => { streamListeners.add(fn); return () => streamListeners.delete(fn); } },
      run: async () => transcript,
    }));
    await h.settle();

    const trailing = () => nodes(h.value).find((node) => node.props?.className === "tap-turn-live is-trailing");
    const turnNode = () => nodes(h.value).find((node) => (node.type?.name ?? node.type?.type?.name) === "TurnView");

    // User sends prompt -> thinking + busy=true.
    lastSentAt = 1;
    h.render();
    assert.ok(trailing(), "shows thinking after send");
    assert.equal(busyEvents.at(-1), true);

    // User clicks Interrupt -> thinking clears IMMEDIATELY and busy drops to false.
    interruptedAt = 2;
    h.render();
    assert.equal(trailing(), undefined, "interruptedAt must clear thinking immediately");
    assert.equal(busyEvents.at(-1), false);

    // Stray PTY stream echo within 2.5s window must NOT revive flowing/thinking.
    now += 500;
    streamListeners.forEach((fn) => fn());
    await h.settle();
    assert.equal(busyEvents.at(-1), false);

    // Transcript arrives with prompt + assistant model + Codex <turn_aborted> -> renders subtle interrupted pill.
    transcript = {
      available: true, cliSessionId: "cli-int", start: 0, total: 3,
      messages: [
        { id: "cli-int:0", role: "user", text: "refactor api" },
        { id: "cli-int:1", role: "assistant", text: "", model: "gpt-5.4(high)", parts: [{ id: "r1", kind: "reasoning", text: "planning" }] },
        { id: "cli-int:2", role: "user", text: "<turn_aborted>cancelled</turn_aborted>" },
      ],
    };
    visibility.forEach((fn) => fn());
    await h.settle();
    assert.deepEqual(JSON.parse(JSON.stringify(runtimeModels.at(-1))), { model: "gpt-5.4", effort: "high" });
    assert.equal(nodes(h.value).filter((node) => (node.type?.name ?? node.type?.type?.name) === "TurnView").length, 1);

    const th = hookHarness();
    th.mount(() => TurnView(turnNode().props));
    const pill = nodes(th.value).find((node) => node.props?.className === "tap-turn-interrupted");
    assert.ok(pill);
    assert.equal(textContent(pill), t("interruptedByUser"));
    assert.equal(nodes(th.value).find((node) => node.props?.className === "tap-turn-live"), undefined);
    th.dispose();

    // New send AFTER an interrupted turn resumes trailing thinking until hostActivity settles to "done".
    lastSentAt = 3;
    h.render();
    assert.ok(trailing(), "sending after an interrupted turn still shows trailing thinking");
    assert.equal(busyEvents.at(-1), true);
    hostActivity = "done";
    h.render();
    assert.equal(trailing(), undefined, "hostActivity=done clears awaiting/thinking immediately");
    assert.equal(busyEvents.at(-1), false);
    h.dispose();
  }
});

test("UserBubble renders non-image attachments as file pills without calling terminal.read_attachment", async () => {
  const h = hookHarness();
  let readCalls = 0;
  const { UserBubble } = loadModule("Conversation.tsx", {
    ...conversationDeps, react: h.react, "./ConversationCodeBlock": { ConversationCodeBlock: "CodeBlock" },
  }, noTimers, ["UserBubble"]);
  h.mount(() => UserBubble({
    message: {
      id: "u-file",
      role: "user",
      text: "'C:\\Users\\1\\.cli-manager\\attachments\\architecture.pdf'\nSummarize this file",
    },
    canReadAttachment: true,
    run: async () => { readCalls += 1; return null; },
    t: translator("zh-CN"),
  }));
  await h.settle();
  assert.equal(readCalls, 0);
  const bubble = nodes(h.value).find((node) => node.props?.className === "tap-bubble");
  const pill = nodes(bubble).find((node) => node.props?.className === "tap-attachment-pill is-file");
  assert.ok(pill);
  assert.equal(textContent(pill), "architecture.pdf");
  assert.equal(textContent(bubble).includes("C:\\Users\\1"), false);
  h.dispose();
});

test("SessionView routes general files via uploadAttachment + terminal.attach_file and wires executing + modelControls", async () => {
  const h = hookHarness();
  const uploads = [], runs = [], sent = [], inputs = [];
  const { SessionView } = loadModule("SessionView.tsx", {
    react: { ...h.react, lazy: () => "Conversation" }, "react-dom": { flushSync: (run) => run() },
    "./Terminal": { Terminal: "Terminal" }, "./Composer": { Composer: "Composer", MAX_ATTACHMENT_BYTES: 20 * 1024 * 1024 },
    "./KeyBar": { KeyBar: "KeyBar" }, "./SessionHeader": { SessionHeader: "Header" },
    "./Dock": { DockStatus: "Dock", TerminalCompactBar: "CompactBar" },
    "./ModelControls": { ModelControls: "ModelControls" },
    "./TaskDrawer": { TaskDrawer: "TaskDrawer", TerminalTaskPill: "TerminalTaskPill" },
    "./AgentMascot": { AgentMascot: "AgentMascot" },
    "./useSessionModels": { useSessionModels: (opts) => ({ supported: true, opts }) },
    "./cliAdapters/index.ts": cliAdapters,
    "./protocol": {
      api: {
        uploadAttachment: async (deviceId, file) => {
          uploads.push({ deviceId, name: file.name });
          return { uploadId: "up-1", fileName: file.name, sizeBytes: file.size };
        },
      },
    },
    "./input": { isImageFile: (file) => Boolean(file?.type?.startsWith("image/") || /\.(png|jpe?g|webp|gif|bmp)$/i.test(file?.name ?? "")) },
    "./git": { gitKey: () => "git", useGit: () => ({ summary: null, refresh() {} }) }, "./format": format,
    "./attachments": attachments,
    "../../../src/shared/lib/webImageUpload": { prepareWebImage: async (f) => ({ fileName: f.name, dataBase64: "AA==" }) },
    "./preferences": { resolved: (prefs) => ({ view: "chat", fontSize: 13, chatSize: 15, chatWidth: 840, keys: false, terminalSize: "auto", terminalComposerOpen: false, sidebarOpen: true, uiFont: "system", monoFont: "system", mascot: true, ...prefs }), TERMINAL_SIZES: { min: 9, max: 22 }, CHAT_WIDTHS: { min: 600, max: 1440, default: 840 } },
  }, {
    ...noTimers,
    URL: { createObjectURL: (f) => `blob:${f.name}`, revokeObjectURL() {} },
  });

  const model = {
    workspace: {
      terminals: [{ sessionId: "pty-a", projectId: "p" }],
      projects: [{ id: "p", name: "Project", source: "claude" }],
      worktrees: [],
    },
    states: { "pty-a": { status: "running", activity: "running" } },
    link: "open",
    device: { status: "online", capabilities: ["terminal.transcript", "terminal.attach_file", "terminal.read_attachment"] },
    user: { id: "u" },
    deviceId: "host-1",
    reconnect() {},
    input: (id, bytes) => { inputs.push({ id, bytes }); return true; },
    run: async (kind, payload) => {
      runs.push({ kind, payload });
      return { delivery: "browser_paste", sessionId: "pty-a", pasteText: `'C:\\Users\\1\\.cli-manager\\attachments\\${payload.fileName}'` };
    },
  };
  h.mount(() => SessionView({ id: "pty-a", active: true, model, prefs: { view: "chat" }, setPrefs() {}, t: translator("zh-CN") }));
  const terminal = nodes(h.value).find((node) => node.type === "Terminal");
  const controlSent = [];
  terminal.props.ref.current = {
    message: async (text) => { sent.push(text); return true; },
    controlCommand: async (cmd) => { controlSent.push(cmd); return true; },
    focus() {}, leaveDirect() {}, command: () => true, key: () => true, toggleSizeOwner() {},
  };
  const composer = () => nodes(h.value).find((node) => node.type === "Composer").props;
  const chat = () => nodes(h.value).find((node) => node.type === "Conversation").props;

  // executing reflects host activity="running", interrupt sends Claude Esc and bumps interruptedAt.
  assert.equal(composer().executing, true);
  assert.ok(composer().modelControls);
  assert.equal(chat().interruptedAt, 0);
  composer().onInterrupt();
  h.render();
  assert.deepEqual(inputs, [{ id: "pty-a", bytes: "\x1b" }]);
  assert.ok(chat().interruptedAt > 0);

  // Switching model via useSessionModels onSwitchCommand uses line-isolated controlCommand and does NOT bump lastSentAt.
  const sentAtBeforeModel = chat().lastSentAt;
  assert.equal(await composer().modelControls.props.models.opts.onSwitchCommand("/model claude-opus-4-1"), true);
  h.render();
  assert.equal(controlSent.at(-1), "/model claude-opus-4-1");
  assert.equal(sent.length, 0);
  assert.equal(chat().lastSentAt, sentAtBeforeModel);

  // General file upload goes through api.uploadAttachment + terminal.attach_file.
  const pdfToken = await composer().onFile({ name: "notes.pdf", type: "application/pdf", size: 2048 });
  assert.equal(pdfToken, "'C:\\Users\\1\\.cli-manager\\attachments\\notes.pdf'");
  assert.deepEqual(uploads, [{ deviceId: "host-1", name: "notes.pdf" }]);
  assert.deepEqual(JSON.parse(JSON.stringify(runs.at(-1))), { kind: "terminal.attach_file", payload: { sessionId: "pty-a", uploadId: "up-1", fileName: "notes.pdf" } });

  // Old host without terminal.attach_file rejects non-image cleanly with upgrade code.
  model.device.capabilities = ["terminal.transcript"];
  h.render();
  await assert.rejects(() => composer().onFile({ name: "notes.pdf", type: "application/pdf", size: 100 }), /file_upload_upgrade_required/);
  h.dispose();
});

test("brand-new or idle session startup PTY output does not trigger false busy/Stop state", async () => {
  const h = hookHarness(), streamListeners = new Set(), busyEvents = [];
  const { Conversation } = loadModule("Conversation.tsx", {
    ...conversationDeps, react: h.react, "./ConversationCodeBlock": { ConversationCodeBlock: "CodeBlock" },
  }, {
    ...noTimers,
    document: { visibilityState: "visible", addEventListener() {}, removeEventListener() {} },
  });
  h.mount(() => Conversation({
    sessionId: "pty-new", context: { projectId: "p" }, scope: "u:d", source: "codex",
    hostActivity: "idle", supported: true, active: true, chatSize: 15, t: translator("zh-CN"),
    onBusyChange: (busy) => busyEvents.push(busy),
    onReconnect() {}, onTerminal() {},
    stream: { subscribe: (_, fn) => { streamListeners.add(fn); return () => streamListeners.delete(fn); } },
    run: async () => ({ available: true, cliSessionId: "", start: 0, total: 0, messages: [] }),
  }));
  await h.settle();
  // Startup banner / resize frames arrive while turns=[] -> busy MUST stay false.
  streamListeners.forEach((fn) => fn());
  await h.settle();
  assert.equal(busyEvents.some(Boolean), false, "startup PTY frames must never enable stop button");
  h.dispose();
});

test("SessionHeader renders same-project new session menu item in both locales", () => {
  for (const language of ["zh-CN", "en-US"]) {
    const h = hookHarness(), t = translator(language);
    let created = 0;
    const { SessionHeader } = loadModule("SessionHeader.tsx", {
      react: h.react, "./AgentIcon": { AgentIcon: "AgentIcon" }, "./Menu": { Menu: "Menu" },
      "./preferences": { TERMINAL_SIZES: { min: 9, max: 22 } }, "./format": format,
    });
    h.mount(() => SessionHeader({
      sessionId: "pty-1", active: true, title: "S1", project: "P1", agent: "claude",
      status: "running", linkOk: true, view: "chat", size: "80x24", phone: false, fontSize: 13,
      onFontSize() {}, onView() {}, onDrawer() {}, onPanel() {},
      onNewProjectSession: () => { created += 1; },
      onNewSession() {}, onSettings() {}, onEnd() {}, t,
    }));
    const item = nodes(h.value).find((n) => n.props?.role === "menuitem" && textContent(n) === t("newProjectSession"));
    assert.ok(item);
    item.props.onClick();
    assert.equal(created, 1);
    h.dispose();
  }
});

test("SessionView Stop immediately clears stuck running executing state, unlocks ModelControls, and re-arms cleanly", async () => {
  const h = hookHarness();
  let now = 10_000, acceptSend = true;
  const { SessionView } = loadModule("SessionView.tsx", {
    react: { ...h.react, lazy: () => "Conversation" }, "react-dom": { flushSync: (run) => run() },
    "./Terminal": { Terminal: "Terminal" }, "./Composer": { Composer: "Composer", MAX_ATTACHMENT_BYTES: 20 * 1024 * 1024 },
    "./KeyBar": { KeyBar: "KeyBar" }, "./SessionHeader": { SessionHeader: "Header" },
    "./Dock": { DockStatus: "Dock", TerminalCompactBar: "CompactBar" },
    "./ModelControls": { ModelControls: "ModelControls" },
    "./TaskDrawer": { TaskDrawer: "TaskDrawer", TerminalTaskPill: "TerminalTaskPill" },
    "./AgentMascot": { AgentMascot: "AgentMascot" },
    "./useSessionModels": { useSessionModels: (opts) => ({ supported: true, opts }) },
    "./cliAdapters/index.ts": cliAdapters,
    "./protocol": { api: { uploadAttachment: async () => ({ uploadId: "u", fileName: "f", sizeBytes: 1 }) } },
    "./input": { isImageFile: () => false },
    "./git": { gitKey: () => "git", useGit: () => ({ summary: null, refresh() {} }) }, "./format": format,
    "./attachments": attachments,
    "../../../src/shared/lib/webImageUpload": {},
    "./preferences": { resolved: (prefs) => ({ view: "chat", fontSize: 13, chatSize: 15, chatWidth: 840, keys: false, terminalSize: "auto", terminalComposerOpen: false, sidebarOpen: true, uiFont: "system", monoFont: "system", mascot: true, ...prefs }), TERMINAL_SIZES: { min: 9, max: 22 }, CHAT_WIDTHS: { min: 600, max: 1440, default: 840 } },
  }, { ...noTimers, Date: { now: () => now } });

  const model = {
    workspace: {
      terminals: [{ sessionId: "pty-a", projectId: "p" }],
      projects: [{ id: "p", name: "Project", source: "claude" }],
      worktrees: [],
    },
    states: { "pty-a": { status: "running", activity: "running" } },
    link: "open",
    device: { status: "online", capabilities: ["terminal.transcript"] },
    user: { id: "u" },
    deviceId: "host-1",
    reconnect() {},
    input: () => true,
    run: async () => ({}),
  };
  h.mount(() => SessionView({ id: "pty-a", active: true, model, prefs: { view: "chat" }, setPrefs() {}, t: translator("zh-CN") }));
  const terminal = nodes(h.value).find((node) => node.type === "Terminal");
  terminal.props.ref.current = { message: async () => acceptSend, focus() {}, leaveDirect() {}, command: () => true, key: () => true, toggleSizeOwner() {} };
  const composer = () => nodes(h.value).find((node) => node.type === "Composer").props;
  const chat = () => nodes(h.value).find((node) => node.type === "Conversation").props;

  assert.equal(composer().executing, true);
  assert.equal(composer().modelControls.props.executing, true);
  assert.equal(chat().hostActivity, "running");

  // Stop immediately clears executing & unlocks ModelControls even while host activity stays stuck at "running".
  composer().onInterrupt();
  h.render();
  assert.equal(composer().executing, false);
  assert.equal(composer().modelControls.props.executing, false);
  assert.equal(chat().hostActivity, "idle");

  // Failed send does not re-arm; accepted onSend re-arms immediately.
  acceptSend = false;
  assert.equal(await composer().onSend("retry"), false);
  h.render();
  assert.equal(composer().executing, false);

  acceptSend = true;
  assert.equal(await composer().onSend("real prompt"), true);
  h.render();
  assert.equal(composer().executing, true);
  assert.equal(composer().modelControls.props.executing, true);
  assert.equal(chat().hostActivity, "running");

  // Stop -> idle -> fresh running transition re-arms cleanly.
  composer().onInterrupt();
  h.render();
  assert.equal(composer().executing, false);
  model.states["pty-a"].activity = "idle";
  h.render();
  assert.equal(composer().executing, false);
  model.states["pty-a"].activity = "running";
  h.render();
  assert.equal(composer().executing, true);
  assert.equal(composer().modelControls.props.executing, true);
  h.dispose();
});

test("SessionView suppresses spurious running activity during local model-command guard window", async () => {
  const h = hookHarness();
  let now = 20_000;
  const { SessionView } = loadModule("SessionView.tsx", {
    react: { ...h.react, lazy: () => "Conversation" }, "react-dom": { flushSync: (run) => run() },
    "./Terminal": { Terminal: "Terminal" }, "./Composer": { Composer: "Composer", MAX_ATTACHMENT_BYTES: 20 * 1024 * 1024 },
    "./KeyBar": { KeyBar: "KeyBar" }, "./SessionHeader": { SessionHeader: "Header" },
    "./Dock": { DockStatus: "Dock", TerminalCompactBar: "CompactBar" },
    "./ModelControls": { ModelControls: "ModelControls" },
    "./TaskDrawer": { TaskDrawer: "TaskDrawer", TerminalTaskPill: "TerminalTaskPill" },
    "./AgentMascot": { AgentMascot: "AgentMascot" },
    "./useSessionModels": { useSessionModels: (opts) => ({ supported: true, opts }) },
    "./cliAdapters/index.ts": cliAdapters,
    "./protocol": { api: { uploadAttachment: async () => ({ uploadId: "u", fileName: "f", sizeBytes: 1 }) } },
    "./input": { isImageFile: () => false },
    "./git": { gitKey: () => "git", useGit: () => ({ summary: null, refresh() {} }) }, "./format": format,
    "./attachments": attachments,
    "../../../src/shared/lib/webImageUpload": {},
    "./preferences": { resolved: (prefs) => ({ view: "chat", fontSize: 13, chatSize: 15, chatWidth: 840, keys: false, terminalSize: "auto", terminalComposerOpen: false, sidebarOpen: true, uiFont: "system", monoFont: "system", mascot: true, ...prefs }), TERMINAL_SIZES: { min: 9, max: 22 }, CHAT_WIDTHS: { min: 600, max: 1440, default: 840 } },
  }, { ...noTimers, Date: { now: () => now } });

  const model = {
    workspace: {
      terminals: [{ sessionId: "pty-a", projectId: "p" }],
      projects: [{ id: "p", name: "Project", source: "claude" }],
      worktrees: [],
    },
    states: { "pty-a": { status: "running", activity: "idle" } },
    link: "open",
    device: { status: "online", capabilities: ["terminal.transcript"] },
    user: { id: "u" },
    deviceId: "host-1",
    reconnect() {},
    input: () => true,
    run: async () => ({}),
  };
  h.mount(() => SessionView({ id: "pty-a", active: true, model, prefs: { view: "chat" }, setPrefs() {}, t: translator("en-US") }));
  const terminal = nodes(h.value).find((node) => node.type === "Terminal");
  terminal.props.ref.current = { message: async () => true, focus() {}, leaveDirect() {}, command: () => true, key: () => true, toggleSizeOwner() {} };
  const composer = () => nodes(h.value).find((node) => node.type === "Composer").props;
  const chat = () => nodes(h.value).find((node) => node.type === "Conversation").props;

  // Switching model sets the 8s guard; an older host's spurious UserPromptSubmit running event is suppressed.
  assert.equal(await composer().modelControls.props.models.opts.onSwitchCommand("/model claude-opus-4-1"), true);
  now += 500;
  model.states["pty-a"].activity = "running";
  h.render();
  assert.equal(composer().executing, false);
  assert.equal(composer().modelControls.props.executing, false);
  assert.equal(chat().hostActivity, "idle");

  // Once a real user prompt is sent, the guard clears and running activates normally.
  assert.equal(await composer().onSend("hello"), true);
  h.render();
  assert.equal(composer().executing, true);
  assert.equal(chat().hostActivity, "running");

  // After returning to idle and guard expiry, a fresh running transition activates normally.
  model.states["pty-a"].activity = "idle";
  h.render();
  now += 9000;
  model.states["pty-a"].activity = "running";
  h.render();
  assert.equal(composer().executing, true);
  assert.equal(chat().hostActivity, "running");
  h.dispose();
});

test("SessionView prefers session.cliTool over null project.source so manually launched Claude/Codex get Esc interrupt, models, and skills", () => {
  const h = hookHarness();
  const inputs = [];
  const { SessionView } = loadModule("SessionView.tsx", {
    react: { ...h.react, lazy: () => "Conversation" }, "react-dom": { flushSync: (run) => run() },
    "./Terminal": { Terminal: "Terminal" }, "./Composer": { Composer: "Composer", MAX_ATTACHMENT_BYTES: 20 * 1024 * 1024 },
    "./KeyBar": { KeyBar: "KeyBar" }, "./SessionHeader": { SessionHeader: "Header" },
    "./Dock": { DockStatus: "Dock", TerminalCompactBar: "CompactBar" },
    "./ModelControls": { ModelControls: "ModelControls" },
    "./TaskDrawer": { TaskDrawer: "TaskDrawer", TerminalTaskPill: "TerminalTaskPill" },
    "./AgentMascot": { AgentMascot: "AgentMascot" },
    "./useSessionModels": { useSessionModels: (opts) => ({ supported: Boolean(opts.source), opts }) },
    "./cliAdapters/index.ts": cliAdapters,
    "./protocol": { api: { uploadAttachment: async () => ({ uploadId: "u", fileName: "f", sizeBytes: 1 }) } },
    "./input": { isImageFile: () => false },
    "./git": { gitKey: () => "git", useGit: () => ({ summary: null, refresh() {} }) }, "./format": format,
    "./attachments": attachments,
    "../../../src/shared/lib/webImageUpload": {},
    "./preferences": { resolved: (prefs) => ({ view: "chat", fontSize: 13, chatSize: 15, chatWidth: 840, keys: false, terminalSize: "auto", terminalComposerOpen: false, sidebarOpen: true, uiFont: "system", monoFont: "system", mascot: true, ...prefs }), TERMINAL_SIZES: { min: 9, max: 22 }, CHAT_WIDTHS: { min: 600, max: 1440, default: 840 } },
  }, noTimers);

  const model = {
    workspace: {
      terminals: [{ sessionId: "pty-manual", projectId: "p-generic", cliTool: "codex" }],
      projects: [{ id: "p-generic", name: "Generic Shell", source: null }],
      worktrees: [],
    },
    states: { "pty-manual": { status: "running", activity: "running" } },
    link: "open",
    device: { status: "online", capabilities: ["terminal.transcript", "terminal.models", "terminal.skills"] },
    user: { id: "u" },
    deviceId: "host-1",
    reconnect() {},
    input: (id, bytes) => { inputs.push({ id, bytes }); return true; },
    run: async () => ({}),
  };

  h.mount(() => SessionView({ id: "pty-manual", active: true, model, prefs: { view: "chat" }, setPrefs() {}, t: translator("en-US") }));
  const composer = nodes(h.value).find((node) => node.type === "Composer").props;
  const header = nodes(h.value).find((node) => node.type === "Header").props;
  const chat = nodes(h.value).find((node) => node.type === "Conversation").props;

  assert.equal(header.agent, "codex");
  assert.equal(header.source, "codex");
  assert.equal(chat.source, "codex");
  assert.equal(composer.completion.enabled, true);
  assert.equal(composer.completion.source, "codex");
  assert.equal(composer.modelControls.props.models.opts.source, "codex");

  // Interrupt sends Esc (\x1b) instead of generic Ctrl+C (\x03).
  composer.onInterrupt();
  assert.deepEqual(inputs, [{ id: "pty-manual", bytes: "\x1b" }]);
  h.dispose();
});

test("SessionView wires AgentMascot mood, TaskDrawer perch handoff, and mascot preference toggle", () => {
  const h = hookHarness();
  const { SessionView } = loadModule("SessionView.tsx", {
    react: { ...h.react, lazy: () => "Conversation" }, "react-dom": { flushSync: (run) => run() },
    "./Terminal": { Terminal: "Terminal" }, "./Composer": { Composer: "Composer", MAX_ATTACHMENT_BYTES: 20 * 1024 * 1024 },
    "./KeyBar": { KeyBar: "KeyBar" }, "./SessionHeader": { SessionHeader: "Header" },
    "./Dock": { DockStatus: "Dock", TerminalCompactBar: "CompactBar" },
    "./ModelControls": { ModelControls: "ModelControls" },
    "./TaskDrawer": { TaskDrawer: "TaskDrawer", TerminalTaskPill: "TerminalTaskPill" },
    "./AgentMascot": { AgentMascot: "AgentMascot" },
    "./useSessionModels": { useSessionModels: () => ({ supported: false, canListModels: false, effortSupported: false, canSwitchEffort: false, loading: false, switching: false, catalogAvailable: false, currentModel: "", currentEffort: "", models: [], availableEfforts: [], switchModel: async () => false, switchEffort: async () => false, refresh() {} }) },
    "./cliAdapters/index.ts": cliAdapters,
    "./protocol": { api: { uploadAttachment: async () => ({ uploadId: "u", fileName: "f", sizeBytes: 1 }) } },
    "./input": { isImageFile: () => false },
    "./git": { gitKey: () => "git", useGit: () => ({ summary: null, refresh() {} }) }, "./format": format,
    "./attachments": attachments,
    "../../../src/shared/lib/webImageUpload": {},
    "./preferences": { resolved: (prefs) => ({ view: "chat", fontSize: 13, chatSize: 15, chatWidth: 840, keys: false, terminalSize: "auto", terminalComposerOpen: false, sidebarOpen: true, uiFont: "system", monoFont: "system", mascot: true, ...prefs }), TERMINAL_SIZES: { min: 9, max: 22 }, CHAT_WIDTHS: { min: 600, max: 1440, default: 840 } },
  }, noTimers);

  const model = {
    workspace: {
      terminals: [{ sessionId: "pty-a", projectId: "p" }],
      projects: [{ id: "p", name: "Project", source: "claude" }],
      worktrees: [],
    },
    states: { "pty-a": { status: "running", activity: "idle" } },
    link: "open",
    device: { status: "online", capabilities: ["terminal.transcript"] },
    user: { id: "u" },
    deviceId: "host-1",
    reconnect() {},
    input: () => true,
    run: async () => ({}),
  };
  let prefs = { view: "chat", mascot: true };
  h.mount(() => SessionView({ id: "pty-a", active: true, model, prefs, setPrefs() {}, t: translator("en-US") }));
  const composer = () => nodes(h.value).find((n) => n.type === "Composer").props;
  const chat = () => nodes(h.value).find((n) => n.type === "Conversation").props;
  const dockMascot = () => nodes(h.value).find((n) => n.props?.className === "tap-dock-mascot");

  assert.equal(composer().mascot.type, "AgentMascot");
  assert.equal(composer().mascot.props.source, "claude");
  assert.equal(composer().mascot.props.mood, "idle");
  assert.equal(dockMascot(), undefined);

  // Executing switches mood to working.
  model.states["pty-a"].activity = "running";
  h.render();
  assert.equal(composer().mascot.props.mood, "working");

  // Presence of sessionTodos moves mascot onto TaskDrawer perch so it never collides with Composer.
  chat().onTodosChange({ items: [{ text: "Step 1", status: "in_progress" }], done: 0, total: 1 });
  h.render();
  assert.equal(composer().mascot, undefined);
  assert.ok(dockMascot());
  assert.equal(dockMascot().props.children.type, "AgentMascot");
  assert.equal(dockMascot().props.children.props.mood, "working");

  // Ended or offline puts mascot to sleep.
  model.states["pty-a"].status = "exited";
  h.render();
  assert.equal(dockMascot().props.children.props.mood, "sleeping");

  // Disabling mascot preference hides both composer and dock mascot.
  prefs = { view: "chat", mascot: false };
  h.render();
  assert.equal(composer().mascot, undefined);
  assert.equal(dockMascot(), undefined);
  h.dispose();
});

test("Message renders CJK punctuation-adjacent Markdown emphasis, strikethrough and safe literals", () => {
  const codeBlock = loadModule("ConversationCodeBlock.tsx", { "./i18n": { translator } });
  const { Message } = loadModule("Conversation.tsx", {
    ...conversationDeps, "./ConversationCodeBlock": codeBlock,
  }, {}, ["Message"]);
  const t = translator("zh-CN");
  const render = (text) => renderToStaticMarkup(React.createElement(Message, { t, message: { id: "m", role: "assistant", text } }));

  const docSample = render("**它用于交付留档和问题追溯，不应作为当前源码或当前安装版本的唯一依据。**其中部分职责与 `.refs/verification/` 重叠。");
  assert.match(docSample, /<strong>它用于交付留档和问题追溯，不应作为当前源码或当前安装版本的唯一依据。<\/strong>其中部分职责与 <code>\.refs\/verification\/<\/code> 重叠。/);

  assert.equal(
    render("**第一句。**这是**第二句。**结束"),
    '<article class="tap-message" data-anchor="m" data-find=""><p><strong>第一句。</strong>这是<strong>第二句。</strong>结束</p></article>',
  );
  assert.match(render("**（注意）**中文"), /<strong>（注意）<\/strong>中文/);
  assert.match(render("中文**“引号”**中文"), /中文<strong>“引号”<\/strong>中文/);
  assert.match(render("这是**`code`**后面"), /这是<strong><code>code<\/code><\/strong>后面/);
  assert.match(render("**标题：**说明"), /<strong>标题：<\/strong>说明/);
  assert.match(render("***重点！***继续"), /<em><strong>重点！<\/strong><\/em>继续/);
  assert.match(render("~~旧方案。~~新方案"), /<del>旧方案。<\/del>新方案/);

  // Escaped delimiters, inline code, spaced math/globs and single-tilde ranges must stay literal.
  assert.match(render("2 * 3 * 4"), /<p>2 \* 3 \* 4<\/p>/);
  assert.match(render("支持 *.ts 和 *.tsx 文件"), /<p>支持 \*\.ts 和 \*\.tsx 文件<\/p>/);
  assert.match(render(String.raw`\*\*字面量。\*\*文本`), /<p>\*\*字面量。\*\*文本<\/p>/);
  assert.match(render("`**不解析。**中文`"), /<code>\*\*不解析。\*\*中文<\/code>/);
  assert.match(render("~50ms ~100ms 1~2"), /<p>~50ms ~100ms 1~2<\/p>/);
});

test("TurnView and Conversation render chat-style AgentIcon avatar and agent bubble layout", async () => {
  const h = hookHarness();
  const { TurnView } = loadModule("Conversation.tsx", {
    ...conversationDeps, react: h.react, "./ConversationCodeBlock": { ConversationCodeBlock: "CodeBlock" },
  }, {}, ["TurnView"]);
  const [turn] = groupTurns([
    { id: "u1", role: "user", text: "Explain layout" },
    { id: "a1", role: "assistant", text: "Done.", model: "claude-sonnet-4-5" },
  ]);
  h.mount(() => TurnView({ turn, live: false, source: "claude", t: translator("zh-CN") }));
  const row = nodes(h.value).find((n) => n.props?.className === "tap-agent-row");
  assert.ok(row);
  const avatar = nodes(row).find((n) => typeof n.props?.className === "string" && n.props.className.includes("tap-agent-avatar"));
  assert.ok(avatar);
  const icon = nodes(avatar).find((n) => n.type === "AgentIcon");
  assert.equal(icon.props.source, "claude");
  assert.equal(textContent(nodes(row).find((n) => n.props?.className === "tap-agent-name")), "Claude Code");
  const bubble = nodes(row).find((n) => n.props?.className === "tap-agent-bubble");
  assert.ok(bubble);
  assert.equal(nodes(bubble).find((n) => n.type?.name === "Message").props.message.text, "Done.");
  h.dispose();

  // Trailing live state uses chat row with live avatar halo.
  const ch = hookHarness();
  const { Conversation } = loadModule("Conversation.tsx", {
    ...conversationDeps, react: ch.react, "./ConversationCodeBlock": { ConversationCodeBlock: "CodeBlock" },
  }, { ...noTimers, document: { visibilityState: "visible", addEventListener() {}, removeEventListener() {} } });
  ch.mount(() => Conversation({
    sessionId: "pty-chat", context: { projectId: "p" }, scope: "u:d", source: "codex",
    supported: true, active: true, chatSize: 15, lastSentAt: 1, t: translator("en-US"),
    onReconnect() {}, onTerminal() {}, stream: { subscribe: () => () => {} },
    run: async () => ({ available: true, cliSessionId: "cli-chat", start: 0, total: 0, messages: [] }),
  }));
  await ch.settle();
  const trailingRow = nodes(ch.value).find((n) => n.props?.className === "tap-agent-row is-trailing");
  assert.ok(trailingRow);
  const liveAvatar = nodes(trailingRow).find((n) => n.props?.className === "tap-agent-avatar is-live");
  assert.equal(nodes(liveAvatar).find((n) => n.type === "AgentIcon").props.source, "codex");
  assert.equal(textContent(nodes(trailingRow).find((n) => n.props?.className === "tap-agent-name")), "Codex");
  ch.dispose();

  // Reasoning inside live TurnView expands automatically and formats CJK Markdown inside .tap-reasoning-md.
  const rh = hookHarness();
  const codeBlock = loadModule("ConversationCodeBlock.tsx", { "./i18n": { translator } });
  const { TurnView: LiveTurnView } = loadModule("Conversation.tsx", {
    ...conversationDeps, react: rh.react, "./ConversationCodeBlock": codeBlock,
  }, {}, ["TurnView"]);
  const [liveTurn] = groupTurns([
    { id: "u2", role: "user", text: "Check reasoning" },
    { id: "a2", role: "assistant", text: "", parts: [{ id: "r1", kind: "reasoning", text: "**先核对目录。**然后检查测试" }] },
  ]);
  rh.mount(() => LiveTurnView({ turn: liveTurn, live: true, source: "claude", t: translator("zh-CN") }));
  const fold = nodes(rh.value).find((n) => n.props?.className === "tap-fold");
  const process = nodes(rh.value).find((n) => n.props?.className === "tap-process");
  assert.equal(fold.props["aria-expanded"], true);
  assert.equal(process.props.hidden, false);
  const activity = nodes(rh.value).find((n) => n.type === conversationDeps["./ConversationActivity"].ConversationActivity);
  assert.equal(activity.props.defaultOpen, false);
  const reasoningHtml = renderToStaticMarkup(activity.props.renderReasoning("**先核对目录。**然后检查测试"));
  assert.match(reasoningHtml, /<strong>先核对目录。<\/strong>然后检查测试/);
  rh.dispose();
});

test("Conversation renders left-edge chat width resize handle with drag, double-click, keyboard, and phone hide", async () => {
  const h = hookHarness();
  const previews = [], commits = [];
  const stream = { subscribe: () => () => {} };
  let phone = false, chatWidth = 840;
  const { Conversation } = loadModule("Conversation.tsx", {
    ...conversationDeps, react: h.react, "./ConversationCodeBlock": { ConversationCodeBlock: "CodeBlock" },
  }, {
    ...noTimers,
    requestAnimationFrame: (fn) => { fn(); return 1; },
    cancelAnimationFrame() {},
    document: { visibilityState: "visible", addEventListener() {}, removeEventListener() {} },
  });
  h.mount(() => Conversation({
    sessionId: "pty-w", context: { projectId: "p" }, scope: "u:d", source: "claude",
    supported: true, active: true, chatSize: 15, chatWidth, phone,
    onChatWidthPreview: (w) => previews.push(w),
    onChatWidthCommit: (w) => { chatWidth = w; commits.push(w); },
    t: translator("zh-CN"), onReconnect() {}, onTerminal() {},
    stream,
    run: async () => ({ available: true, cliSessionId: "cli-w", start: 0, total: 0, messages: [] }),
  }));
  await h.settle();

  const handle = () => nodes(h.value).find((n) => n.props?.role === "separator");
  assert.ok(handle());
  assert.equal(handle().props["aria-valuenow"], 840);
  const captured = [], released = [];
  handle().props.onPointerDown({
    button: 0, clientX: 200, pointerId: 7, preventDefault() {},
    currentTarget: { setPointerCapture: (id) => captured.push(id) },
  });
  h.render();
  assert.deepEqual(captured, [7]);
  assert.match(handle().props.className, /is-resizing/);
  // Moving left edge -50px increases symmetric column width by 100px (940px).
  handle().props.onPointerMove({ clientX: 150 });
  assert.equal(previews.at(-1), 940);
  handle().props.onPointerUp({
    pointerId: 7,
    currentTarget: { releasePointerCapture: (id) => released.push(id) },
  });
  h.render();
  assert.deepEqual(released, [7]);
  assert.equal(commits.at(-1), 940);

  // Keyboard Arrows and Home adjust and reset width.
  handle().props.onKeyDown({ key: "ArrowRight", preventDefault() {} });
  h.render();
  assert.equal(commits.at(-1), 900);
  handle().props.onKeyDown({ key: "ArrowLeft", preventDefault() {} });
  h.render();
  assert.equal(commits.at(-1), 940);
  handle().props.onKeyDown({ key: "Home", preventDefault() {} });
  h.render();
  assert.equal(commits.at(-1), 840);
  handle().props.onDoubleClick();
  h.render();
  assert.equal(commits.at(-1), 840);

  phone = true;
  h.render();
  assert.equal(handle(), undefined, "mobile viewport hides width resize handle");
  h.dispose();
});

test("Conversation extracts page.runtimeModel and preserves it across older pagination", async () => {
  const h = hookHarness();
  const seenModels = [];
  const stream = { subscribe: () => () => {} };
  let response = {
    available: true, cliSessionId: "cli-m", runtimeModel: "cc-ds/deepseek/deepseek-v4.1-flash(high)",
    start: 2, total: 4,
    messages: [{ id: "cli-m:2", role: "user", text: "hi" }],
  };
  const { Conversation } = loadModule("Conversation.tsx", {
    ...conversationDeps, react: h.react, "./ConversationCodeBlock": { ConversationCodeBlock: "CodeBlock" },
  }, { ...noTimers, document: { visibilityState: "visible", addEventListener() {}, removeEventListener() {} } });
  h.mount(() => Conversation({
    sessionId: "pty-m", context: { projectId: "p" }, scope: "u:d", source: "claude",
    supported: true, active: true, chatSize: 15, t: translator("zh-CN"),
    onRuntimeModelChange: (info) => seenModels.push(info),
    onReconnect() {}, onTerminal() {}, stream,
    run: async () => response,
  }));
  await h.settle();
  assert.deepEqual(seenModels.at(-1), { model: "cc-ds/deepseek/deepseek-v4.1-flash", effort: "high" });

  // Older page returns runtimeModel=undefined -> preserved instead of wiping active runtimeModel.
  response = { available: true, cliSessionId: "cli-m", start: 0, total: 4, messages: [{ id: "cli-m:0", role: "user", text: "old" }] };
  nodes(h.value).find((n) => n.type === "button" && textContent(n) === "读取更早的对话").props.onClick();
  await h.settle();
  assert.deepEqual(seenModels.at(-1), { model: "cc-ds/deepseek/deepseek-v4.1-flash", effort: "high" });
  h.dispose();
});

test("SessionView reconciles stale activity=running when transcript is idle and settles live runs without Stop hook", async () => {
  const h = hookHarness();
  let now = 30_000;
  const { SessionView } = loadModule("SessionView.tsx", {
    react: { ...h.react, lazy: () => "Conversation" }, "react-dom": { flushSync: (run) => run() },
    "./Terminal": { Terminal: "Terminal" }, "./Composer": { Composer: "Composer", MAX_ATTACHMENT_BYTES: 20 * 1024 * 1024 },
    "./KeyBar": { KeyBar: "KeyBar" }, "./SessionHeader": { SessionHeader: "Header" },
    "./Dock": { DockStatus: "Dock", TerminalCompactBar: "CompactBar" },
    "./ModelControls": { ModelControls: "ModelControls" },
    "./TaskDrawer": { TaskDrawer: "TaskDrawer", TerminalTaskPill: "TerminalTaskPill" },
    "./AgentMascot": { AgentMascot: "AgentMascot" },
    "./useSessionModels": { useSessionModels: (opts) => ({ supported: true, opts }) },
    "./cliAdapters/index.ts": cliAdapters,
    "./protocol": { api: { uploadAttachment: async () => ({ uploadId: "u", fileName: "f", sizeBytes: 1 }) } },
    "./input": { isImageFile: () => false },
    "./git": { gitKey: () => "git", useGit: () => ({ summary: null, refresh() {} }) }, "./format": format,
    "./attachments": attachments,
    "../../../src/shared/lib/webImageUpload": {},
    "./preferences": { resolved: (prefs) => ({ view: "chat", fontSize: 13, chatSize: 15, chatWidth: 840, keys: false, terminalSize: "auto", terminalComposerOpen: false, sidebarOpen: true, uiFont: "system", monoFont: "system", mascot: true, ...prefs }), TERMINAL_SIZES: { min: 9, max: 22 }, CHAT_WIDTHS: { min: 600, max: 1440, default: 840 } },
  }, { ...noTimers, Date: { now: () => now } });

  const model = {
    workspace: {
      terminals: [{ sessionId: "pty-r", projectId: "p" }],
      projects: [{ id: "p", name: "Project", source: "claude" }],
      worktrees: [],
    },
    // Session mounted with stale activity="running" while transcript already completed (turnState="idle", settledSeq=1).
    states: { "pty-r": { status: "running", activity: "running" } },
    link: "open", device: { status: "online", capabilities: ["terminal.transcript"] },
    user: { id: "u" }, deviceId: "host-1", reconnect() {}, input: () => true, run: async () => ({}),
  };
  h.mount(() => SessionView({ id: "pty-r", active: true, model, prefs: { view: "chat" }, setPrefs() {}, t: translator("zh-CN") }));
  nodes(h.value).find((n) => n.type === "Terminal").props.ref.current = {
    message: async () => true, focus() {}, leaveDirect() {}, command: () => true, key: () => true, toggleSizeOwner() {},
  };
  const composer = () => nodes(h.value).find((n) => n.type === "Composer").props;
  const chat = () => nodes(h.value).find((n) => n.type === "Conversation").props;

  assert.equal(composer().executing, true, "before transcript state loads, respects host running");
  chat().onTranscriptTurnState({ turnState: "idle", settledSeq: 1 });
  h.render();
  assert.equal(composer().executing, false, "idle transcript reconciles stale activity=running back to Send mode");
  assert.equal(composer().modelControls.props.executing, false);
  assert.equal(chat().hostActivity, "idle");

  // Sending a fresh prompt immediately activates executing=true even before transcript updates from settledSeq=1.
  await composer().onSend("next question");
  h.render();
  assert.equal(composer().executing, true);
  assert.equal(chat().hostActivity, "running");

  // Transcript enters running then settles to idle (settledSeq=2) even though Stop hook never cleared state.activity.
  chat().onTranscriptTurnState({ turnState: "running", settledSeq: 1 });
  h.render();
  assert.equal(composer().executing, true);
  chat().onTranscriptTurnState({ turnState: "idle", settledSeq: 2 });
  h.render();
  assert.equal(composer().executing, false, "settledSeq increment clears executing without waiting for Stop hook");
  assert.equal(composer().modelControls.props.executing, false);
  h.dispose();
});
