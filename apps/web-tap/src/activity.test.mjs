import assert from "node:assert/strict";
import { test } from "node:test";
import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { groupTurns, stableTurns, mergeTranscript } from "./turns.ts";
import { translator, fill } from "./i18n.ts";
import * as format from "./format.ts";
import * as tools from "./tools.ts";
import * as chatFind from "./chatFind.ts";
import * as attachments from "./attachments.ts";
import * as cliAdapters from "./cliAdapters/index.ts";
import { hookHarness, loadModule, nodes, textContent } from "../tests/reactHarness.mjs";

const part = (id, kind, text, extra = {}) => ({ id, kind, text, ...extra });
const message = (id, role, text, parts) => ({ id, role, text, ...(parts ? { parts } : {}) });

test("Claude user-role results and Codex tool results stay in the originating turn", () => {
  for (const role of ["user", "tool"]) {
    const turns = groupTurns([
      message("s:0", "user", "Inspect"),
      message("s:1", "assistant", "I will check", [
        part("s:1:p0", "reasoning", "Check repository"),
        part("s:1:p1", "text", "I will check"),
        part("s:1:p2", "tool_call", "git status", { callId: "c1", toolName: "Bash" }),
        part("s:1:p3", "tool_call", "pwd", { callId: "c2", toolName: "Bash" }),
      ]),
      message("s:2", role, "", [part("s:2:p0", "tool_result", "C:/repo", { callId: "c2" })]),
      message("s:3", role, "", [part("s:3:p0", "tool_result", "clean", { callId: "c1" })]),
      message("s:4", "assistant", "Done", [part("s:4:p0", "text", "Done")]),
      message("s:5", "user", "Next"),
    ]);
    assert.equal(turns.length, 2);
    assert.equal(turns[0].answer.text, "Done");
    assert.deepEqual(turns[0].steps.map((item) => item.parts?.[0].kind ?? "text"), ["reasoning", "text", "tool_call", "tool_call"]);
    const tools = turns[0].steps.filter((item) => item.parts?.[0].kind === "tool_call");
    assert.deepEqual(tools.map((item) => item.parts.map((part) => part.text)), [["git status", "clean"], ["pwd", "C:/repo"]]);
  }
});

test("partial pages, missing IDs, reasoning-only turns and repeated refreshes keep truthful details", () => {
  const result = message("s:3", "tool", "", [part("s:3:p0", "tool_result", "result", { callId: "c" })]);
  const partial = groupTurns([result]);
  assert.equal(partial[0].answer, undefined);
  assert.equal(partial[0].steps[0].parts[0].kind, "tool_result");
  const prefix = [message("s:0", "user", "Run"), message("s:1", "assistant", "", [
    part("s:1:p0", "tool_call", "cmd", { callId: "c", toolName: "exec" }),
  ])];
  const full = groupTurns([...prefix, result]);
  assert.equal(full[0].steps[0].id, partial[0].steps[0].id);
  assert.equal(full[0].steps[0].parts.length, 2);
  assert.deepEqual(full, groupTurns([...prefix, result]), "grouping must not mutate source parts");
  const missing = groupTurns([message("s:4", "assistant", "", [
    part("s:4:p0", "tool_call", "cmd", { toolName: "Bash" }),
    part("s:4:p1", "tool_result", "output", { toolName: "Bash" }),
    part("s:4:p2", "reasoning", "Plan"),
  ])]);
  assert.equal(missing[0].steps.length, 3, "names must not pair unrelated tool calls");
  assert.equal(missing[0].answer, undefined);
  const truncated = groupTurns([{ ...message("s:5", "assistant", "Final answer", [
    part("s:5:p0", "tool_call", "long input"), part("s:5:p1", "text", "Final answer"),
  ]), partsTruncated: true }]);
  assert.equal(truncated[0].answer.text, "Final answer", "omission notices must not fold the final answer");
});

