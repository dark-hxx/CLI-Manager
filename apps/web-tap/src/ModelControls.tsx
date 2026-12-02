import { useMemo, useRef, useState } from "react";
import { Check, ChevronDown, Cpu, Gauge, RefreshCw, Search } from "lucide-react";
import { useOverlay } from "./overlay";
import { modelName } from "./format";
import { type Translate } from "./i18n";
import type { SessionModelsState } from "./useSessionModels";

function isCoarsePointer(): boolean {
  return typeof matchMedia === "function" && matchMedia("(pointer: coarse)").matches;
}

function effortText(level: string, t: Translate): string {
  switch (level.toLowerCase()) {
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

  if (!models.supported) return null;

  const controlsDisabled = disabled || executing || models.switching;
  const activeModelOption = models.models.find((item) => item.id === models.currentModel);
  const activeModelLabel = activeModelOption?.label
    || (models.currentModel ? (modelName(models.currentModel) || models.currentModel) : t("selectModel"));
  const activeEffortLabel = models.currentEffort ? effortText(models.currentEffort, t) : t("effortLabel");
  const modelTitle = disabled
    ? t("selectModel")
    : executing
      ? t("modelSwitchDisabledWhileRunning")
      : activeModelLabel;
  const effortTitle = disabled
    ? t("selectEffort")
    : executing
      ? t("modelSwitchDisabledWhileRunning")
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
          className="tap-menu is-up-start tap-model-popover">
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
          </div>}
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
            <div className="tap-model-list" role="listbox" aria-label={t("modelLabel")}>
              {filteredModels.map((option) => {
                const selected = option.id === models.currentModel;
                const display = option.label || modelName(option.id) || option.id;
                return <button
                  key={option.id}
                  type="button"
                  role="option"
                  aria-selected={selected}
                  className={`tap-model-option${selected ? " is-selected" : ""}`}
                  onClick={() => pickModel(option.id)}>
                  <span className="tap-model-option-main">
                    <span className="tap-model-option-title">{display}</span>
                    {(option.description || option.id !== display) && (
                      <span className="tap-model-option-sub">
                        {option.description || option.id}
                      </span>
                    )}
                  </span>
                  {selected && <Check size={14} className="tap-model-check" aria-hidden />}
                </button>;
              })}
              {filteredModels.length === 0 && (
                <p className="tap-model-empty">{t("noModelsMatch")}</p>
              )}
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
          className="tap-menu is-up-start tap-model-popover is-effort">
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
