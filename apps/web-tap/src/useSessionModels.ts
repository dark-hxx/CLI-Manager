import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { getCliAdapter, type RuntimeModelInfo } from "./cliAdapters/index.ts";
import type { JsonObject, JsonValue, ModelOption, TerminalModelCatalog } from "./protocol";

type OptimisticModelState = {
  scope: string;
  model?: string;
  effort?: string;
  baseRuntimeModel?: string;
  baseCatalogModel?: string;
  baseRuntimeEffort?: string;
  baseCatalogEffort?: string;
};

function parseModelCatalog(value: JsonValue): TerminalModelCatalog | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  const raw = value as Record<string, JsonValue>;
  const rawModels = Array.isArray(raw.models) ? raw.models : [];
  const models: ModelOption[] = [];
  const seen = new Set<string>();
  for (const item of rawModels) {
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const entry = item as Record<string, JsonValue>;
    const id = typeof entry.id === "string" ? entry.id.trim() : "";
    if (!id || seen.has(id)) continue;
    seen.add(id);
    const label = typeof entry.label === "string" && entry.label.trim() ? entry.label.trim() : id;
    const description = typeof entry.description === "string" && entry.description.trim()
      ? entry.description.trim() : undefined;
    const efforts = Array.isArray(entry.efforts)
      ? entry.efforts.filter((effort): effort is string => typeof effort === "string" && Boolean(effort.trim()))
        .map((effort) => effort.trim().toLowerCase())
      : undefined;
    models.push({
      id,
      label,
      ...(description ? { description } : {}),
      ...(efforts && efforts.length > 0 ? { efforts } : {}),
    });
  }
  const defaultEfforts = Array.isArray(raw.defaultEfforts)
    ? raw.defaultEfforts.filter((effort): effort is string => typeof effort === "string" && Boolean(effort.trim()))
      .map((effort) => effort.trim().toLowerCase())
    : [];
  return {
    available: raw.available === true,
    source: typeof raw.source === "string" ? raw.source : "",
    ...(typeof raw.currentModel === "string" && raw.currentModel.trim() ? { currentModel: raw.currentModel.trim() } : {}),
    ...(typeof raw.currentEffort === "string" && raw.currentEffort.trim()
      ? { currentEffort: raw.currentEffort.trim().toLowerCase() } : {}),
    models,
    defaultEfforts,
    ...(typeof raw.reason === "string" && raw.reason.trim() ? { reason: raw.reason.trim() } : {}),
  };
}

export type SessionModelsState = {
  supported: boolean;
  canListModels: boolean;
  effortSupported: boolean;
  canSwitchEffort: boolean;
  loading: boolean;
  switching: boolean;
  catalogAvailable: boolean;
  reason?: string;
  currentModel: string;
  currentEffort: string;
  models: ModelOption[];
  availableEfforts: string[];
  switchModel: (modelId: string) => Promise<boolean>;
  switchEffort: (effort: string) => Promise<boolean>;
  refresh: () => void;
};

