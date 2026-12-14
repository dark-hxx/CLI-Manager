import { Terminal } from "@xterm/xterm";
import { SerializeAddon } from "@xterm/addon-serialize";
import "@xterm/xterm/css/xterm.css";
import { restoreTerminalSnapshot, serializeTerminalSnapshot } from "../../src/shared/lib/terminalSnapshot";
import { createTerminalMouseInteractionOptions } from "../../src/features/terminal/browser/TerminalMouseInteraction";
import { attachTerminalSelectionCopy } from "../../src/features/terminal/browser/TerminalSelectionCopy";

const write = (terminal: Terminal, text: string) => new Promise<void>(done => terminal.write(text, done));
let original: Terminal;
let restored: Terminal;
let selectionCopy: ReturnType<typeof attachTerminalSelectionCopy>;
let originalReports: string[] = [];
let restoredReports: string[] = [];
let snapshot = "";
const encoding = (terminal: Terminal) => (terminal as unknown as {
  _core: { mouseStateService: { activeEncoding: string } };
})._core.mouseStateService.activeEncoding;

function create(id: string, collect: (text: string) => void) {
  const terminal = new Terminal({
    ...createTerminalMouseInteractionOptions(),
    cols: 40, rows: 8, scrollback: 3000, fontSize: 15, allowProposedApi: true,
  });
  const addon = new SerializeAddon();
  terminal.loadAddon(addon);
  terminal.open(document.getElementById(id)!);
  terminal.onData(collect);
  terminal.onBinary(collect);
  return { terminal, addon };
}

const api = {
  // Enter the alternate screen before painting, matching a fullscreen TUI.
  async setup(sequence: string, options: {
    legacy?: boolean; tail?: boolean; preexisting?: boolean; alternate?: boolean;
  } = {}) {
    selectionCopy?.dispose();
    original?.dispose();
    restored?.dispose();
    document.getElementById("source")!.replaceChildren();
    document.getElementById("restored")!.replaceChildren();
    const source = create("source", data => originalReports.push(data));
    const target = create("restored", data => restoredReports.push(data));
    original = source.terminal;
    restored = target.terminal;
    selectionCopy = attachTerminalSelectionCopy(restored);
    if (options.tail) await write(original, "history row\r\n".repeat(2200));
    if (options.alternate) await write(original, "\x1b[?1049h");
    await write(original, "selectable text for mouse test\r\nsecond row\r\n" + sequence);
    snapshot = options.legacy ? source.addon.serialize() : serializeTerminalSnapshot(original, source.addon);
    if (options.tail) snapshot = snapshot.split("\n").slice(-2000).join("\n");
    if (options.preexisting) await write(restored, "\x1b[?1003h\x1b[?1016h");
    await write(restored, restoreTerminalSnapshot(snapshot));
    originalReports = [];
    restoredReports = [];
    return api.state();
  },
  clear() { originalReports = []; restoredReports = []; },
  readCopy() { return selectionCopy.read(); },
  clearSelection() { restored.clearSelection(); },
  state() {
    return {
      original: {
        tracking: original.modes.mouseTrackingMode, encoding: encoding(original), reports: originalReports,
        selected: original.hasSelection(), text: original.getSelection(), buffer: original.buffer.active.type,
      },
      restored: {
        tracking: restored.modes.mouseTrackingMode, encoding: encoding(restored), reports: restoredReports,
        selected: restored.hasSelection(), text: restored.getSelection(), buffer: restored.buffer.active.type,
      },
      snapshotHasEncoding: /\x1b\[\?1006/.test(snapshot),
      selected: restored.hasSelection(),
    };
  },
  async writeRestored(sequence: string) { await write(restored, sequence); },
  async resetAndRoundTrip() {
    original.reset();
    const addon = new SerializeAddon();
    original.loadAddon(addon);
    await write(restored, serializeTerminalSnapshot(original, addon));
    addon.dispose();
    return api.state();
  },
};

Object.assign(window, { mouseSnapshotTest: api });
