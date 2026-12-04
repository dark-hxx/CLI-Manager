import { useEffect, useMemo, useRef, useState } from "react";
import { Check, ChevronDown, Cpu, Gauge, RefreshCw, Search, X } from "lucide-react";
import { useOverlay } from "./overlay";
import { modelName } from "./format";
import { type Translate } from "./i18n";
import { findMatchingModel, formatModelMeta, groupModelOptions, sameModelId } from "./modelPicker";
import type { SessionModelsState } from "./useSessionModels";

function isCoarsePointer(): boolean {
  return typeof matchMedia === "function" && matchMedia("(pointer: coarse)").matches;
}

function effortText(level: string, t: Translate): string {
  switch (level.toLowerCase()) {
    case "none": return t("effortNone");
    case "minimal": return t("effortMinimal");
    case "low": return t("effortLow");
    case "medium": return t("effortMedium");
    case "high": return t("effortHigh");
    case "xhigh": return t("effortXhigh");
    case "max": return t("effortMax");
    default: return level;
  }
}

/** Compact AGY-style Model and Reasoning Effort pickers rendered inside Composer toolbar. */
export function ModelControls({ models, disabled, executing = false, t }: {
  models: SessionModelsState;
  disabled: boolean;
  executing?: boolean;
  t: Translate;
}) {
  const [modelOpen, setModelOpen] = useState(false);
  const [effortOpen, setEffortOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [customModel, setCustomModel] = useState("");
  const modelBox = useRef<HTMLDivElement>(null);
  const effortBox = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLDivElement>(null);

  useOverlay(modelBox, modelOpen, () => setModelOpen(false), { focus: !isCoarsePointer() });
  useOverlay(effortBox, effortOpen, () => setEffortOpen(false), { focus: !isCoarsePointer() });

  const filteredModels = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return models.models;
    return models.models.filter((item) =>
      item.id.toLowerCase().includes(needle)
      || item.label.toLowerCase().includes(needle)
      || (item.description?.toLowerCase().includes(needle) ?? false));
  }, [models.models, query]);

  const activeModelOption = useMemo(
    () => findMatchingModel(models.models, models.currentModel),
    [models.models, models.currentModel],
  );
  const activeMeta = useMemo(() => {
    if (activeModelOption) return formatModelMeta(activeModelOption, modelName(activeModelOption.id));
    if (!models.currentModel) return undefined;
    const display = modelName(models.currentModel) || models.currentModel;
    return {
      title: display,
      ...(models.currentModel !== display ? { sub: models.currentModel } : {}),
    };
  }, [activeModelOption, models.currentModel]);

  const groups = useMemo(
    () => query.trim()
      ? [{ label: "", options: filteredModels }]
      : groupModelOptions(filteredModels, t("modelGroupOther")),
    [filteredModels, query, t],
  );

  useEffect(() => {
    if (!modelOpen) return;
    const scrollToSelected = () => {
      listRef.current?.querySelector?.('[aria-selected="true"]')?.scrollIntoView?.({ block: "nearest" });
    };
    if (typeof requestAnimationFrame === "function") {
      const frame = requestAnimationFrame(scrollToSelected);
      return () => cancelAnimationFrame(frame);
    }
    scrollToSelected();
  }, [modelOpen, activeModelOption?.id, models.models.length]);

  if (!models.supported) return null;

  const controlsDisabled = disabled || executing || models.switching;
  const activeModelLabel = activeMeta?.title || t("selectModel");
  const activeEffortLabel = models.currentEffort ? effortText(models.currentEffort, t) : t("effortLabel");
  const switchErrorText = models.switchError ? t(models.switchError) : undefined;
  const modelTitle = disabled
    ? t("selectModel")
    : executing
      ? t("modelSwitchDisabledWhileRunning")
      : switchErrorText
        ? `${activeModelLabel} · ${switchErrorText}`
        : models.currentModel && models.currentModel !== activeModelLabel
          ? `${activeModelLabel} (${models.currentModel})`
          : activeModelLabel;
  const effortTitle = disabled
    ? t("selectEffort")
    : executing
      ? t("modelSwitchDisabledWhileRunning")
      : switchErrorText
        ? `${t("effortLabel")}: ${activeEffortLabel} · ${switchErrorText}`
        : `${t("effortLabel")}: ${activeEffortLabel}`;
  const canEffort = models.canSwitchEffort && !controlsDisabled;

  const pickModel = (id: string) => {
    setModelOpen(false);
    setQuery("");
    void models.switchModel(id);
  };

  const applyCustom = () => {
    const value = customModel.trim();
    if (!value || controlsDisabled) return;
    setCustomModel("");
    setModelOpen(false);
    setQuery("");
    void models.switchModel(value);
  };

  const pickEffort = (effort: string) => {
    setEffortOpen(false);
    void models.switchEffort(effort);
  };

  const renderOption = (option: (typeof models.models)[number]) => {
    const selected = Boolean(
      activeModelOption
        ? option.id === activeModelOption.id
        : sameModelId(option.id, models.currentModel),
    );
    const meta = formatModelMeta(option, modelName(option.id) || option.id);
    return <button
      key={option.id}
      type="button"
      role="option"
      aria-selected={selected}
      title={option.id}
      className={`tap-model-option${selected ? " is-selected" : ""}`}
      onClick={() => pickModel(option.id)}>
      <span className="tap-model-option-main">
        <span className="tap-model-option-top">
          <span className="tap-model-option-title">{meta.title}</span>
          {meta.tag && <span className="tap-model-tag">{meta.tag}</span>}
        </span>
        {meta.sub && <span className="tap-model-option-sub">{meta.sub}</span>}
      </span>
      {selected && <Check size={14} className="tap-model-check" aria-hidden />}
    </button>;
  };

  return <>
    <span className="tap-menu-anchor tap-model-anchor">
      <button
        type="button"
        className={`tap-model-pill${models.currentModel ? " has-value" : ""}`}
        aria-label={t("selectModel")}
        aria-haspopup="dialog"
        aria-expanded={modelOpen}
        title={modelTitle}
        disabled={controlsDisabled}
        onPointerDown={(event) => event.preventDefault()}
        onClick={() => {
          const opening = !modelOpen;
          setEffortOpen(false);
          setQuery("");
          setModelOpen(opening);
          if (opening && models.canListModels && !models.loading && (!models.catalogAvailable || models.models.length === 0)) {
            models.refresh();
          }
        }}>
        <Cpu size={13} aria-hidden />
        <span className="tap-model-pill-label">{activeModelLabel}</span>
        <ChevronDown size={12} aria-hidden />
      </button>
      {modelOpen && <>
        <div className="tap-menu-scrim" onClick={() => setModelOpen(false)} aria-hidden />
        <div
          ref={modelBox}
          role="dialog"
          aria-label={t("selectModel")}
          tabIndex={-1}
          className="tap-menu is-up-end tap-model-popover">
          <div className="tap-model-header">
            <span className="tap-model-header-title">{t("modelLabel")}</span>
            {models.canListModels && (
              <button
                type="button"
                className="tap-icon is-small tap-model-refresh"
                aria-label={t("refreshModels")}
                title={t("refreshModels")}
                disabled={models.loading}
                onPointerDown={(event) => event.preventDefault()}
                onClick={() => models.refresh()}>
                <RefreshCw size={13} className={models.loading ? "tap-spin" : undefined} aria-hidden />
              </button>
            )}
          </div>
          {models.currentModel && activeMeta && (
            <div className="tap-model-current" title={models.currentModel}>
              <span className="tap-model-current-kicker">{t("currentModelLabel")}</span>
              <span className="tap-model-current-main">
                <span className="tap-model-current-name">{activeMeta.title}</span>
                {activeMeta.tag && <span className="tap-model-tag">{activeMeta.tag}</span>}
              </span>
              {models.currentModel !== activeMeta.title && (
                <code className="tap-model-current-id">{models.currentModel}</code>
              )}
            </div>
          )}
          {models.models.length > 6 && <div className="tap-model-search-row">
            <Search size={13} aria-hidden />
            <input
              type="search"
              className="tap-model-search"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder={t("searchModels")}
              aria-label={t("searchModels")}
            />
            {query && (
              <button
                type="button"
                className="tap-model-search-clear"
                aria-label={t("clearSearch")}
                title={t("clearSearch")}
                onPointerDown={(event) => event.preventDefault()}
                onClick={() => setQuery("")}>
                <X size={12} aria-hidden />
              </button>
            )}
          </div>}
          {switchErrorText && (
            <p className="tap-model-note" role="status">{switchErrorText}</p>
          )}
          {models.models.length === 0 && (
            <p className="tap-model-note">
              {models.loading
                ? t("modelCatalogLoading")
                : !models.canListModels
                  ? t("modelCatalogNeedsHostUpdate")
                  : t("modelCatalogRetryHint")}
            </p>
          )}
          {models.models.length > 0 && (
            <div ref={listRef} className="tap-model-list" role="listbox" aria-label={t("modelLabel")}>
              {filteredModels.length === 0
                ? <p className="tap-model-empty">{t("noModelsMatch")}</p>
                : groups.map((group, groupIndex) => (
                  group.label
                    ? <div key={group.label} className="tap-model-group">
                      <div className="tap-model-group-label">{group.label}</div>
                      {group.options.map(renderOption)}
                    </div>
                    : <div key={`flat-${groupIndex}`} className="tap-model-group">
                      {group.options.map(renderOption)}
                    </div>
                ))}
            </div>
          )}
          <div className="tap-model-custom">
            <input
              type="text"
              className="tap-model-custom-input"
              value={customModel}
              onChange={(event) => setCustomModel(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  event.stopPropagation();
                  applyCustom();
                }
              }}
              placeholder={t("customModelPlaceholder")}
              aria-label={t("customModelPlaceholder")}
            />
            <button
              type="button"
              className="tap-model-custom-apply"
              disabled={!customModel.trim() || controlsDisabled}
              onClick={applyCustom}>
              {t("apply")}
            </button>
          </div>
        </div>
      </>}
    </span>

    {models.effortSupported && <span className="tap-menu-anchor tap-model-anchor">
      <button
        type="button"
        className={`tap-model-pill is-effort${models.currentEffort ? " has-value" : ""}`}
        aria-label={t("selectEffort")}
        aria-haspopup="dialog"
        aria-expanded={effortOpen}
        title={effortTitle}
        disabled={!canEffort}
        onPointerDown={(event) => event.preventDefault()}
        onClick={() => {
          setModelOpen(false);
          setEffortOpen((open) => !open);
        }}>
        <Gauge size={13} aria-hidden />
        <span className="tap-model-pill-label">{activeEffortLabel}</span>
        <ChevronDown size={12} aria-hidden />
      </button>
      {effortOpen && <>
        <div className="tap-menu-scrim" onClick={() => setEffortOpen(false)} aria-hidden />
        <div
          ref={effortBox}
          role="dialog"
          aria-label={t("selectEffort")}
          tabIndex={-1}
          className="tap-menu is-up-end tap-model-popover is-effort">
          {switchErrorText && (
            <p className="tap-model-note" role="status">{switchErrorText}</p>
          )}
          <div className="tap-model-list" role="listbox" aria-label={t("effortLabel")}>
            {models.availableEfforts.map((level) => {
              const selected = level === models.currentEffort;
              return <button
                key={level}
                type="button"
                role="option"
                aria-selected={selected}
                className={`tap-model-option${selected ? " is-selected" : ""}`}
                onClick={() => pickEffort(level)}>
                <span className="tap-model-option-main">
                  <span className="tap-model-option-title">{effortText(level, t)}</span>
                  <span className="tap-model-option-sub">{level}</span>
                </span>
                {selected && <Check size={14} className="tap-model-check" aria-hidden />}
              </button>;
            })}
          </div>
        </div>
      </>}
    </span>}
  </>;
}