test("activity body remains folded through updates; manual expansion persists in both locales", () => {
  for (const language of ["zh-CN", "en-US"]) for (const kind of ["tool_call", "reasoning"]) {
    const h = hookHarness(), t = translator(language);
    const { ConversationActivity } = loadModule("ConversationActivity.tsx", { react: h.react });
    let item = message("activity", "tool", "", [part("p1", kind, "<script>unsafe()</script>", { toolName: kind === "tool_call" ? "Bash" : undefined })]);
    h.mount(() => ConversationActivity({ message: item, t }));
    const toggle = () => nodes(h.value).find((node) => node.type === "button");
    const body = () => nodes(h.value).find((node) => node.props.id === toggle().props["aria-controls"]);
    assert.equal(toggle().props["aria-expanded"], false);
    assert.equal(body().props.hidden, true);
    assert.equal(nodes(h.value).some((node) => node.type === "pre"), false);
    item = { ...item, parts: [...item.parts, part("p2", kind === "tool_call" ? "tool_result" : "reasoning", "Updated")] };
    h.render();
    assert.equal(toggle().props["aria-expanded"], false);
    toggle().props.onClick(); h.render();
    assert.equal(body().props.hidden, false);
    assert.ok(textContent(body()).includes("Updated"));
    if (kind === "tool_call") assert.ok(textContent(body()).includes(t("toolInput")) && textContent(body()).includes(t("toolOutput")));
    item = { ...item, parts: item.parts.map((part) => ({ ...part, truncated: true })) };
    h.render();
    assert.equal(toggle().props["aria-expanded"], true);
    assert.ok(textContent(body()).includes(t("truncated")));
    const html = renderToStaticMarkup(h.value);
    assert.ok(html.includes("&lt;script&gt;"));
    assert.ok(!html.includes("<script>"));
    toggle().props.onClick(); h.render();
    assert.equal(body().props.hidden, true);
    h.dispose();
  }
});

test("reasoning activity auto-expands when defaultOpen is true, renders Markdown when provided, and folds on completion", () => {
  const h = hookHarness(), t = translator("zh-CN");
  const { ConversationActivity } = loadModule("ConversationActivity.tsx", { react: h.react });
  const reasoningMsg = message("reason", "assistant", "", [part("r1", "reasoning", "**思考重点。**后续")]);
  let defaultOpen = true;
  h.mount(() => ConversationActivity({
    message: reasoningMsg, t, defaultOpen,
    renderReasoning: (text) => React.createElement("p", null, `MD:${text}`),
  }));
  const toggle = () => nodes(h.value).find((node) => node.type === "button");
  const body = () => nodes(h.value).find((node) => node.props.id === toggle().props["aria-controls"]);
  assert.equal(toggle().props["aria-expanded"], true);
  assert.equal(body().props.hidden, false);
  const mdWrap = nodes(body()).find((node) => node.props?.className === "tap-reasoning-md");
  assert.ok(mdWrap);
  assert.equal(textContent(mdWrap), "MD:**思考重点。**后续");

  // Manual collapse during live run stays respected until defaultOpen turns false and resets state.
  toggle().props.onClick(); h.render();
  assert.equal(body().props.hidden, true);
  defaultOpen = false; h.render();
  assert.equal(body().props.hidden, true);
  toggle().props.onClick(); h.render();
  assert.equal(body().props.hidden, false);
  h.dispose();

  // Tool cards ignore defaultOpen and stay folded unless explicitly opened.
  const h2 = hookHarness();
  const { ConversationActivity: ToolActivity } = loadModule("ConversationActivity.tsx", { react: h2.react });
  const toolMsg = message("tool", "tool", "", [part("t1", "tool_call", "cmd", { toolName: "Bash" })]);
  h2.mount(() => ToolActivity({ message: toolMsg, t, defaultOpen: true }));
  assert.equal(nodes(h2.value).find((node) => node.type === "button").props["aria-expanded"], false);
  h2.dispose();
});

