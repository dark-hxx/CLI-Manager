import { SettingsSection } from "../SettingsPrimitives";
import { useEffect, useMemo, useState } from "react";
import {
  Badge,
  Box,
  Button,
  Group,
  Select,
  Stack,
  Switch,
  Text,
  Textarea,
  TextInput,
  ThemeIcon,
} from "@mantine/core";
import { invoke } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { RefreshCw } from "lucide-react";
import { toast } from "sonner";
import { debugConsoleWarn } from "../../../../shared/platform/debugConsole";
import {
  HISTORY_SOURCE_DESCRIPTORS,
  createHistorySourceInstanceId,
  inferHistorySourceEnvironment,
  type HistoryCapabilityState,
  type HistorySourceDescriptor,
  type HistorySourceId,
} from "../../../../shared/lib/historySources";
import { getLanguageLocale, pickByLanguage, useI18n, type TranslationKey } from "../../../../shared/i18n/index";
import type { HistoryTitleProviderOption } from "../../../../shared/types/index";
import { useHistorySourceSettingsStore } from "../../../history/api/historySourceSettingsStore";
import { useHistoryStore } from "../../../history/index";
import {
  getHistorySmartTitleCustomPromptByteLength,
  HISTORY_SMART_TITLE_CUSTOM_PROMPT_MAX_BYTES,
  useSettingsStore,
} from "../../../../shared/preferences/settingsStore";
import { CliToolIcon } from "../../../../shared/ui/CliToolIcon";
import type { CliToolIconKey } from "../../../../shared/lib/cliTools";
import KimiMono from "@lobehub/icons/es/Kimi/components/Mono";
import { useAppConfirm } from "../../../../shared/ui/useAppConfirm";

// 按历史来源显式映射工具品牌，新增来源时由类型检查要求补齐图标。
const HISTORY_SOURCE_ICONS = {
  claude: "claude-code",
  codex: "codex",
  gemini: "gemini-cli",
  copilot: "copilot",
  antigravity: "antigravity",
  grok: "grok",
  kimi: "kimi",
  pi: "pi",
  opencode: "opencode",
  kiro: "kiro",
  cursor: "cursor",
  cline: "cline",
} satisfies Record<HistorySourceId, CliToolIconKey>;

// 标题供应选项的分组顺序，与 Native Provider 设置页的 Tab 顺序一致。
const TITLE_PROVIDER_APP_TYPES = ["claude", "codex", "grokbuild"] as const;

function capabilityColor(state: HistoryCapabilityState): string {
  if (state === "supported") return "green";
  if (state === "planned") return "yellow";
  return "gray";
}

function sourcePath(descriptor: HistorySourceDescriptor, locations: Record<string, string> | undefined): string {
  const slot = descriptor.locations[0];
  return slot ? locations?.[slot.id] ?? "" : "";
}

function buildSourceSettings(descriptor: HistorySourceDescriptor, path: string) {
  const slot = descriptor.locations[0];
  const trimmed = path.trim();
  return {
    enabled: true,
    activeInstance: {
      id: createHistorySourceInstanceId(descriptor.id),
      environment: inferHistorySourceEnvironment(trimmed),
      locations: slot ? { [slot.id]: trimmed } : {},
    },
  };
}

interface HistorySourceValidateResult {
  valid: boolean;
  normalizedLocations: Record<string, string>;
  warnings: string[];
  errors: string[];
}

interface HistorySourceCandidate {
  sourceId: HistorySourceId;
  locationId: string;
  path: string;
  reason: string;
}

interface HistoryBackupRootStatus {
  root: string;
  environmentKind: string;
  environmentKey: string;
  maxBytes: number;
  retentionDays: number;
  totalBytes: number;
  retainedEntries: number;
  protectedEntries: number;
}

interface HistoryBackupRecoveryPlan {
  manifestPath?: string | null;
  backupPath: string;
  originalPath: string;
  canRestore: boolean;
  requiredToolClosed: boolean;
  conflict?: string | null;
  actions: string[];
}

