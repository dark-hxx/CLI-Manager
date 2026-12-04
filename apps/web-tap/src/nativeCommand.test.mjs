import assert from "node:assert/strict";
import { test } from "node:test";
import { hookHarness, loadModule, nodes } from "../tests/reactHarness.mjs";
import * as completion from "./completion.ts";
import * as input from "./input.ts";
import * as format from "./format.ts";
import { loadKeyboardModule, loadSourceModule } from "../../../scripts/helpers/loadTerminalKeyboard.mjs";

const keyboard = loadKeyboardModule("terminalKeyboardProtocol");
const terminalKeys = loadSourceModule(new URL("./terminalKeys.ts", import.meta.url));

function setup(overrides = {}) {
  const h = hookHarness(), bytes = [], resize = [], errors = [], ref = { current: null };
  let term, chunkHandler;
  const resizeObservers = new Set();
  const noop = () => {}, disposable = () => ({ dispose: noop });
  const frames = new Map(); let frameId = 0;
  const globals = {
    ResizeObserver: class {
      constructor(cb) { this.cb = cb; }
      observe() { resizeObservers.add(this.cb); }
      disconnect() { resizeObservers.delete(this.cb); }
    },
    requestAnimationFrame: (fn) => { frames.set(++frameId, fn); return frameId; },
    cancelAnimationFrame: (id) => frames.delete(id),
  };
  const flush = () => { for (const [id, fn] of [...frames]) { frames.delete(id); fn(); } };
  const viewport = loadModule("terminalViewport.ts", {}, globals);
  class FakeTerminal {
    constructor(options) {
      term = this; this.options = options; this.cols = 120; this.rows = 40;
      this.modes = { bracketedPasteMode: true }; this.textarea = {};
      this.buffer = { active: { cursorX: 90, cursorY: 35, length: 1, getLine: () => ({ translateToString: () => "line", isWrapped: false }) } };
    }
    loadAddon() {} open() {} dispose() {} focus() {} blur() {}
    resize(cols, rows) { this.cols = cols; this.rows = rows; }
    onData = disposable; onBinary = disposable;
    onRender(fn) { this.render = fn; return { dispose: () => { this.render = null; } }; }
  }
  const host = { scrollTop: 0, scrollLeft: 0, clientWidth: 320, clientHeight: 240,
    querySelector: () => ({ clientWidth: 960, clientHeight: 640 }) };
  const proposeDimensions = overrides.proposeDimensions ?? (() => ({ cols: 168, rows: 46 }));
  const { Terminal } = loadModule("Terminal.tsx", {
    react: { ...h.react, useImperativeHandle: (target, create, deps) => h.react.useLayoutEffect(() => {
      target.current = create(); return () => { target.current = null; };
    }, deps) },
    "react-dom": { flushSync: (fn) => fn() }, "@xterm/xterm": { Terminal: FakeTerminal },
    "@xterm/addon-fit": { FitAddon: class {
      proposeDimensions() { return proposeDimensions({ h, term }); }
      fit() {
        const next = proposeDimensions({ h, term });
        if (term && next) { term.cols = next.cols; term.rows = next.rows; }
      }
    } },
    "@xterm/addon-web-links": { WebLinksAddon: class {} },
    "@xterm/xterm/css/xterm.css": {},
    "../../../src/shared/lib/terminalKeyboardProtocol": keyboard,
    "../../../src/shared/lib/terminalUnicode": { installTerminalUnicode: noop },
    "../../../src/shared/lib/terminalQueryPolicy": { installTerminalQueryPolicy: disposable },
    "../../../src/shared/lib/webTerminalRenderQueue": { createWebTerminalFrames: () => ({ pending: () => false, accept: () => { throw Error("buffer full"); } }) },
    "../../../src/shared/lib/terminalColorQueryFilter": { createTerminalColorQueryFilter: () => ({}) },
    "./terminalWrites": { terminalWrites: { cancel: noop } }, "./completion": completion, "./input": input, "./format": format,
    "./terminalKeys": terminalKeys,
    "./preferences": { PHONE_QUERY: "(max-width: 767px)" }, "./terminalViewport": viewport,
  }, {
    ...globals,
    TextDecoder, matchMedia: () => ({ matches: false, addEventListener: noop, removeEventListener: noop }),
    document: { addEventListener: noop, removeEventListener: noop, visibilityState: "visible" },
  });
  const stream = () => ({ subscribe: (_id, callback) => { chunkHandler = callback; return noop; } });
  const props = { ref, sessionId: "s", stream: stream(), active: true, visible: true, connected: true,
    state: { controlMode: "desktop", cols: 120, rows: 40 }, fontSize: 13, t: (key) => key,
    onInput: (value) => { bytes.push(value); return true; }, onResize: (...value) => resize.push(value),
    onError: (code) => errors.push(code), onRetry: noop };
  h.mount(() => Terminal(props));
  assert.equal(ref.current.command("/"), false, "no input before renderer is ready");
  nodes(h.value).find((node) => node.props?.className === "tap-terminal-screen").props.ref.current = host;
  const hostListeners = new Map();
  host.addEventListener = (name, fn) => hostListeners.set(name, fn);
  host.removeEventListener = (name) => hostListeners.delete(name);
  props.stream = stream(); h.render(); flush();
  return {
    h, ref, props, bytes, resize, errors, host, hostListeners, flush,
    triggerResizeObserver: () => { for (const cb of [...resizeObservers]) cb(); },
    get term() { return term; },
    breakRenderer: () => chunkHandler({}),
  };
}