test("process group and reasoning auto-expand during live execution and auto-collapse after LLM answer", () => {
  const h = hookHarness(), t = translator("zh-CN");
  const { TurnView } = loadModule("Conversation.tsx", {
    react: h.react, "react-markdown": { default: "Markdown" }, "remark-gfm": {},
    "./turns": { groupTurns, stableTurns, mergeTranscript }, "./format": format, "./i18n": { fill },
    "./AgentIcon": { AgentIcon: "AgentIcon" }, "./markdown": { remarkCjkEmphasis: () => () => {} },
    "./ConversationCodeBlock": {}, "./ConversationActivity": { ConversationActivity: "Activity" },
    // TurnView 用到步驟摘要與搜尋比對；其餘新模組只在 Conversation 本身使用。
    "./tools": tools, "./chatFind": chatFind, "./ConversationStep": { ConversationStep: "Step" },
    "./attachments": attachments, "./ImageLightbox": { ImageLightbox: "ImageLightbox" },
    "./cliAdapters/index.ts": cliAdapters,
    "./ChatSearch": {}, "./ConversationTurnRail": {}, "./rail": {}, "./chatScroll": {},
  }, {}, ["TurnView"]);
  let live = true;
  let turn = groupTurns([
    message("s:0", "user", "Run"),
    message("s:1", "assistant", "", [part("p0", "reasoning", "Thinking"), part("p1", "tool_call", "cmd")]),
  ])[0];
  h.mount(() => TurnView({ turn, live, t }));
  const toggle = () => nodes(h.value).find((node) => node.props.className === "tap-fold");
  const process = () => nodes(h.value).find((node) => node.props.className === "tap-process");
  const activity = () => [process().props.children].flat(Infinity).find((node) => node?.type === "Activity");

  // Live run: outer process card expands (showing compact 1-line steps), while inner reasoning keeps defaultOpen=false.
  assert.equal(toggle().props["aria-expanded"], true);
  assert.equal(process().props.hidden, false);
  assert.equal(activity().props.defaultOpen, false);
  assert.equal(typeof activity().props.renderReasoning, "function");

  // Transient idle before answer arrives does not collapse the live process prematurely.
  live = false; h.render();
  assert.equal(process().props.hidden, false);

  // User manual collapse during run is respected across subsequent live updates.
  live = true;
  toggle().props.onClick(); h.render();
  assert.equal(process().props.hidden, true);
  turn = { ...turn, steps: [...turn.steps, message("s:1b", "assistant", "", [part("p2", "tool_call", "cmd2")])] };
  h.render();
  assert.equal(process().props.hidden, true);

  // When final answer arrives, auto-collapses and resets manual override.
  live = false;
  turn = { ...turn, answer: message("s:2", "assistant", "Done") };
  h.render();
  assert.equal(toggle().props["aria-expanded"], false);
  assert.equal(process().props.hidden, true);
  assert.equal(activity().props.defaultOpen, false);

  // Manual expansion after completion persists.
  toggle().props.onClick(); h.render();
  assert.equal(process().props.hidden, false);
  h.dispose();

  // Historical / already-answered turns start folded.
  const h2 = hookHarness();
  const { TurnView: CompletedTurnView } = loadModule("Conversation.tsx", {
    react: h2.react, "react-markdown": { default: "Markdown" }, "remark-gfm": {},
    "./turns": { groupTurns, stableTurns, mergeTranscript }, "./format": format, "./i18n": { fill },
    "./AgentIcon": { AgentIcon: "AgentIcon" }, "./markdown": { remarkCjkEmphasis: () => () => {} },
    "./ConversationCodeBlock": {}, "./ConversationActivity": { ConversationActivity: "Activity" },
    "./tools": tools, "./chatFind": chatFind, "./ConversationStep": { ConversationStep: "Step" },
    "./attachments": attachments, "./ImageLightbox": { ImageLightbox: "ImageLightbox" },
    "./cliAdapters/index.ts": cliAdapters,
    "./ChatSearch": {}, "./ConversationTurnRail": {}, "./rail": {}, "./chatScroll": {},
  }, {}, ["TurnView"]);
  h2.mount(() => CompletedTurnView({ turn, live: false, t }));
  assert.equal(nodes(h2.value).find((node) => node.props.className === "tap-process").props.hidden, true);
  h2.dispose();
});

test("task-notification attaches as tool_result without creating user prompt bubbles (paired and unpaired)", () => {
  const pairedMessages = [
    message("u0", "user", "Inspect architecture"),
    message("a1", "assistant", "", [
      part("p1", "tool_call", JSON.stringify({ description: "Explore", prompt: "scan" }), { callId: "toolu_1", toolName: "Agent" }),
    ]),
    message("a2", "assistant", "Launched background explorer."),
    message("u1", "user", [
      "<task-notification>",
      "<task-id>task-9</task-id>",
      "<tool-use-id>toolu_1</tool-use-id>",
      "<status>completed</status>",
      "<summary>Agent \"Explore\" completed</summary>",
      "<result>Found <b>3</b> modules.</result>",
      "</task-notification>",
    ].join("\n")),
    message("a3", "assistant", "All 3 modules checked."),
  ];
  const pairedTurns = groupTurns(pairedMessages, { source: "claude" });
  assert.equal(pairedTurns.length, 1);
  assert.equal(pairedTurns[0].prompt.text, "Inspect architecture");
  assert.equal(pairedTurns[0].answer.text, "All 3 modules checked.");
  assert.equal(pairedTurns[0].steps.length, 2);
  const agentStep = pairedTurns[0].steps[0];
  assert.equal(agentStep.id, "tool:toolu_1");
  assert.equal(agentStep.parts.length, 2);
  assert.equal(agentStep.parts[1].kind, "tool_result");
  assert.equal(agentStep.parts[1].toolName, "Agent");
  assert.match(agentStep.parts[1].text, /Agent "Explore" completed/);
  assert.match(agentStep.parts[1].text, /Found 3 modules\./);
  assert.doesNotMatch(agentStep.parts[1].text, /<task-notification>|<tool-use-id>|<b>/);
  assert.equal(stableTurns(pairedMessages, [], { source: "claude" }).length, 1);

  const unpairedMessages = [
    message("u0", "user", "<task-notification><tool-use-id>toolu_orphan</tool-use-id><status>completed</status><summary>Subagent finished</summary><result>OK</result></task-notification>"),
  ];
  const unpairedTurns = groupTurns(unpairedMessages, { source: "claude" });
  assert.equal(unpairedTurns.length, 1);
  assert.equal(unpairedTurns[0].prompt, undefined);
  assert.equal(unpairedTurns[0].steps[0].role, "tool");
  assert.equal(unpairedTurns[0].steps[0].parts[0].kind, "tool_result");
  assert.equal(unpairedTurns[0].steps[0].parts[0].toolName, "Agent");
  assert.match(unpairedTurns[0].steps[0].parts[0].text, /Subagent finished \(completed\)/);

  for (const language of ["zh-CN", "en-US"]) {
    const h = hookHarness(), t = translator(language);
    const { ConversationActivity } = loadModule("ConversationActivity.tsx", { react: h.react });
    h.mount(() => ConversationActivity({ message: unpairedTurns[0].steps[0], t }));
    const toggle = nodes(h.value).find((node) => node.type === "button");
    assert.ok(textContent(toggle).includes(t("subagentFinished")));
    toggle.props.onClick(); h.render();
    assert.ok(textContent(h.value).includes("Subagent finished (completed)"));
    h.dispose();
  }
});

