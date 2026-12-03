export type TerminalViewportSize = { cols: number; rows: number };
export type DesktopOwnershipChangeReason = "focus" | "blur" | "visibility";

type DesktopViewport = {
  visible: () => boolean;
  focused?: () => boolean;
  restore: () => void;
  dimensions: () => TerminalViewportSize | null;
};

// Register before asynchronous PTY subscription; hidden parsers do not own size.
const viewports = new Map<string, Map<symbol, DesktopViewport>>();
const ownershipListeners = new Set<(reason: DesktopOwnershipChangeReason) => void>();

export function registerDesktopViewport(sessionId: string, viewport: DesktopViewport): () => void {
  const entries = viewports.get(sessionId) ?? new Map<symbol, DesktopViewport>();
  const token = Symbol(sessionId);
  entries.set(token, viewport);
  viewports.set(sessionId, entries);
  return () => {
    entries.delete(token);
    if (!entries.size && viewports.get(sessionId) === entries) viewports.delete(sessionId);
  };
}

export function hasVisibleDesktopViewport(sessionId: string): boolean {
  return [...(viewports.get(sessionId)?.values() ?? [])].some((viewport) => viewport.visible());
}

export function hasFocusedDesktopViewport(sessionId: string): boolean {
  return [...(viewports.get(sessionId)?.values() ?? [])].some(
    (viewport) => viewport.visible() && (viewport.focused ? viewport.focused() : true),
  );
}

export function subscribeDesktopOwnershipChanges(
  listener: (reason: DesktopOwnershipChangeReason) => void,
): () => void {
  ownershipListeners.add(listener);
  return () => {
    ownershipListeners.delete(listener);
  };
}

export function notifyDesktopOwnershipChange(reason: DesktopOwnershipChangeReason): void {
  for (const listener of ownershipListeners) listener(reason);
}

export function getVisibleDesktopViewportSize(sessionId: string): TerminalViewportSize | null {
  const viewport = [...(viewports.get(sessionId)?.values() ?? [])].find((entry) => entry.visible());
  return viewport?.dimensions() ?? null;
}

export function restoreDesktopViewportSize(sessionId: string): void {
  const viewport = [...(viewports.get(sessionId)?.values() ?? [])].find((entry) => entry.visible());
  viewport?.restore();
}