interface HistoryBackupRestoreCandidate {
  originalPath: string;
  source: string;
  sourceSessionId: string;
  mutationKind: string;
  createdAt: number;
  state: string;
  backupPath: string;
  manifestPath: string;
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KiB", "MiB", "GiB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(unit === 0 ? 0 : 1)} ${units[unit]}`;
}

function formatBackupTime(timestamp: number, language: string): string {
  if (!Number.isFinite(timestamp) || timestamp <= 0) return "-";
  return new Intl.DateTimeFormat(getLanguageLocale(language as "zh-CN" | "zh-TW" | "en-US"), {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  }).format(new Date(timestamp));
}

function validationMessage(code: string, text: (zh: string, en: string) => string): string {
  if (code.startsWith("missing_required_location:")) return text("缺少必填读取位置", "Required read location is missing");
  if (code.startsWith("location_not_directory:")) return text("读取位置必须是目录", "Read location must be a directory");
  if (code.startsWith("location_not_file:")) return text("读取位置必须是文件", "Read location must be a file");
  if (code === "claude_projects_dir_not_found") return text("未发现 Claude projects 目录，后续可能无法解析历史", "Claude projects directory was not found; history parsing may fail later");
  if (code === "codex_sessions_not_found") return text("未发现 Codex sessions/history.jsonl，后续可能无法解析历史", "Codex sessions/history.jsonl was not found; history parsing may fail later");
  if (code === "kimi_sessions_not_found") return text("未发现 Kimi Code sessions 或 session_index.jsonl，后续可能无法解析历史", "Kimi Code sessions or session_index.jsonl was not found; history parsing may fail later");
  return code;
}

interface HistorySourceSettingsPageProps {
  onOpenNativeProviderSettings?: () => void;
}

export function HistorySourceSettingsPage({ onOpenNativeProviderSettings }: HistorySourceSettingsPageProps = {}) {
  const { language, t } = useI18n();
  const { confirm, confirmDialog } = useAppConfirm();
  const text = (zh: string, en: string) => pickByLanguage(language, zh, en);
  const { loaded, settings, load, setSourceSettings, clearSource } = useHistorySourceSettingsStore();
  const cancelAutomaticSmartTitles = useHistoryStore((state) => state.cancelAutomaticSmartTitles);
  const { historySmartTitle, update: updateSetting } = useSettingsStore();
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [detectingSourceId, setDetectingSourceId] = useState<HistorySourceId | null>(null);
  const [backupStatus, setBackupStatus] = useState<HistoryBackupRootStatus | null>(null);
  const [backupBusy, setBackupBusy] = useState(false);
  const [restoreCandidates, setRestoreCandidates] = useState<HistoryBackupRestoreCandidate[]>([]);
  const [restoreCandidatesLoading, setRestoreCandidatesLoading] = useState(false);
  const [restoreOriginalPath, setRestoreOriginalPath] = useState("");
  const [restoreSource, setRestoreSource] = useState("claude");
  const [restorePlan, setRestorePlan] = useState<HistoryBackupRecoveryPlan | null>(null);
  const [restoreBusy, setRestoreBusy] = useState(false);
  const [titleProviders, setTitleProviders] = useState<HistoryTitleProviderOption[]>([]);
  const [titleProvidersLoading, setTitleProvidersLoading] = useState(false);
  const [titleModelDraft, setTitleModelDraft] = useState("");
  const [titlePromptDraft, setTitlePromptDraft] = useState("");
  const [titlePromptSavingAction, setTitlePromptSavingAction] = useState<"save" | "restore" | null>(null);

  useEffect(() => {
    if (!loaded) void load();
  }, [loaded, load]);

  useEffect(() => {
    const nextDrafts: Record<string, string> = {};
    for (const descriptor of HISTORY_SOURCE_DESCRIPTORS) {
      nextDrafts[descriptor.id] = sourcePath(descriptor, settings[descriptor.id]?.activeInstance?.locations);
    }
    setDrafts(nextDrafts);
  }, [settings]);

  const loadBackupStatus = async () => {
    const status = await invoke<HistoryBackupRootStatus>("history_backup_get_root_status");
    setBackupStatus(status);
  };

  const loadRestoreCandidates = async () => {
    setRestoreCandidatesLoading(true);
    try {
      const candidates = await invoke<HistoryBackupRestoreCandidate[]>("history_backup_list_restore_candidates");
      setRestoreCandidates(candidates);
    } finally {
      setRestoreCandidatesLoading(false);
    }
  };

  useEffect(() => {
    void Promise.all([loadBackupStatus(), loadRestoreCandidates()]).catch((error) => {
      debugConsoleWarn("Failed to load history backup state", error);
    });
  }, []);

  useEffect(() => {
    let cancelled = false;
    setTitleProvidersLoading(true);
    void invoke<HistoryTitleProviderOption[]>("history_title_list_providers")
      .then((providers) => {
        if (!cancelled) setTitleProviders(providers);
      })
      .catch(() => {
        if (!cancelled) setTitleProviders([]);
      })
      .finally(() => {
        if (!cancelled) setTitleProvidersLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (restoreCandidates.length === 0) {
      setRestoreOriginalPath("");
      setRestorePlan(null);
      return;
    }
    const selected = restoreCandidates.find((candidate) => candidate.originalPath === restoreOriginalPath);
    if (selected) {
      setRestoreSource(selected.source);
      return;
    }
    const first = restoreCandidates[0];
    setRestoreOriginalPath(first.originalPath);
    setRestoreSource(first.source);
    setRestorePlan(null);
  }, [restoreCandidates, restoreOriginalPath]);

  const handleBackupCleanup = async () => {
    try {
      setBackupBusy(true);
      const status = await invoke<HistoryBackupRootStatus>("history_backup_cleanup");
      setBackupStatus(status);
      await loadRestoreCandidates();
      toast.success(t("historySources.backup.cleanupSuccess"));
    } catch (error) {
      toast.error(t("historySources.backup.cleanupFailed"), {
        description: error instanceof Error ? error.message : String(error),
      });
    } finally {
      setBackupBusy(false);
    }
  };

  const handleBuildRestorePlan = async () => {
    const originalPath = restoreOriginalPath.trim();
    if (!originalPath) {
      toast.error(t("historySources.backup.restorePathRequired"));
      return;
    }
    try {
      setRestoreBusy(true);
      const plan = await invoke<HistoryBackupRecoveryPlan>("history_backup_build_restore_plan", {
        originalPath,
        source: restoreSource.trim() || undefined,
      });
      setRestorePlan(plan);
      if (plan.canRestore) {
        toast.success(t("historySources.backup.restorePlanReady"));
      } else {
        toast.warning(t("historySources.backup.restorePlanBlocked"), {
          description: restoreConflictText(plan.conflict) || undefined,
        });
      }
    } catch (error) {
      toast.error(t("historySources.backup.restorePlanFailed"), {
        description: error instanceof Error ? error.message : String(error),
      });
    } finally {
      setRestoreBusy(false);
    }
  };

  const handleExecuteRestore = async () => {
    const originalPath = restoreOriginalPath.trim();
    if (!originalPath) {
      toast.error(t("historySources.backup.restorePathRequired"));
      return;
    }
    const confirmed = await confirm({
      title: t("historySources.backup.restore"),
      message: t("historySources.backup.restoreConfirm"),
      danger: true,
    });
    if (!confirmed) return;
    try {
      setRestoreBusy(true);
      const plan = await invoke<HistoryBackupRecoveryPlan>("history_backup_execute_restore", {
        originalPath,
        source: restoreSource.trim() || undefined,
      });
      setRestorePlan(plan);
      await loadBackupStatus();
      await loadRestoreCandidates();
      toast.success(t("historySources.backup.restoreSuccess"));
    } catch (error) {
      toast.error(t("historySources.backup.restoreFailed"), {
        description: error instanceof Error ? error.message : String(error),
      });
    } finally {
      setRestoreBusy(false);
    }
  };

  const handleExportRestoreManifest = async () => {
    const backupPath = restorePlan?.backupPath;
    if (!backupPath) return;
    try {
      const manifestPath = restorePlan?.manifestPath
        ?? await invoke<string>("history_backup_export_manifest", { backupPath });
      await invoke("open_folder_in_explorer", { path: manifestPath, openFile: true });
    } catch (error) {
      toast.error(t("historySources.backup.exportManifestFailed"), {
        description: error instanceof Error ? error.message : String(error),
      });
    }
  };

  const activeCount = useMemo(
    () => HISTORY_SOURCE_DESCRIPTORS.filter((descriptor) => settings[descriptor.id]?.enabled).length,
    [settings]
  );

  const selectedRestoreCandidate = useMemo(
    () => restoreCandidates.find((candidate) => candidate.originalPath === restoreOriginalPath) ?? null,
    [restoreCandidates, restoreOriginalPath]
  );
  const restoreMutationLabel = (kind: string) => {
    if (kind === "delete" || kind === "sessionDelete") return t("history.edit.op.delete");
    if (kind === "insert") return t("history.edit.op.insert");
    if (kind === "restore") return t("history.edit.op.restore");
    return t("history.edit.op.edit");
  };
  const restoreCandidateOptions = useMemo(
    () => restoreCandidates.map((candidate) => ({
      value: candidate.originalPath,
      label: `${HISTORY_SOURCE_DESCRIPTORS.find((descriptor) => descriptor.id === candidate.source)
        ? t(HISTORY_SOURCE_DESCRIPTORS.find((descriptor) => descriptor.id === candidate.source)!.labelKey)
        : candidate.source} · ${candidate.sourceSessionId} · ${formatBackupTime(candidate.createdAt, language)}`,
    })),
    [language, restoreCandidates, t]
  );

  const handleRestoreCandidateChange = (originalPath: string | null) => {
    const candidate = restoreCandidates.find((item) => item.originalPath === originalPath);
    setRestoreOriginalPath(candidate?.originalPath ?? "");
    setRestoreSource(candidate?.source ?? "");
    setRestorePlan(null);
  };

  const handleOpenBackupRoot = async () => {
    if (!backupStatus?.root) return;
    try {
      await invoke("open_folder_in_explorer", { path: backupStatus.root });
    } catch (error) {
      toast.error(t("historySources.backup.openFailed"), {
        description: error instanceof Error ? error.message : String(error),
      });
    }
  };

  const restoreConflictText = (conflict: string | null | undefined) => {
    if (conflict === "history_target_tool_running") return t("historySources.backup.conflict.toolRunning");
    if (conflict === "history_backup_fingerprint_conflict") return t("historySources.backup.conflict.changed");
    if (conflict === "backup_not_found") return t("historySources.backup.conflict.backupMissing");
    if (conflict === "original_not_found") return t("historySources.backup.conflict.originalMissing");
    return conflict ?? "";
  };

  const handleBrowse = async (descriptor: HistorySourceDescriptor) => {
    const slot = descriptor.locations[0];
    const selected = await openDialog({
      directory: slot?.kind !== "database",
      multiple: false,
      title: text("选择历史读取位置", "Choose history read location"),
    });
    if (typeof selected === "string" && selected.trim()) {
      setDrafts((current) => ({ ...current, [descriptor.id]: selected }));
    }
  };

  const handleSave = async (descriptor: HistorySourceDescriptor) => {
    const path = drafts[descriptor.id]?.trim() ?? "";
    if (!path) {
      toast.error(text("请先填写历史读取位置", "Enter the history read location first"));
      return;
    }
    const slot = descriptor.locations[0];
    const result = await invoke<HistorySourceValidateResult>("history_sources_validate", {
      request: {
        sourceId: descriptor.id,
        locations: slot ? { [slot.id]: path } : {},
      },
    });
    if (!result.valid) {
      toast.error(text("历史读取位置无效", "Invalid history read location"), {
        description: result.errors.map((code) => validationMessage(code, text)).join("；"),
      });
      return;
    }
    const normalizedPath = slot ? result.normalizedLocations[slot.id] ?? path : path;
    await setSourceSettings(descriptor.id, buildSourceSettings(descriptor, normalizedPath));
    if (result.warnings.length > 0) {
      toast.warning(text("历史会话目录已保存，但存在提示", "History session location saved with warnings"), {
        description: result.warnings.map((code) => validationMessage(code, text)).join("；"),
      });
    } else {
      toast.success(text("历史会话目录已保存", "History session location saved"), { description: descriptor.defaultLabel });
    }
  };

  const handleDetect = async (descriptor: HistorySourceDescriptor) => {
    try {
      setDetectingSourceId(descriptor.id);
      const candidates = await invoke<HistorySourceCandidate[]>("history_sources_detect", {
        sourceId: descriptor.id,
      });
      const slot = descriptor.locations[0];
      const candidate = slot ? candidates.find((item) => item.locationId === slot.id) : candidates[0];
      if (!candidate) {
        toast.info(text("未检测到默认历史位置", "No default history location detected"));
        return;
      }
      setDrafts((current) => ({ ...current, [descriptor.id]: candidate.path }));
      toast.success(text("已填入检测到的候选位置，请确认后保存", "Detected candidate filled in; confirm and save"));
    } catch (error) {
      toast.error(text("检测历史会话目录失败", "Failed to detect history session location"), {
        description: error instanceof Error ? error.message : String(error),
      });
    } finally {
      setDetectingSourceId(null);
    }
  };

  const handleToggle = async (descriptor: HistorySourceDescriptor, enabled: boolean) => {
    const current = settings[descriptor.id];
    if (enabled && !current?.activeInstance) {
      await handleSave(descriptor);
      return;
    }
    await setSourceSettings(descriptor.id, {
      enabled,
      ...(current?.activeInstance ? { activeInstance: current.activeInstance } : {}),
    });
  };

  const handleClear = async (sourceId: HistorySourceId) => {
    await clearSource(sourceId);
    setDrafts((current) => ({ ...current, [sourceId]: "" }));
  };

  const titleProviderValue = historySmartTitle.providerAppType && historySmartTitle.providerId
    ? `${historySmartTitle.providerAppType}:${historySmartTitle.providerId}`
    : null;
  // 与供应商设置页一致：按 CLI 类型分组，选项文案为「供应商 · 模型 · 协议」。
  const titleProtocolLabel = (protocol: HistoryTitleProviderOption["protocol"]) => {
    if (protocol === "anthropic") return t("historySources.smartTitle.protocol.anthropic");
    if (protocol === "chat") return t("historySources.smartTitle.protocol.chat");
    if (protocol === "responses") return t("historySources.smartTitle.protocol.responses");
    return t("historySources.smartTitle.protocol.unknown");
  };
  const titleProviderOptions = titleProviders.map((provider) => ({
    value: `${provider.appType}:${provider.providerId}`,
    label: [
      provider.providerName,
      provider.modelId?.trim() || null,
      titleProtocolLabel(provider.protocol),
    ].filter(Boolean).join(" · "),
    disabled: !provider.ready && provider.reasonCode !== "provider_model_missing",
  }));
  const titleProviderGroups = TITLE_PROVIDER_APP_TYPES
    .map((appType) => ({
      group: t(`providerCatalog.appType.${appType}` as TranslationKey),
      items: titleProviderOptions.filter((option) => option.value.startsWith(`${appType}:`)),
    }))
    .filter((group) => group.items.length > 0);
  const selectedTitleProvider = titleProviders.find(
    (provider) => provider.appType === historySmartTitle.providerAppType
      && provider.providerId === historySmartTitle.providerId,
  );

  useEffect(() => {
    setTitleModelDraft(historySmartTitle.modelId ?? "");
  }, [historySmartTitle.providerAppType, historySmartTitle.providerId, historySmartTitle.modelId]);

  useEffect(() => {
    setTitlePromptDraft(historySmartTitle.customPrompt);
  }, [historySmartTitle.customPrompt]);

  const titlePromptValue = titlePromptDraft.trim();
  const titlePromptBytes = getHistorySmartTitleCustomPromptByteLength(titlePromptValue);
  const titlePromptError = titlePromptDraft.includes("\0")
    ? t("historySources.smartTitle.customPromptNul")
    : titlePromptBytes > HISTORY_SMART_TITLE_CUSTOM_PROMPT_MAX_BYTES
      ? t("historySources.smartTitle.customPromptTooLong", {
        max: HISTORY_SMART_TITLE_CUSTOM_PROMPT_MAX_BYTES,
      })
      : null;
  const titlePromptDirty = titlePromptValue !== historySmartTitle.customPrompt;
  const titlePromptSaving = titlePromptSavingAction !== null;

  const handleTitleProviderChange = async (value: string | null) => {
    const provider = titleProviders.find(
      (item) => `${item.appType}:${item.providerId}` === value,
    );
    await updateSetting("historySmartTitle", {
      ...historySmartTitle,
      providerAppType: provider?.appType ?? null,
      providerId: provider?.providerId ?? null,
      modelId: provider?.modelId ?? null,
    });
  };

  const handleSmartTitleToggle = async (enabled: boolean) => {
    const providerReady = selectedTitleProvider?.ready
      || (selectedTitleProvider?.reasonCode === "provider_model_missing" && Boolean(titleModelDraft.trim()));
    if (enabled && (!providerReady || !titleModelDraft.trim())) {
      toast.error(t("historySources.smartTitle.providerNotReady"));
      return;
    }
    if (!enabled) cancelAutomaticSmartTitles();
    await updateSetting("historySmartTitle", {
      ...historySmartTitle,
      enabled,
      modelId: titleModelDraft.trim() || historySmartTitle.modelId,
      enabledAt: enabled ? Date.now() : historySmartTitle.enabledAt,
    });
  };

  const handleTitleModelBlur = async () => {
    const modelId = titleModelDraft.trim() || null;
    if (modelId === historySmartTitle.modelId) return;
    await updateSetting("historySmartTitle", { ...historySmartTitle, modelId });
  };

  const persistTitlePrompt = async (
    customPrompt: string,
    action: "save" | "restore",
  ): Promise<boolean> => {
    if (titlePromptSaving) return false;
    setTitlePromptSavingAction(action);
    try {
      await updateSetting("historySmartTitle", {
        ...historySmartTitle,
        customPrompt,
      });
      setTitlePromptDraft(customPrompt);
      return true;
    } catch {
      toast.error(t("historySources.smartTitle.customPromptSaveFailed"));
      return false;
    } finally {
      setTitlePromptSavingAction(null);
    }
  };

  const handleSaveTitlePrompt = async () => {
    if (titlePromptError || !titlePromptDirty) return;
    if (await persistTitlePrompt(titlePromptValue, "save")) {
      toast.success(t("historySources.smartTitle.customPromptSaved"));
    }
  };

  const handleRestoreDefaultTitlePrompt = async () => {
    if (!historySmartTitle.customPrompt && !titlePromptDraft) return;
    if (await persistTitlePrompt("", "restore")) {
      toast.success(t("historySources.smartTitle.customPromptRestored"));
    }
  };

  return (
    <Stack gap="md">
      <SettingsSection
        title={t("historySources.smartTitle.title")}
        description={t("historySources.smartTitle.description")}
        actions={
          <Switch
            checked={historySmartTitle.enabled}
            onChange={(event) => void handleSmartTitleToggle(event.currentTarget.checked)}
            color="cliPrimary"
            disabled={titleProvidersLoading || (!historySmartTitle.enabled && !selectedTitleProvider && !titleModelDraft.trim())}
            label={t("historySources.smartTitle.enabled")}
          />
        }
      >
        <Stack>
          <div className="settings-form-grid">
            <Select
              label={t("historySources.smartTitle.provider")}
              placeholder={t("historySources.smartTitle.providerPlaceholder")}
              data={titleProviderGroups}
              value={titleProviderValue}
              onChange={(value) => void handleTitleProviderChange(value)}
              disabled={titleProvidersLoading || titleProviderOptions.length === 0}
              nothingFoundMessage={t("historySources.smartTitle.noProvider")}
              allowDeselect
              size="xs"
            />
            <TextInput
              label={t("historySources.smartTitle.model")}
              placeholder={t("historySources.smartTitle.modelPlaceholder")}
              value={titleModelDraft}
              onChange={(event) => setTitleModelDraft(event.currentTarget.value)}
              onBlur={() => void handleTitleModelBlur()}
              disabled={titleProvidersLoading || !selectedTitleProvider}
              size="xs"
            />
          </div>

          <Stack gap="xs">
            <Textarea
              label={t("historySources.smartTitle.customPrompt")}
              description={t("historySources.smartTitle.customPromptDescription")}
              placeholder={t("historySources.smartTitle.customPromptPlaceholder")}
              value={titlePromptDraft}
              onChange={(event) => setTitlePromptDraft(event.currentTarget.value)}
              error={titlePromptError}
              minRows={4}
              autosize
              size="xs"
            />
            <Group justify="space-between" align="center" gap="xs" wrap="wrap">
              <Text size="xs" c="var(--settings-muted)">
                {t("historySources.smartTitle.customPromptBytes", {
                  current: titlePromptBytes,
                  max: HISTORY_SMART_TITLE_CUSTOM_PROMPT_MAX_BYTES,
                })}
              </Text>
              <Group gap="xs">
                <Button
                  size="xs"
                  onClick={() => void handleSaveTitlePrompt()}
                  loading={titlePromptSavingAction === "save"}
                  disabled={titlePromptSaving || Boolean(titlePromptError) || !titlePromptDirty}
                >
                  {t("historySources.smartTitle.saveCustomPrompt")}
                </Button>
                <Button
                  size="xs"
                  variant="default"
                  color="gray"
                  onClick={() => void handleRestoreDefaultTitlePrompt()}
                  loading={titlePromptSavingAction === "restore"}
                  disabled={titlePromptSaving || (!historySmartTitle.customPrompt && !titlePromptDraft)}
                >
                  {t("historySources.smartTitle.restoreDefaultPrompt")}
                </Button>
              </Group>
            </Group>
            {titleProviders.length === 0 ? (
              <Text size="xs" c="var(--settings-muted)">
                {t("historySources.smartTitle.noProvider")}
              </Text>
            ) : null}
            <Text size="xs" c="var(--settings-muted)">
              {t("historySources.smartTitle.manualOnly")}
            </Text>
            {onOpenNativeProviderSettings ? (
              <Group justify="flex-start">
                <Button
                  variant="subtle"
                  size="compact-sm"
                  onClick={onOpenNativeProviderSettings}
                >
                  {t("historySources.smartTitle.openProviderSettings")}
                </Button>
              </Group>
            ) : null}
          </Stack>
        </Stack>
      </SettingsSection>

      <SettingsSection
        title={t("historySources.backup.title")}
        description={t("historySources.backup.description")}
        actions={
          <Group gap="xs" wrap="wrap">
            <Button
              size="xs"
              variant="default"
              color="gray"
              disabled={!backupStatus?.root}
              onClick={() => void handleOpenBackupRoot()}
            >
              {t("historySources.backup.open")}
            </Button>
            <Button size="xs" variant="default" color="gray" loading={backupBusy} onClick={() => void handleBackupCleanup()}>
              {t("historySources.backup.cleanup")}
            </Button>
          </Group>
        }
      >
        <Stack>
          <Stack gap={6}>
            <Text size="xs" ff="var(--font-ui-mono)" c="var(--settings-muted)" className="break-all">
              {backupStatus?.root ?? t("historySources.backup.loading")}
            </Text>
            {backupStatus ? (
              <Group gap={6} wrap="wrap">
                <Badge color="blue" variant="light">
                  {backupStatus.environmentKey}
                </Badge>
                <Badge color="gray" variant="light">
                  {formatBytes(backupStatus.totalBytes)} / {formatBytes(backupStatus.maxBytes)}
                </Badge>
                <Badge color="gray" variant="light">
                  {backupStatus.retentionDays}d
                </Badge>
                {backupStatus.protectedEntries > 0 ? (
                  <Badge color="yellow" variant="light">
                    {t("historySources.backup.protected", { count: backupStatus.protectedEntries })}
                  </Badge>
                ) : null}
              </Group>
            ) : null}
          </Stack>

          <div className="settings-subpanel">
            <Stack gap="sm">
              <Stack gap={2}>
                <Text size="sm" fw={600} c="var(--on-surface)">
                  {t("historySources.backup.restoreTitle")}
                </Text>
                <Text size="xs" c="var(--settings-muted)">
                  {t("historySources.backup.restoreDescription")}
                </Text>
              </Stack>
              <Select
                size="xs"
                searchable
                label={t("historySources.backup.restoreCandidate")}
                placeholder={t("historySources.backup.restoreCandidatePlaceholder")}
                nothingFoundMessage={t("historySources.backup.restoreCandidateEmpty")}
                data={restoreCandidateOptions}
                value={restoreOriginalPath || null}
                onChange={handleRestoreCandidateChange}
                disabled={restoreCandidatesLoading || restoreCandidateOptions.length === 0}
              />
              {selectedRestoreCandidate ? (
                <div className="settings-callout">
                  <Stack gap={4}>
                    <Group gap={6} wrap="wrap">
                      <Badge color="blue" variant="light">
                        {HISTORY_SOURCE_DESCRIPTORS.find((descriptor) => descriptor.id === selectedRestoreCandidate.source)
                          ? t(HISTORY_SOURCE_DESCRIPTORS.find((descriptor) => descriptor.id === selectedRestoreCandidate.source)!.labelKey)
                          : selectedRestoreCandidate.source}
                      </Badge>
                      <Badge color="gray" variant="light">{restoreMutationLabel(selectedRestoreCandidate.mutationKind)}</Badge>
                      <Text size="xs" c="var(--settings-muted)">
                        {t("historySources.backup.backupAt", { time: formatBackupTime(selectedRestoreCandidate.createdAt, language) })}
                      </Text>
                    </Group>
                    <Text size="xs" ff="var(--font-ui-mono)" c="var(--on-surface-variant)" className="break-all">
                      {t("historySources.backup.originalLocation", { path: selectedRestoreCandidate.originalPath })}
                    </Text>
                  </Stack>
                </div>
              ) : (
                <Text size="xs" c="var(--settings-muted)">
                  {t("historySources.backup.restoreCandidateEmpty")}
                </Text>
              )}
              <Group gap="xs" wrap="wrap">
                <Button
                  size="xs"
                  variant="default"
                  color="gray"
                  loading={restoreBusy}
                  disabled={!selectedRestoreCandidate}
                  onClick={() => void handleBuildRestorePlan()}
                >
                  {t("historySources.backup.restorePlan")}
                </Button>
                <Button
                  size="xs"
                  variant="default"
                  color="gray"
                  disabled={!restorePlan?.backupPath}
                  onClick={() => void handleExportRestoreManifest()}
                >
                  {t("historySources.backup.exportManifest")}
                </Button>
                <Button size="xs" color="red" loading={restoreBusy} disabled={!restorePlan?.canRestore} onClick={() => void handleExecuteRestore()}>
                  {t("historySources.backup.restore")}
                </Button>
              </Group>
              {restorePlan ? (
                <Text size="xs" c={restorePlan.canRestore ? "var(--success)" : "var(--danger)"} className="break-all">
                  {restorePlan.canRestore
                    ? t("historySources.backup.restorePlanReady")
                    : t("historySources.backup.restorePlanBlocked")}
                  {restorePlan.conflict ? `: ${restoreConflictText(restorePlan.conflict)}` : ""}
                </Text>
              ) : null}
            </Stack>
          </div>
        </Stack>
      </SettingsSection>

      <SettingsSection
        title={text("历史会话", "History Sessions")}
        description={text(
          "每个 CLI 使用一个历史会话位置。Claude/Codex 与 Hook 设置共用同一目录，任一处修改都会同步。",
          "Each CLI uses one history session location. Claude and Codex share their directories with Hook settings, and changes sync both ways."
        )}
        actions={
          <Badge color="cliPrimary" variant="light">
            {text(`已启用 ${activeCount} 个`, `${activeCount} enabled`)}
          </Badge>
        }
      >
        <Box py={12}>
          <div className="settings-card-grid">
            {HISTORY_SOURCE_DESCRIPTORS.map((descriptor) => {
              const current = settings[descriptor.id];
              const slot = descriptor.locations[0];
              const draft = drafts[descriptor.id] ?? "";
              return (
                <div key={descriptor.id} className="settings-source-card">
                  <Stack gap="sm">
                    <Group justify="space-between" align="flex-start" gap="sm" wrap="nowrap">
                      <Group gap="sm" wrap="nowrap">
                        <ThemeIcon variant="light" color="gray" radius="md" size={32}>
                          {descriptor.id === "kimi" ? (
                            <KimiMono size={18} className="text-text-primary" />
                          ) : (
                            <CliToolIcon icon={HISTORY_SOURCE_ICONS[descriptor.id]} size={18} />
                          )}
                        </ThemeIcon>
                        <Stack gap={1}>
                          <Text size="sm" fw={600} c="var(--on-surface)">
                            {t(descriptor.labelKey)}
                          </Text>
                          <Text size="xs" ff="var(--font-ui-mono)" c="var(--settings-muted)">
                            {descriptor.id}
                          </Text>
                        </Stack>
                      </Group>
                      <Switch
                        checked={Boolean(current?.enabled)}
                        onChange={(event) => void handleToggle(descriptor, event.currentTarget.checked)}
                        color="cliPrimary"
                        aria-label={text("启用历史会话来源", "Enable history session source")}
                      />
                    </Group>

                    <TextInput
                      label={slot ? t(slot.labelKey) : text("读取位置", "Read location")}
                      value={draft}
                      onChange={(event) => setDrafts((currentDrafts) => ({ ...currentDrafts, [descriptor.id]: event.currentTarget.value }))}
                      placeholder={slot?.kind === "database" ? text("选择数据库文件", "Choose database file") : text("选择目录", "Choose directory")}
                      size="xs"
                      styles={{ input: { fontFamily: "var(--font-ui-mono)" } }}
                      rightSection={
                        <button
                          type="button"
                          className="px-1.5 text-xs text-text-muted hover:text-text-primary"
                          onClick={() => void handleBrowse(descriptor)}
                        >
                          {text("浏览", "Browse")}
                        </button>
                      }
                      rightSectionWidth={56}
                    />

                    <Group gap={6} wrap="wrap">
                      <Badge size="xs" color={capabilityColor(descriptor.capabilities.list)} variant="light">
                        list: {descriptor.capabilities.list}
                      </Badge>
                      <Badge size="xs" color={capabilityColor(descriptor.capabilities.convertFrom)} variant="light">
                        from: {descriptor.capabilities.convertFrom}
                      </Badge>
                      <Badge size="xs" color={capabilityColor(descriptor.capabilities.convertTo)} variant="light">
                        to: {descriptor.capabilities.convertTo}
                      </Badge>
                    </Group>

                    <Group justify="space-between" gap="xs" wrap="wrap">
                      <Text size="xs" c="var(--settings-muted)">
                        {current?.activeInstance
                          ? text("已确认一个 active instance", "One active instance confirmed")
                          : text("自动探测只作为候选，需手动确认", "Auto-detection is candidate-only; manual confirmation is required")}
                      </Text>
                      <Group gap="xs">
                        <Button
                          size="xs"
                          variant="default"
                          color="gray"
                          leftSection={<RefreshCw size={13} />}
                          loading={detectingSourceId === descriptor.id}
                          onClick={() => void handleDetect(descriptor)}
                        >
                          {text("检测", "Detect")}
                        </Button>
                        <Button
                          size="xs"
                          variant="default"
                          color="gray"
                          onClick={() => void handleSave(descriptor)}
                        >
                          {text("保存", "Save")}
                        </Button>
                        <Button size="xs" variant="subtle" color="red" onClick={() => void handleClear(descriptor.id)}>
                          {text("清除", "Clear")}
                        </Button>
                      </Group>
                    </Group>
                  </Stack>
                </div>
              );
            })}
          </div>
        </Box>
      </SettingsSection>
      {confirmDialog}
    </Stack>
  );
}