test("local-command XML messages are suppressed while ordinary prompts containing < stay intact", () => {
  const base = [
    message("u0", "user", "Explain hooks"),
    message("a0", "assistant", "Hooks run on lifecycle events."),
  ];
  const cached = stableTurns(base, [], { source: "claude" });
  const withLocalCommand = [
    ...base,
    message("u1", "user", "<local-command-caveat>Caveat: The messages below were generated by the user while running local commands.</local-command-caveat>"),
    message("u2", "user", "<command-name>/model</command-name>\n<command-message>model</command-message>\n<command-args>claude-sonnet-4-5</command-args>"),
    message("u3", "user", "<local-command-stdout>Set model to claude-sonnet-4-5</local-command-stdout>"),
    message("u4", "user", "<local-command-stderr></local-command-stderr>"),
  ];
  const afterLocal = stableTurns(withLocalCommand, cached, { source: "claude" });
  assert.equal(afterLocal.length, 1);
  assert.equal(afterLocal[0], cached[0], "suppressed local-command XML leaves previous turn cache untouched");
  assert.equal(groupTurns(withLocalCommand.slice(2), { source: "claude" }).length, 0);

  const ordinaryWithAngles = [
    ...withLocalCommand,
    message("u5", "user", "Check x < y and <div>tags</div> plus <command-name> in prose"),
    message("a1", "assistant", "Checked."),
  ];
  const finalTurns = groupTurns(ordinaryWithAngles, { source: "claude" });
  assert.equal(finalTurns.length, 2);
  assert.equal(finalTurns[1].prompt.text, "Check x < y and <div>tags</div> plus <command-name> in prose");
  assert.equal(finalTurns[1].answer.text, "Checked.");
});

test("recap messages attach to Turn.recaps without starting a new turn or overwriting the answer", () => {
  const withRecap = [
    message("u:0", "user", "介绍每个目录的作用"),
    message("a:1", "assistant", "", [part("p1", "tool_call", JSON.stringify({ command: "ls -la" }), { toolName: "Bash", callId: "c1" })]),
    message("t:2", "tool", "", [part("p2", "tool_result", "ok", { callId: "c1" })]),
    message("a:3", "assistant", "全部目录职责说明完毕。"),
    {
      id: "s:4",
      role: "system",
      text: "你要求我介绍每个目录的用途，我已列出全部顶层目录与仓库说明。",
      at: "2026-12-03T09:04:38.693Z",
      parts: [part("s:4:part:0", "recap", "")],
    },
  ];
  const turns = groupTurns(withRecap, { source: "claude" });
  assert.equal(turns.length, 1);
  assert.equal(turns[0].answer.text, "全部目录职责说明完毕。");
  assert.equal(turns[0].steps.length, 1);
  assert.equal(turns[0].recaps.length, 1);
  assert.equal(turns[0].recaps[0].id, "s:4");
  assert.equal(stableTurns(withRecap, [], { source: "claude" }).length, 1);

  const orphanRecap = groupTurns([{ id: "s:0", role: "system", text: "Standalone recap summary" }], { source: "claude" });
  assert.equal(orphanRecap.length, 1);
  assert.equal(orphanRecap[0].recaps[0].text, "Standalone recap summary");
  assert.equal(orphanRecap[0].prompt, undefined);
  assert.equal(orphanRecap[0].answer, undefined);
});
