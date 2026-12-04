import assert from "node:assert/strict";
import { test } from "node:test";
import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { fill, translator } from "./i18n.ts";
import { groupTurns, stableTurns, mergeTranscript } from "./turns.ts";
import * as format from "./format.ts";
import * as tools from "./tools.ts";
import * as chatFind from "./chatFind.ts";
import * as rail from "./rail.ts";
import * as chatScroll from "./chatScroll.ts";
import * as attachments from "./attachments.ts";
import * as cliAdapters from "./cliAdapters/index.ts";
import { hookHarness, loadModule, nodes, textContent } from "../tests/reactHarness.mjs";

const sampleTodos = {
  items: [
    { text: "Parse transcript", status: "completed" },
    { text: "Style task drawer", status: "in_progress" },
    { text: "Run checks", status: "pending" },
    { text: "Wait on host", status: "blocked" },
  ],
  done: 1,
  total: 4,
  current: { text: "Style task drawer", status: "in_progress" },
};

test("TaskDrawer renders collapsed summary, progress meter, open state, status classes and toggle in zh-CN and en-US", () => {
  for (const language of ["zh-CN", "en-US"]) {
    const h = hookHarness();
    const t = translator(language);
    const { TaskDrawer } = loadModule("TaskDrawer.tsx", {
      react: h.react,
      "./i18n": { fill },
    });
    let open = false;
    let toggles = 0;
    h.mount(() => TaskDrawer({ todos: sampleTodos, open, onToggle: () => { toggles += 1; open = !open; }, t }));

    const card = () => nodes(h.value).find((node) => typeof node.props?.className === "string" && node.props.className.includes("tap-task-card"));
    const head = () => nodes(h.value).find((node) => node.type === "button" && node.props?.className === "tap-task-head");
    const list = () => nodes(h.value).find((node) => node.type === "ul" && node.props?.className === "tap-task-list");

    assert.equal(card().props.className, "tap-task-card");
    assert.equal(card().props["aria-label"], t("taskList"));
    assert.equal(head().props["aria-expanded"], false);
    assert.equal(head().props["aria-label"], t("taskExpand"));
    assert.equal(head().props["aria-controls"], list().props.id);
    assert.equal(list().props.hidden, true);
    assert.equal(textContent(nodes(head()).find((node) => node.props?.className === "tap-task-label")),
      fill(t("taskProgress"), { done: 1, total: 4 }));
    assert.equal(textContent(nodes(head()).find((node) => node.props?.className === "tap-task-current")), "Style task drawer");
    const meterFill = nodes(head()).find((node) => node.props?.className === "tap-task-meter").props.children;
    assert.equal(meterFill.props.style.width, "25%");

    head().props.onClick();
    assert.equal(toggles, 1);
    h.render();

    assert.equal(card().props.className, "tap-task-card is-open");
    assert.equal(head().props["aria-expanded"], true);
    assert.equal(head().props["aria-label"], t("taskCollapse"));
    assert.equal(list().props.hidden, false);

    const items = nodes(list()).filter((node) => node.type === "li");
    assert.deepEqual(items.map((node) => node.props.className), ["is-completed", "is-in_progress", "is-pending", "is-other"]);
    assert.ok(textContent(items[3]).includes("Wait on host"));
    assert.ok(textContent(items[3]).includes("blocked"));

    const html = renderToStaticMarkup(React.createElement(TaskDrawer, { todos: sampleTodos, open: true, onToggle() {}, t }));
    for (const expected of [t("todoCompleted"), t("todoInProgress"), t("todoPending"), "blocked", "is-in_progress", "25%"]) {
      assert.ok(html.includes(expected), `${language}: ${expected}`);
    }
    h.dispose();
  }
});

test("TaskDrawer omits current text when all tasks are completed", () => {
  const h = hookHarness();
  const t = translator("en-US");
  const { TaskDrawer } = loadModule("TaskDrawer.tsx", { react: h.react, "./i18n": { fill } });
  const doneTodos = { items: [{ text: "Ship", status: "completed" }], done: 1, total: 1 };
  h.mount(() => TaskDrawer({ todos: doneTodos, open: false, onToggle() {}, t }));
  assert.equal(nodes(h.value).find((node) => node.props?.className === "tap-task-current"), undefined);
  const meterFill = nodes(h.value).find((node) => node.props?.className === "tap-task-meter").props.children;
  assert.equal(meterFill.props.style.width, "100%");
  h.dispose();
});

