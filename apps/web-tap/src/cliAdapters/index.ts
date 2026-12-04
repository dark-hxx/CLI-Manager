import { claudeAdapter } from "./claude.ts";
import { codexAdapter } from "./codex.ts";
import { genericAdapter } from "./generic.ts";
import type { CliAdapter } from "./types.ts";

export type { CliAdapter, RuntimeModelInfo } from "./types.ts";
export { claudeAdapter } from "./claude.ts";
export { codexAdapter } from "./codex.ts";
export { genericAdapter } from "./generic.ts";

const registry = new Map<string, CliAdapter>([
  [claudeAdapter.id, claudeAdapter],
  [codexAdapter.id, codexAdapter],
  [genericAdapter.id, genericAdapter],
]);

/** Register or override a CLI adapter by its normalized `id`. */
export function registerCliAdapter(adapter: CliAdapter): void {
  const key = adapter.id.trim().toLowerCase();
  if (!key) throw new Error("cli_adapter_id_required");
  registry.set(key, adapter);
}

/** Remove a dynamically registered adapter (built-in fallback remains `genericAdapter`). */
export function unregisterCliAdapter(id: string): void {
  const key = id.trim().toLowerCase();
  if (key && key !== genericAdapter.id) registry.delete(key);
}

/** Return all registered CLI adapters. */
export function listCliAdapters(): CliAdapter[] {
  return [...registry.values()];
}

const CODEX_SOURCE_PATTERN = /(?:^|[\s"'&;|()/\\])codex(?:\.(?:cmd|exe|bat|ps1))?(?:$|[\s"'&;|()])/i;
const CLAUDE_SOURCE_PATTERN = /(?:^|[\s"'&;|()/\\])claude(?:-code)?(?:\.(?:cmd|exe|bat|ps1))?(?:$|[\s"'&;|()])/i;

/** Resolve an adapter by session/project CLI source; unknown sources fall back to `genericAdapter`. */
export function getCliAdapter(source: string | null | undefined): CliAdapter {
  const key = (source ?? "").trim().toLowerCase();
  if (!key) return genericAdapter;
  const direct = registry.get(key);
  if (direct) return direct;
  if (CODEX_SOURCE_PATTERN.test(key)) return registry.get("codex") ?? codexAdapter;
  if (CLAUDE_SOURCE_PATTERN.test(key)) return registry.get("claude") ?? claudeAdapter;
  return genericAdapter;
}