/** Manage session model & reasoning effort catalog, runtime inference, and CLI switch commands. */
export function useSessionModels({
  enabled,
  scope,
  source,
  sessionId,
  projectId,
  worktreeId,
  capabilities,
  runtimeModel,
  run,
  onSwitchCommand,
}: {
  enabled: boolean;
  scope: string;
  source?: string | null;
  sessionId: string;
  projectId: string;
  worktreeId?: string | null;
  capabilities: readonly string[];
  runtimeModel?: RuntimeModelInfo | null;
  run: (kind: string, payload: JsonObject) => Promise<JsonValue>;
  onSwitchCommand: (command: string) => Promise<boolean>;
}): SessionModelsState {
  const adapter = getCliAdapter(source);
  const canListModels = capabilities.includes("terminal.models");
  const requestScope = JSON.stringify([scope, sessionId, projectId, worktreeId ?? "", adapter.id]);
  const [catalogState, setCatalogState] = useState<{ scope: string; catalog: TerminalModelCatalog | null }>({
    scope: requestScope,
    catalog: null,
  });
  const [loading, setLoading] = useState(false);
  const [switching, setSwitching] = useState(false);
  const [refreshTick, setRefreshTick] = useState(0);
  const [optimistic, setOptimistic] = useState<OptimisticModelState | null>(null);

  const mounted = useRef(true);
  const flightId = useRef(0);
  const switchingRef = useRef(false);
  const refreshTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const activeScope = useRef(requestScope);
  activeScope.current = requestScope;
  const runRef = useRef(run);
  runRef.current = run;
  const switchCommandRef = useRef(onSwitchCommand);
  switchCommandRef.current = onSwitchCommand;

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      clearTimeout(refreshTimer.current);
    };
  }, []);

  useEffect(() => {
    clearTimeout(refreshTimer.current);
    setCatalogState({ scope: requestScope, catalog: null });
    setOptimistic(null);
  }, [requestScope]);

  const refresh = useCallback(() => {
    setRefreshTick((tick) => tick + 1);
  }, []);

  useEffect(() => {
    if (!enabled || !adapter.supportsModelSwitch || !canListModels || !projectId) {
      setLoading(false);
      return;
    }
    const id = ++flightId.current;
    const scopedAtStart = requestScope;
    setLoading(true);
    void (async () => {
      try {
        const result = await runRef.current("terminal.models", {
          projectId,
          ...(worktreeId ? { worktreeId } : {}),
          sessionId,
        });
        if (!mounted.current || flightId.current !== id || activeScope.current !== scopedAtStart) return;
        const parsed = parseModelCatalog(result);
        setCatalogState({ scope: scopedAtStart, catalog: parsed });
      } catch {
        if (!mounted.current || flightId.current !== id || activeScope.current !== scopedAtStart) return;
        setCatalogState((prev) => (prev.scope === scopedAtStart ? prev : { scope: scopedAtStart, catalog: null }));
      } finally {
        if (mounted.current && flightId.current === id && activeScope.current === scopedAtStart) {
          setLoading(false);
        }
      }
    })();
  }, [enabled, adapter.supportsModelSwitch, canListModels, projectId, worktreeId, sessionId, requestScope, refreshTick]);

  const catalog = catalogState.scope === requestScope ? catalogState.catalog : null;
  const scopedOptimistic = optimistic && optimistic.scope === requestScope ? optimistic : null;

  useEffect(() => {
    if (!scopedOptimistic) return;
    const modelResolved = scopedOptimistic.model === undefined || runtimeModel?.model !== scopedOptimistic.baseRuntimeModel;
    const effortResolved = scopedOptimistic.effort === undefined
      || runtimeModel?.effort !== scopedOptimistic.baseRuntimeEffort
      || (modelResolved && runtimeModel?.effort === scopedOptimistic.effort);
    if (modelResolved && effortResolved) {
      setOptimistic((current) => (current === scopedOptimistic ? null : current));
    }
  }, [scopedOptimistic, runtimeModel?.model, runtimeModel?.effort]);

  const optimisticModelStaleRuntime = scopedOptimistic?.model !== undefined
    && runtimeModel?.model === scopedOptimistic.baseRuntimeModel;
  const catalogUpdatedModel = scopedOptimistic?.model !== undefined
    && catalog?.currentModel !== undefined
    && catalog.currentModel !== scopedOptimistic.baseCatalogModel;
  const activeOptimisticModel = optimisticModelStaleRuntime
    ? (catalogUpdatedModel ? catalog.currentModel : scopedOptimistic.model)
    : undefined;

  const optimisticEffortStaleRuntime = scopedOptimistic?.effort !== undefined
    && runtimeModel?.effort === scopedOptimistic.baseRuntimeEffort;
  const catalogUpdatedEffort = scopedOptimistic?.effort !== undefined
    && catalog?.currentEffort !== undefined
    && catalog.currentEffort !== scopedOptimistic.baseCatalogEffort;
  const activeOptimisticEffort = optimisticEffortStaleRuntime
    ? (catalogUpdatedEffort ? catalog.currentEffort : scopedOptimistic.effort)
    : undefined;

  const currentModel = activeOptimisticModel || runtimeModel?.model || catalog?.currentModel || "";
  const currentEffort = activeOptimisticEffort || runtimeModel?.effort || catalog?.currentEffort || "";

  const models = catalog?.models ?? [];
  const availableEfforts = useMemo(() => {
    if (!adapter.supportsEffortSwitch) return [];
    const selected = models.find((option) => option.id === currentModel);
    if (selected?.efforts?.length) return selected.efforts;
    if (catalog?.defaultEfforts?.length) return catalog.defaultEfforts;
    return [...adapter.defaultEfforts];
  }, [adapter, models, currentModel, catalog]);

  const scheduleRefresh = useCallback(() => {
    clearTimeout(refreshTimer.current);
    refreshTimer.current = setTimeout(() => {
      if (mounted.current) setRefreshTick((tick) => tick + 1);
    }, 1200);
  }, []);

  const switchModel = useCallback(async (modelId: string): Promise<boolean> => {
    if (!adapter.supportsModelSwitch || switchingRef.current) return false;
    const nextOption = models.find((option) => option.id === modelId.trim());
    const nextEfforts = nextOption?.efforts?.length
      ? nextOption.efforts
      : (catalog?.defaultEfforts?.length ? catalog.defaultEfforts : adapter.defaultEfforts);
    const nextEffort = currentEffort && nextEfforts.includes(currentEffort)
      ? currentEffort
      : nextEfforts[0];
    const command = adapter.buildModelSwitchCommand(modelId, nextEffort);
    if (!command) return false;
    switchingRef.current = true;
    setSwitching(true);
    const cleanId = modelId.trim();
    const prevOptimistic = optimistic;
    setOptimistic({
      scope: requestScope,
      model: cleanId,
      ...(nextEffort ? { effort: nextEffort } : {}),
      baseRuntimeModel: runtimeModel?.model,
      baseCatalogModel: catalog?.currentModel,
      baseRuntimeEffort: runtimeModel?.effort,
      baseCatalogEffort: catalog?.currentEffort,
    });
    try {
      const ok = await switchCommandRef.current(command);
      if (!mounted.current || activeScope.current !== requestScope) return ok;
      if (!ok) {
        setOptimistic(prevOptimistic);
        return false;
      }
      if (canListModels) scheduleRefresh();
      return true;
    } catch {
      if (mounted.current && activeScope.current === requestScope) setOptimistic(prevOptimistic);
      return false;
    } finally {
      switchingRef.current = false;
      if (mounted.current) setSwitching(false);
    }
  }, [adapter, models, catalog, currentEffort, optimistic, requestScope, runtimeModel, canListModels, scheduleRefresh]);

  const switchEffort = useCallback(async (effort: string): Promise<boolean> => {
    if (!adapter.supportsModelSwitch || !adapter.supportsEffortSwitch || switchingRef.current) return false;
    const command = adapter.buildEffortSwitchCommand(effort, currentModel);
    if (!command) return false;
    switchingRef.current = true;
    setSwitching(true);
    const cleanEffort = effort.trim().toLowerCase();
    const prevOptimistic = optimistic;
    setOptimistic({
      scope: requestScope,
      ...(currentModel ? { model: currentModel } : {}),
      effort: cleanEffort,
      baseRuntimeModel: runtimeModel?.model,
      baseCatalogModel: catalog?.currentModel,
      baseRuntimeEffort: runtimeModel?.effort,
      baseCatalogEffort: catalog?.currentEffort,
    });
    try {
      const ok = await switchCommandRef.current(command);
      if (!mounted.current || activeScope.current !== requestScope) return ok;
      if (!ok) {
        setOptimistic(prevOptimistic);
        return false;
      }
      if (canListModels) scheduleRefresh();
      return true;
    } catch {
      if (mounted.current && activeScope.current === requestScope) setOptimistic(prevOptimistic);
      return false;
    } finally {
      switchingRef.current = false;
      if (mounted.current) setSwitching(false);
    }
  }, [adapter, currentModel, optimistic, requestScope, runtimeModel, catalog, canListModels, scheduleRefresh]);

  const canSwitchEffort = useMemo(
    () => adapter.supportsEffortSwitch && availableEfforts.length > 0
      && availableEfforts.some((level) => Boolean(adapter.buildEffortSwitchCommand(level, currentModel))),
    [adapter, availableEfforts, currentModel],
  );

  return {
    supported: adapter.supportsModelSwitch,
    canListModels,
    effortSupported: adapter.supportsEffortSwitch && availableEfforts.length > 0,
    canSwitchEffort,
    loading,
    switching,
    catalogAvailable: Boolean(catalog?.available),
    reason: catalog?.reason,
    currentModel,
    currentEffort,
    models,
    availableEfforts,
    switchModel,
    switchEffort,
    refresh,
  };
}
