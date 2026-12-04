import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { getCliAdapter, type RuntimeModelInfo } from "./cliAdapters/index.ts";
import { findMatchingModel, sameModelId } from "./modelPicker";
import type { JsonObject, JsonValue, ModelOption, TerminalModelCatalog } from "./protocol";

export type ModelSwitchError = "modelSwitchFailed" | "modelSwitchUnconfirmed";

const REFRESH_DELAY_MS = 1200;
const CONFIRM_TIMEOUT_MS = 10_000;

type OptimisticModelState = {
  scope: string;
  token: number;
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
    const defaultEffort = typeof entry.defaultEffort === "string" && entry.defaultEffort.trim()
      ? entry.defaultEffort.trim().toLowerCase() : undefined;
    models.push({
      id,
      label,
      ...(description ? { description } : {}),
      ...(efforts !== undefined ? { efforts } : {}),
      ...(defaultEffort ? { defaultEffort } : {}),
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
  switchError?: ModelSwitchError;
  currentModel: string;
  currentEffort: string;
  models: ModelOption[];
  availableEfforts: string[];
  switchModel: (modelId: string) => Promise<boolean>;
  switchEffort: (effort: string) => Promise<boolean>;
  refresh: () => void;
  clearSwitchError?: () => void;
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
  const [switchError, setSwitchError] = useState<ModelSwitchError | undefined>(undefined);

  const mounted = useRef(true);
  const flightId = useRef(0);
  const switchToken = useRef(0);
  const awaitingRefreshToken = useRef(0);
  const switchingRef = useRef(false);
  const refreshTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const confirmTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const optimisticRef = useRef<OptimisticModelState | null>(null);
  optimisticRef.current = optimistic;
  const activeScope = useRef(requestScope);
  activeScope.current = requestScope;
  const runRef = useRef(run);
  runRef.current = run;
  const switchCommandRef = useRef(onSwitchCommand);
  switchCommandRef.current = onSwitchCommand;

  const armConfirmTimeout = useCallback((token: number) => {
    clearTimeout(confirmTimer.current);
    confirmTimer.current = setTimeout(() => {
      if (!mounted.current || optimisticRef.current?.token !== token) return;
      optimisticRef.current = null;
      setOptimistic((current) => (current?.token === token ? null : current));
      setSwitchError("modelSwitchUnconfirmed");
    }, CONFIRM_TIMEOUT_MS);
  }, []);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      clearTimeout(refreshTimer.current);
      clearTimeout(confirmTimer.current);
    };
  }, []);

  useEffect(() => {
    clearTimeout(refreshTimer.current);
    clearTimeout(confirmTimer.current);
    awaitingRefreshToken.current = 0;
    optimisticRef.current = null;
    setCatalogState({ scope: requestScope, catalog: null });
    setOptimistic(null);
    setSwitchError(undefined);
  }, [requestScope]);

  const clearSwitchError = useCallback(() => {
    setSwitchError(undefined);
  }, []);

  const refresh = useCallback(() => {
    setSwitchError(undefined);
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
        const pending = optimisticRef.current;
        if (pending && pending.scope === scopedAtStart && awaitingRefreshToken.current === pending.token) {
          awaitingRefreshToken.current = 0;
          const modelConfirmed = pending.model === undefined
            || (parsed?.currentModel !== undefined
              && (sameModelId(parsed.currentModel, pending.model) || parsed.currentModel !== pending.baseCatalogModel));
          const effortConfirmed = pending.effort === undefined
            || (parsed?.currentEffort !== undefined
              && (parsed.currentEffort === pending.effort || parsed.currentEffort !== pending.baseCatalogEffort));
          if (modelConfirmed && effortConfirmed) {
            clearTimeout(confirmTimer.current);
          } else {
            armConfirmTimeout(pending.token);
          }
        }
      } catch {
        if (!mounted.current || flightId.current !== id || activeScope.current !== scopedAtStart) return;
        setCatalogState((prev) => (prev.scope === scopedAtStart ? prev : { scope: scopedAtStart, catalog: null }));
        const pending = optimisticRef.current;
        if (pending && pending.scope === scopedAtStart && awaitingRefreshToken.current === pending.token) {
          awaitingRefreshToken.current = 0;
          armConfirmTimeout(pending.token);
        }
      } finally {
        if (mounted.current && flightId.current === id && activeScope.current === scopedAtStart) {
          setLoading(false);
        }
      }
    })();
  }, [enabled, adapter.supportsModelSwitch, canListModels, projectId, worktreeId, sessionId, requestScope, refreshTick, armConfirmTimeout]);

  const catalog = catalogState.scope === requestScope ? catalogState.catalog : null;
  const scopedOptimistic = optimistic && optimistic.scope === requestScope ? optimistic : null;

  useEffect(() => {
    if (!scopedOptimistic) return;
    const modelResolved = scopedOptimistic.model === undefined
      || Boolean(
        runtimeModel?.model
        && (!scopedOptimistic.baseRuntimeModel || !sameModelId(runtimeModel.model, scopedOptimistic.baseRuntimeModel)),
      );
    const effortResolved = scopedOptimistic.effort === undefined
      || runtimeModel?.effort !== scopedOptimistic.baseRuntimeEffort
      || (modelResolved && runtimeModel?.effort === scopedOptimistic.effort);
    if (modelResolved && effortResolved) {
      clearTimeout(confirmTimer.current);
      if (awaitingRefreshToken.current === scopedOptimistic.token) awaitingRefreshToken.current = 0;
      setSwitchError(undefined);
      setOptimistic((current) => (current === scopedOptimistic ? null : current));
    }
  }, [scopedOptimistic, runtimeModel?.model, runtimeModel?.effort]);

  const optimisticModelStaleRuntime = scopedOptimistic?.model !== undefined
    && (!runtimeModel?.model || sameModelId(runtimeModel.model, scopedOptimistic.baseRuntimeModel));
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
    const selected = findMatchingModel(models, currentModel);
    if (Array.isArray(selected?.efforts)) return selected.efforts;
    if (catalog?.defaultEfforts?.length) return catalog.defaultEfforts;
    return [...adapter.defaultEfforts];
  }, [adapter, models, currentModel, catalog]);

  const scheduleRefresh = useCallback(() => {
    clearTimeout(refreshTimer.current);
    refreshTimer.current = setTimeout(() => {
      if (mounted.current) setRefreshTick((tick) => tick + 1);
    }, REFRESH_DELAY_MS);
  }, []);

  const switchModel = useCallback(async (modelId: string): Promise<boolean> => {
    if (!adapter.supportsModelSwitch || switchingRef.current) return false;
    const cleanId = modelId.trim();
    const nextOption = findMatchingModel(models, cleanId);
    const nextEfforts = Array.isArray(nextOption?.efforts)
      ? nextOption.efforts
      : (catalog?.defaultEfforts?.length ? catalog.defaultEfforts : adapter.defaultEfforts);
    const nextEffort = adapter.modelSwitchSetsEffort
      ? (currentEffort && nextEfforts.includes(currentEffort)
          ? currentEffort
          : (nextOption?.defaultEffort && nextEfforts.includes(nextOption.defaultEffort)
              ? nextOption.defaultEffort
              : undefined))
      : undefined;
    const command = adapter.buildModelSwitchCommand(cleanId, nextEffort);
    if (!command) return false;
    switchingRef.current = true;
    setSwitching(true);
    setSwitchError(undefined);
    clearTimeout(confirmTimer.current);
    const prevOptimistic = optimisticRef.current;
    const token = ++switchToken.current;
    const nextOptimistic: OptimisticModelState = {
      scope: requestScope,
      token,
      model: cleanId,
      ...(nextEffort ? { effort: nextEffort } : {}),
      baseRuntimeModel: runtimeModel?.model,
      baseCatalogModel: catalog?.currentModel,
      baseRuntimeEffort: runtimeModel?.effort,
      baseCatalogEffort: catalog?.currentEffort,
    };
    optimisticRef.current = nextOptimistic;
    setOptimistic(nextOptimistic);
    try {
      const ok = await switchCommandRef.current(command);
      if (!mounted.current || activeScope.current !== requestScope) return ok;
      if (!ok) {
        optimisticRef.current = prevOptimistic;
        setOptimistic(prevOptimistic);
        setSwitchError("modelSwitchFailed");
        return false;
      }
      if (canListModels) {
        awaitingRefreshToken.current = token;
        scheduleRefresh();
      } else {
        armConfirmTimeout(token);
      }
      return true;
    } catch {
      if (mounted.current && activeScope.current === requestScope) {
        optimisticRef.current = prevOptimistic;
        setOptimistic(prevOptimistic);
        setSwitchError("modelSwitchFailed");
      }
      return false;
    } finally {
      switchingRef.current = false;
      if (mounted.current) setSwitching(false);
    }
  }, [adapter, models, catalog, currentEffort, requestScope, runtimeModel, canListModels, scheduleRefresh, armConfirmTimeout]);

  const switchEffort = useCallback(async (effort: string): Promise<boolean> => {
    if (!adapter.supportsModelSwitch || !adapter.supportsEffortSwitch || switchingRef.current) return false;
    const command = adapter.buildEffortSwitchCommand(effort, currentModel);
    if (!command) return false;
    switchingRef.current = true;
    setSwitching(true);
    setSwitchError(undefined);
    clearTimeout(confirmTimer.current);
    const cleanEffort = effort.trim().toLowerCase();
    const prevOptimistic = optimisticRef.current;
    const carriedModel = prevOptimistic?.scope === requestScope ? prevOptimistic.model : undefined;
    const token = ++switchToken.current;
    const nextOptimistic: OptimisticModelState = {
      scope: requestScope,
      token,
      ...(carriedModel ? { model: carriedModel } : {}),
      effort: cleanEffort,
      baseRuntimeModel: carriedModel ? prevOptimistic?.baseRuntimeModel : runtimeModel?.model,
      baseCatalogModel: carriedModel ? prevOptimistic?.baseCatalogModel : catalog?.currentModel,
      baseRuntimeEffort: runtimeModel?.effort,
      baseCatalogEffort: catalog?.currentEffort,
    };
    optimisticRef.current = nextOptimistic;
    setOptimistic(nextOptimistic);
    try {
      const ok = await switchCommandRef.current(command);
      if (!mounted.current || activeScope.current !== requestScope) return ok;
      if (!ok) {
        optimisticRef.current = prevOptimistic;
        setOptimistic(prevOptimistic);
        setSwitchError("modelSwitchFailed");
        return false;
      }
      if (canListModels) {
        awaitingRefreshToken.current = token;
        scheduleRefresh();
      } else {
        armConfirmTimeout(token);
      }
      return true;
    } catch {
      if (mounted.current && activeScope.current === requestScope) {
        optimisticRef.current = prevOptimistic;
        setOptimistic(prevOptimistic);
        setSwitchError("modelSwitchFailed");
      }
      return false;
    } finally {
      switchingRef.current = false;
      if (mounted.current) setSwitching(false);
    }
  }, [adapter, currentModel, requestScope, runtimeModel, catalog, canListModels, scheduleRefresh, armConfirmTimeout]);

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
    ...(switchError ? { switchError } : {}),
    currentModel,
    currentEffort,
    models,
    availableEfforts,
    switchModel,
    switchEffort,
    refresh,
    clearSwitchError,
  };
}