test("TerminalTaskPill renders progress, active state, aria-pressed and click handler in both locales", () => {
  for (const language of ["zh-CN", "en-US"]) {
    const h = hookHarness();
    const t = translator(language);
    const { TerminalTaskPill } = loadModule("TaskDrawer.tsx", { react: h.react, "./i18n": { fill } });
    let active = false;
    let clicks = 0;
    h.mount(() => TerminalTaskPill({ todos: sampleTodos, active, onClick: () => { clicks += 1; active = !active; }, t }));

    const pill = () => nodes(h.value).find((node) => node.type === "button");
    assert.equal(pill().props.className, "tap-terminal-chip tap-terminal-task-pill");
    assert.equal(pill().props["aria-pressed"], false);
    assert.equal(pill().props["aria-label"], fill(t("taskProgress"), { done: 1, total: 4 }));
    assert.equal(textContent(pill()), "1/4");

    pill().props.onClick();
    assert.equal(clicks, 1);
    h.render();
    assert.equal(pill().props.className, "tap-terminal-chip tap-terminal-task-pill is-active");
    assert.equal(pill().props["aria-pressed"], true);
    h.dispose();
  }
});

test("Conversation reports latest session todos via onTodosChange and clears on session switch", async () => {
  const h = hookHarness();
  const reported = [];
  const visibility = [];
  let sessionId = "pty-1";
  let transcript = {
    available: true,
    cliSessionId: "cli-1",
    start: 0,
    total: 2,
    messages: [
      { id: "cli-1:0", role: "user", text: "Do tasks" },
      { id: "cli-1:1", role: "assistant", text: "", parts: [
        { id: "tc-1", kind: "tool_call", callId: "c1", toolName: "TodoWrite", text: JSON.stringify({
          todos: [
            { content: "Task A", status: "completed" },
            { content: "Task B", status: "in_progress" },
          ],
        }) },
      ] },
    ],
  };
  const { Conversation } = loadModule("Conversation.tsx", {
    react: h.react,
    "react-markdown": { default: "Markdown" },
    "remark-gfm": {},
    "./i18n": { fill },
    "./turns": { groupTurns, stableTurns, mergeTranscript },
    "./format": format,
    "./ConversationCodeBlock": {},
    "./AgentIcon": { AgentIcon: "AgentIcon" },
    "./markdown": { remarkCjkEmphasis: () => () => {} },
    "./ConversationActivity": { ConversationActivity: "Activity" },
    "./ConversationStep": { ConversationStep: "Step" },
    "./ConversationTurnRail": { TurnRail: "TurnRail" },
    "./tools": tools,
    "./chatFind": chatFind,
    "./rail": rail,
    "./chatScroll": chatScroll,
    "./attachments": attachments,
    "./ImageLightbox": { ImageLightbox: "ImageLightbox" },
    "./cliAdapters/index.ts": cliAdapters,
    "./ChatSearch": { SearchProvider: "SearchProvider", useChatSearch: () => ({ hits: null, bar: null, button: null, layer: null }) },
  }, {
    setTimeout: () => 1,
    clearTimeout() {},
    document: { visibilityState: "visible", addEventListener: (_, fn) => visibility.push(fn), removeEventListener() {} },
  });

  h.mount(() => Conversation({
    sessionId,
    context: { projectId: "p" },
    scope: "u:d",
    supported: true,
    active: true,
    chatSize: 15,
    t: translator("en-US"),
    onTodosChange: (todos) => reported.push(todos),
    onReconnect() {},
    onTerminal() {},
    stream: { subscribe: () => () => {} },
    run: async () => transcript,
  }));
  await h.settle();

  assert.equal(reported[0], null);
  assert.deepEqual(reported.at(-1), {
    items: [
      { text: "Task A", status: "completed" },
      { text: "Task B", status: "in_progress" },
    ],
    done: 1,
    total: 2,
    current: { text: "Task B", status: "in_progress" },
  });

  // Subsequent text-only turn does not re-emit identical todos.
  const countAfterTodos = reported.length;
  transcript = {
    ...transcript,
    total: 3,
    messages: [
      ...transcript.messages,
      { id: "cli-1:2", role: "assistant", text: "Still working on Task B." },
    ],
  };
  visibility.forEach((fn) => fn());
  await h.settle();
  assert.equal(reported.length, countAfterTodos);

  // Switching session resets todos to null immediately.
  sessionId = "pty-2";
  transcript = { available: true, cliSessionId: "cli-2", start: 0, total: 0, messages: [] };
  h.render();
  await h.settle();
  assert.equal(reported.at(-1), null);
  h.dispose();
});