test("production terminal writes a native prefix once, without paste wrappers or submission", () => {
  const f = setup();
  assert.equal(f.ref.current.command("/plugin:skill"), true);
  assert.deepEqual(f.bytes, ["/plugin:skill"]);
  for (const value of ["/mcp\r", "/mcp\n", "/skill args", "\x1b/"]) assert.equal(f.ref.current.command(value), false);
  f.props.connected = false; f.h.render(); assert.equal(f.ref.current.command("/"), false);
  f.props.connected = true; f.props.active = false; f.h.render(); assert.equal(f.ref.current.command("/"), false);
  f.props.active = true; f.h.render(); f.breakRenderer(); assert.equal(f.ref.current.command("/"), false);
  assert.deepEqual(f.bytes, ["/plugin:skill"]);
  f.h.dispose();
});

test("embedded native menu reveals an offscreen prompt without changing the desktop grid", () => {
  const f = setup();
  f.props.nativeMenu = true; f.h.render(); f.flush();
  const promptY = 35 * 16, promptX = 90 * 8;
  assert.ok(f.host.scrollTop <= promptY && f.host.scrollTop + f.host.clientHeight >= promptY + 16);
  assert.ok(f.host.scrollLeft <= promptX && f.host.scrollLeft + f.host.clientWidth >= promptX + 8);
  assert.deepEqual(f.resize, []); assert.equal(f.term.rows, 40); assert.equal(f.term.cols, 120);
  f.term.buffer.active.cursorY = 0; f.term.buffer.active.cursorX = 0; f.term.render(); f.flush();
  assert.equal(f.host.scrollTop, 0); assert.equal(f.host.scrollLeft, 0);
  f.props.nativeMenu = false; f.h.render(); f.flush(); assert.equal(typeof f.term.render, "function");
  f.h.dispose(); assert.equal(f.term.render, null);
});

test("terminal adapts to web size when controlMode switches to web and sends explicit claims on toggle", () => {
  const f = setup();
  assert.deepEqual(f.resize, []);
  // Desktop loses focus -> bridge switches controlMode to "web"
  f.props.state = { controlMode: "web", cols: 120, rows: 40 };
  f.h.render(); f.flush();
  assert.deepEqual(f.resize, [[168, 46]]);
  // User manually switches back to "Follow desktop" -> claims "desktop"
  f.ref.current.toggleSizeOwner();
  f.h.render(); f.flush();
  assert.deepEqual(f.resize.at(-1), [168, 46, "desktop"]);
  // User switches back to "Fit browser" -> claims "web"
  f.ref.current.toggleSizeOwner();
  f.h.render(); f.flush();
  assert.equal(f.resize.at(-1)[2], "web");
  f.h.dispose();
});

test("terminal intercepts clipboard image paste and writes bracketed path without touching text paste", async () => {
  const f = setup();
  const uploaded = [];
  f.props.onImage = async (file) => { uploaded.push(file); return "'/tmp/web-shot.png'"; };
  f.h.render();
  const onPaste = f.hostListeners.get("paste");
  assert.equal(typeof onPaste, "function");

  const textPaste = { clipboardData: { items: [{ kind: "string", type: "text/plain", getAsFile: () => null }], files: [] },
    preventDefault() { this.prevented = true; }, stopPropagation() { this.stopped = true; } };
  onPaste(textPaste);
  assert.equal(textPaste.prevented, undefined);

  const file = { name: "shot.png", type: "image/png" };
  const imagePaste = { clipboardData: { items: [{ kind: "file", type: "image/png", getAsFile: () => file }], files: [file] },
    preventDefault() { this.prevented = true; }, stopPropagation() { this.stopped = true; } };
  onPaste(imagePaste);
  await f.h.settle();
  assert.equal(imagePaste.prevented, true);
  assert.equal(imagePaste.stopped, true);
  assert.deepEqual(uploaded, [file]);
  assert.deepEqual(f.bytes, ["\x1b[200~'/tmp/web-shot.png'\x1b[201~"]);
  f.h.dispose();
});

