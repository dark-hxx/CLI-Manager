import type { IBufferRange, Terminal } from "@xterm/xterm";

interface LocalSelection {
  range: IBufferRange;
  text: string;
}

export function attachTerminalSelectionCopy(terminal: Terminal) {
  const element = terminal.element;
  const owner = element?.ownerDocument;
  let completed: LocalSelection | undefined;

  const invalidate = () => {
    completed = undefined;
  };

  const currentSelection = () => {
    if (!completed || terminal.buffer.active.type !== "alternate") return;
    const current = terminal.getSelectionPosition();
    const { start, end } = completed.range;
    if (current && current.start.x === start.x && current.start.y === start.y
      && current.end.x === end.x && current.end.y === end.y) {
      return completed;
    }
  };

  const keepRightClickLocal = (event: MouseEvent) => {
    if (event.button === 2 && terminal.modes.mouseTrackingMode !== "none" && currentSelection()) {
      event.stopPropagation();
    }
  };

  const copyToEvent = (event: ClipboardEvent) => {
    const selection = currentSelection();
    if (!selection || !event.clipboardData) return;
    event.clipboardData.setData("text/plain", selection.text);
    event.preventDefault();
  };

  const finishSelection = (event: MouseEvent) => {
    if (event.button !== 0 || terminal.buffer.active.type !== "alternate") return;
    const range = terminal.getSelectionPosition();
    if (range) completed = { range, text: terminal.getSelection() };
  };

  const startSelection = (event: MouseEvent) => {
    if (event.button !== 0) return;
    invalidate();
    owner?.removeEventListener("mouseup", finishSelection);
    if (terminal.buffer.active.type === "alternate") {
      owner?.addEventListener("mouseup", finishSelection, { once: true });
    }
  };

  element?.addEventListener("mousedown", keepRightClickLocal, true);
  element?.addEventListener("mousedown", startSelection);
  element?.addEventListener("copy", copyToEvent);
  const selectionChange = terminal.onSelectionChange(invalidate);
  const resize = terminal.onResize(invalidate);

  return {
    read() {
      return currentSelection()?.text ?? terminal.getSelection();
    },
    dispose() {
      element?.removeEventListener("mousedown", keepRightClickLocal, true);
      element?.removeEventListener("mousedown", startSelection);
      element?.removeEventListener("copy", copyToEvent);
      owner?.removeEventListener("mouseup", finishSelection);
      selectionChange.dispose();
      resize.dispose();
      invalidate();
    },
  };
}