test("TurnView renders DSH header, failure pill, action summary and stays collapsed by default", () => {
  for (const language of ["zh-CN", "en-US"]) {
    const h = hookHarness();
    const t = translator(language);
    const { TurnView } = loadModule("Conversation.tsx", {
      react: h.react,
      "react-markdown": { default: "Markdown" },
      "remark-gfm": {},
      "./i18n": { fill },
      "./turns": { groupTurns, stableTurns, mergeTranscript },
      "./format": format,
      "./ConversationCodeBlock": {},
      "./AgentIcon": { AgentIcon: "AgentIcon" },
      "./markdown": { remarkCjkEmphasis: () => () => {} },
      "./ConversationActivity": { ConversationActivity: "Activity" },
      "./ConversationStep": { ConversationStep: "Step" },
      "./ConversationTurnRail": { TurnRail: "TurnRail" },
      "./tools": tools,
      "./chatFind": chatFind,
      "./rail": rail,
      "./chatScroll": chatScroll,
      "./attachments": attachments,
      "./ImageLightbox": { ImageLightbox: "ImageLightbox" },
      "./cliAdapters/index.ts": cliAdapters,
      "./ChatSearch": { SearchProvider: "SearchProvider", useChatSearch: () => ({ hits: null, bar: null, button: null, layer: null }) },
    }, {}, ["TurnView"]);

    const [turn] = groupTurns([
      { id: "u0", role: "user", text: "Fix build", at: "2026-10-17T09:00:00Z" },
      { id: "a1", role: "assistant", text: "", model: "claude-sonnet-4-5", parts: [
        { id: "p1", kind: "tool_call", callId: "r1", toolName: "Read", text: JSON.stringify({ file_path: "/src/a.ts" }) },
        { id: "p2", kind: "tool_call", callId: "g1", toolName: "Grep", text: JSON.stringify({ pattern: "foo" }) },
        { id: "p3", kind: "tool_call", callId: "e1", toolName: "Edit", text: JSON.stringify({ file_path: "/src/a.ts", old_string: "a", new_string: "b\nc" }) },
        { id: "p4", kind: "tool_call", callId: "b1", toolName: "Bash", text: JSON.stringify({ command: "npm test" }) },
      ] },
      { id: "t1", role: "tool", text: "", parts: [
        { id: "pr4", kind: "tool_result", callId: "b1", text: "Exit code 1\nFAIL" },
      ] },
      { id: "a2", role: "assistant", text: "Fixed.", at: "2026-10-17T09:01:05Z", model: "claude-sonnet-4-5", parts: [
        { id: "pt", kind: "text", text: "Fixed." },
      ] },
    ]);

    h.mount(() => TurnView({ turn, live: false, t }));
    const fold = nodes(h.value).find((node) => node.props?.className === "tap-fold");
    const process = nodes(h.value).find((node) => node.props?.className === "tap-process");
    assert.equal(fold.props["aria-expanded"], false);
    assert.equal(process.props.hidden, true);
    const foldText = textContent(fold);
    assert.ok(foldText.includes(fill(t("completedIn"), { time: "1m 5s" })));
    assert.ok(foldText.includes(fill(t("stepsFailed"), { n: 1 })));
    assert.ok(foldText.includes("Sonnet 4.5"));
    assert.ok(foldText.includes("+2") && foldText.includes("−1"));
    fold.props.onClick();
    h.render();
    const summary = nodes(h.value).find((node) => node.props?.className === "tap-process-summary");
    assert.equal(
      textContent(summary),
      [t("stepSummaryRead"), t("stepSummaryEdit"), t("stepSummaryRun"), t("stepSummarySearch")].join(t("stepSummarySep")),
    );
    h.dispose();
  }
});

test("ConversationStep adds .is-command for command steps and ConversationActivity adds .is-reasoning for reasoning", () => {
  const h = hookHarness();
  const t = translator("en-US");
  const { StepRow } = loadModule("ConversationStep.tsx", {
    react: h.react,
    "./ChatSearch": { useHit: () => false },
    "./ansi": {},
    "./diff": {},
    "./tools": tools,
    "./i18n": { fill },
  }, {}, ["StepRow"]);
  const cmdView = tools.stepView({
    id: "tool:cmd", role: "tool", text: "",
    parts: [{ id: "c1", kind: "tool_call", callId: "cmd", toolName: "Bash", text: JSON.stringify({ command: "ls" }) }],
  });
  const readView = tools.stepView({
    id: "tool:read", role: "tool", text: "",
    parts: [{ id: "r1", kind: "tool_call", callId: "read", toolName: "Read", text: JSON.stringify({ file_path: "/a.ts" }) }],
  });
  h.mount(() => StepRow({ view: cmdView, t }));
  assert.match(nodes(h.value).find((n) => n.type === "section").props.className, /\bis-command\b/);
  h.dispose();

  const h2 = hookHarness();
  h2.mount(() => StepRow({ view: readView, t }));
  assert.doesNotMatch(nodes(h2.value).find((n) => n.type === "section").props.className, /\bis-command\b/);
  h2.dispose();

  const h3 = hookHarness();
  const { ConversationActivity } = loadModule("ConversationActivity.tsx", { react: h3.react });
  h3.mount(() => ConversationActivity({ message: { id: "m1", role: "tool", text: "", parts: [{ id: "p1", kind: "reasoning", text: "Think" }] }, t }));
  assert.match(nodes(h3.value).find((n) => n.type === "section").props.className, /\bis-reasoning\b/);
  h3.dispose();

  const h4 = hookHarness();
  const { ConversationActivity: Act2 } = loadModule("ConversationActivity.tsx", { react: h4.react });
  h4.mount(() => Act2({ message: { id: "m2", role: "tool", text: "", parts: [{ id: "p2", kind: "tool_call", toolName: "Bash", text: "{}" }] }, t }));
  assert.doesNotMatch(nodes(h4.value).find((n) => n.type === "section").props.className, /\bis-reasoning\b/);
  h4.dispose();
});