test("mirrored layout stays decoupled from reading mode so web->desktop transitions and ended sessions never oscillate", () => {
  // Model FitAddon subtracting 20px .xterm padding + 4px .tap-terminal padding ONLY when .is-mirrored is present.
  let dynamicFitCols = 145;
  const f = setup({
    proposeDimensions: ({ h }) => {
      const className = h.value?.props?.className ?? "";
      const mirrored = className.includes("is-mirrored");
      return { cols: mirrored ? dynamicFitCols - 3 : dynamicFitCols, rows: 54 };
    },
  });

  // Start in web-owned mode -> fits to 145x54 (no is-mirrored).
  f.props.state = { status: "running", controlMode: "web", cols: 145, rows: 54 };
  f.h.render(); f.flush(); f.h.render();
  assert.equal(f.term.cols, 145);
  assert.equal(f.h.value.props.className.includes("is-mirrored"), false);
  assert.equal(f.h.value.props.className.includes("is-reading"), false);

  // Flip to desktop-owned (e.g. session close or desktop focus) while term.cols remains 145.
  f.props.connected = false;
  f.props.state = { status: "exited", controlMode: "desktop", cols: 145, rows: 54 };
  f.h.render(); f.flush(); f.h.render();
  assert.equal(f.h.value.props.className.includes("is-mirrored"), true, "is-mirrored must remain keyed on !webOwned");
  assert.equal(f.h.value.props.className.includes("is-reading"), true, "145 > 142 + 2 enters reading mode once");

  // Re-running ResizeObserver / frames must NOT flip back to native view (zero flicker loop).
  const states = [];
  for (let i = 0; i < 6; i += 1) {
    f.triggerResizeObserver();
    f.flush();
    f.h.render();
    states.push({
      mirrored: f.h.value.props.className.includes("is-mirrored"),
      reading: f.h.value.props.className.includes("is-reading"),
    });
  }
  assert.deepEqual(states, Array.from({ length: 6 }, () => ({ mirrored: true, reading: true })));

  // Hysteresis: fitCols = 144 (145 > 144) keeps reading mode without bouncing; fitCols = 145 (145 <= 145) exits cleanly.
  dynamicFitCols = 147; // mirrored fitCols = 144
  f.triggerResizeObserver(); f.flush(); f.h.render();
  assert.equal(f.h.value.props.className.includes("is-reading"), true);
  dynamicFitCols = 148; // mirrored fitCols = 145
  f.triggerResizeObserver(); f.flush(); f.h.render();
  assert.equal(f.h.value.props.className.includes("is-reading"), false);

  // Disconnected/ended sessions must not dispatch resize claims via toggleSizeOwner or chip.
  const beforeResize = f.resize.length;
  f.ref.current.toggleSizeOwner();
  assert.equal(f.resize.length, beforeResize);
  const sizeChip = nodes(f.h.value).find((node) => node.type === "button" && node.props?.className?.includes("tap-terminal-chip"));
  assert.equal(sizeChip.props.disabled, true);
  f.h.dispose();
});

test("controlCommand isolates active line, skips bracketed paste, validates input, and guards disconnects", async () => {
  const f = setup();
  // Reject invalid / multiline / non-slash commands without emitting anything.
  for (const invalid of ["", "model opus", "/model opus\r", "/model opus\n", "/model\x1bopus"]) {
    assert.equal(await f.ref.current.controlCommand(invalid), false);
  }
  assert.deepEqual(f.bytes, []);

  // Valid control command clears current line, writes plain single-line command, then submits CR.
  assert.equal(await f.ref.current.controlCommand("  /model claude-opus-4-6  "), true);
  assert.deepEqual(f.bytes, ["\x15\x0b", "/model claude-opus-4-6", "\r"]);
  assert.deepEqual(f.errors, []);

  // Disconnect between command write and CR reports unknownDelivery and aborts submission.
  f.bytes.length = 0;
  const inflight = f.ref.current.controlCommand("/effort high");
  await new Promise((resolve) => setTimeout(resolve, 60));
  f.props.connected = false; f.h.render();
  assert.equal(await inflight, false);
  assert.deepEqual(f.bytes, ["\x15\x0b", "/effort high"]);
  assert.deepEqual(f.errors, ["unknownDelivery"]);
  f.h.dispose();
});
