import { useCallback, useEffect, useReducer, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Badge, Box, Button, Collapse, Group, Select, Stack, Switch, Text, TextInput, UnstyledButton } from "@mantine/core";
import { ChevronDown, ChevronUp, Copy, Link2, Play, RefreshCw, Save, ShieldAlert, Square, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { useI18n, type TranslationKey } from "../../../shared/i18n/index";
import { webDeviceApi, type WebDeviceStatus } from "../../../shared/lib/webDevice";
import { webDeviceStatusSource } from "../../../shared/lib/webDeviceStatus";
import { normalizeWebTerminalBatchKiB } from "../../../shared/lib/webTerminalFrames";
import { useSettingsStore } from "../../../shared/preferences/settingsStore";
import {
  webDeviceErrorGuidance,
  webDeviceNeedsNetworkTrust,
  webNetworkErrorKey,
  type WebDeviceErrorGuidance,
  type WebDeviceGuidanceTarget,
} from "../lib/webNetworkGuidance";
import { pairingRefreshDelay } from "../lib/webPairingLifecycle";
import { createWebSettingsDraft, webSettingsDraftReducer } from "../lib/webSettingsDraft";
import { SettingsGlyph } from "./SettingsIcons";
import { SettingsSection } from "./SettingsPrimitives";
import { WebMobileAccess } from "./WebMobileAccess";

const STATUS_EVENT = "web-device-status-changed";
const ATTENTION_DURATION_MS = 2_400;
const INPUT_WRAPPER_ORDER: Array<"label" | "input" | "description" | "error"> = [
  "label",
  "input",
  "description",
  "error",
];

interface DeviceValidationErrorState {
  text: string;
  key: TranslationKey | null;
  guidance: WebDeviceErrorGuidance | null;
}

const initialDraft = {
  serverUrl: "",
  trustedNetwork: false,
  publicAccessUrl: "",
  deviceName: "",
  autoStart: true,
  uploadWallpaper: true,
};

interface Props {
  onStatusChange?: (status: WebDeviceStatus) => void;
}

export function WebDeviceSettingsSection({ onStatusChange }: Props) {
  const { t } = useI18n();
  const batchKiB = useSettingsStore((state) => state.webTerminalBatchKiB);
  const [status, setStatus] = useState<WebDeviceStatus | null>(null);
  const [draft, dispatchDraft] = useReducer(
    webSettingsDraftReducer<typeof initialDraft>,
    createWebSettingsDraft(initialDraft),
  );
  const { serverUrl, trustedNetwork, publicAccessUrl, deviceName, autoStart, uploadWallpaper } = draft.values;
  const [working, setWorking] = useState<string | null>(null);
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [attentionTarget, setAttentionTarget] = useState<WebDeviceGuidanceTarget | null>(null);
  const [focusRequest, setFocusRequest] = useState<{ target: WebDeviceGuidanceTarget; seq: number } | null>(null);
  const [validationError, setValidationError] = useState<DeviceValidationErrorState | null>(null);
  const attentionTimerRef = useRef<number | null>(null);

  const serverUrlWrapRef = useRef<HTMLDivElement | null>(null);
  const serverUrlInputRef = useRef<HTMLInputElement | null>(null);
  const publicAccessUrlWrapRef = useRef<HTMLDivElement | null>(null);
  const publicAccessUrlInputRef = useRef<HTMLInputElement | null>(null);
  const remoteTrustWrapRef = useRef<HTMLDivElement | null>(null);
  const remoteTrustInputRef = useRef<HTMLInputElement | null>(null);

  const clearAttention = useCallback(() => {
    if (attentionTimerRef.current !== null && typeof window !== "undefined") {
      window.clearTimeout?.(attentionTimerRef.current);
      attentionTimerRef.current = null;
    }
    setAttentionTarget(null);
  }, []);

  const edit = (patch: Partial<typeof initialDraft>) => {
    clearAttention();
    setValidationError(null);
    dispatchDraft({ type: "edit", patch });
  };

  useEffect(() => () => {
    if (attentionTimerRef.current !== null && typeof window !== "undefined") {
      window.clearTimeout?.(attentionTimerRef.current);
      attentionTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    if (!focusRequest) return;
    const targetMap: Record<
      WebDeviceGuidanceTarget,
      { wrap: typeof serverUrlWrapRef; input: typeof serverUrlInputRef }
    > = {
      serverUrl: { wrap: serverUrlWrapRef, input: serverUrlInputRef },
      publicAccessUrl: { wrap: publicAccessUrlWrapRef, input: publicAccessUrlInputRef },
      remoteTrust: { wrap: remoteTrustWrapRef, input: remoteTrustInputRef },
    };
    const focusNow = () => {
      const refs = targetMap[focusRequest.target];
      const scrollEl = refs.wrap.current ?? refs.input.current;
      scrollEl?.scrollIntoView?.({ behavior: "smooth", block: "center" });
      refs.input.current?.focus?.();
    };
    if (typeof window !== "undefined" && typeof window.requestAnimationFrame === "function") {
      const rafId = window.requestAnimationFrame(focusNow);
      return () => window.cancelAnimationFrame?.(rafId);
    }
    focusNow();
    return undefined;
  }, [focusRequest]);

  // 后台快照只初始化草稿；保存回执通过提交版本检查同步，避免覆盖新编辑。
  const applyProfile = useCallback((profile: WebDeviceStatus["profile"], savedRevision?: number) => {
    if (!profile) return;
    const patch = {
      serverUrl: profile.serverUrl,
      trustedNetwork: profile.trustedNetwork ?? false,
      publicAccessUrl: profile.publicAccessUrl ?? "",
      deviceName: profile.name,
      autoStart: profile.autoStart,
      uploadWallpaper: profile.uploadWallpaper,
    };
    dispatchDraft(savedRevision === undefined
      ? { type: "status", patch }
      : { type: "saved", patch, revision: savedRevision });
  }, []);

  const applyStatus = useCallback((next: WebDeviceStatus) => {
    setStatus(next);
    onStatusChange?.(next);
    applyProfile(next.profile);
  }, [applyProfile, onStatusChange]);

  const refresh = useCallback(async () => {
    try {
      await webDeviceApi.getStatus();
    } catch (caught) {
      toast.error(t("settings.webDevice.toast.loadFailed"), { description: String(caught) });
    }
  }, [t]);

  useEffect(() => {
    let disposed = false;
    // 先订阅共享查询结果；原生事件只唤醒权威查询，不能用另一 transport 的载荷覆盖状态。
    const unsubscribe = webDeviceStatusSource.subscribe(applyStatus);
    const unlisten = listen(STATUS_EVENT, () => {
      if (!disposed) void refresh();
    });
    void refresh();
    return () => {
      disposed = true;
      unsubscribe();
      void unlisten.then((dispose) => dispose());
    };
  }, [applyStatus, refresh]);

  useEffect(() => {
    const delay = pairingRefreshDelay(status?.pairingCode, status?.pairingExpiresAt, Date.now());
    if (delay === null) return;
    const timer = window.setTimeout(() => void refresh(), Math.min(delay, 2_147_483_647));
    return () => window.clearTimeout(timer);
  }, [refresh, status?.pairingCode, status?.pairingExpiresAt]);

  const errorText = (error: unknown) => {
    const key = webNetworkErrorKey(error);
    return key ? t(key) : String(error);
  };

  const guideToTarget = (target: WebDeviceGuidanceTarget) => {
    if (target === "remoteTrust") setAdvancedOpen(true);
    if (attentionTimerRef.current !== null && typeof window !== "undefined") {
      window.clearTimeout?.(attentionTimerRef.current);
      attentionTimerRef.current = null;
    }
    setAttentionTarget(target);
    if (typeof window !== "undefined" && typeof window.setTimeout === "function") {
      attentionTimerRef.current = window.setTimeout(() => {
        attentionTimerRef.current = null;
        setAttentionTarget(null);
      }, ATTENTION_DURATION_MS);
    }
    setFocusRequest((prev) => ({ target, seq: (prev?.seq ?? 0) + 1 }));
  };

  const handleActionFailure = (caught: unknown) => {
    const guidance = webDeviceErrorGuidance(caught);
    const text = errorText(caught);
    setValidationError({ text, key: guidance?.messageKey ?? null, guidance });
    if (guidance?.target) guideToTarget(guidance.target);
    else if (webNetworkErrorKey(caught)) setAdvancedOpen(true);
    toast.error(t("settings.webDevice.toast.actionFailed"), { description: text });
  };

  const buildProfileInput = () => ({
    serverUrl: serverUrl.trim(),
    trustedNetwork,
    publicAccessUrl: publicAccessUrl.trim(),
    name: deviceName.trim() || t("settings.webDevice.defaultName"),
    autoStart,
    uploadWallpaper,
  });

  const checkTrustPrecondition = () => {
    if (!webDeviceNeedsNetworkTrust(serverUrl, publicAccessUrl, trustedNetwork)) return true;
    const messageKey: TranslationKey = "settings.webDevice.error.trustedNetworkRequired";
    const guidance = webDeviceErrorGuidance(messageKey);
    const text = t(messageKey);
    setValidationError({ text, key: messageKey, guidance });
    guideToTarget("remoteTrust");
    toast.error(t("settings.webDevice.toast.actionFailed"), { description: text });
    return false;
  };

  // 提交后仍可修改配置，迟到的成功响应不能把新输入恢复成已保存值。
  const run = async (key: string, action: () => Promise<WebDeviceStatus>, successKey: TranslationKey) => {
    const savedRevision = key === "save" ? draft.revision : undefined;
    setValidationError(null);
    clearAttention();
    setWorking(key);
    try {
      const next = await action();
      if (savedRevision !== undefined) applyProfile(next.profile, savedRevision);
      toast.success(t(successKey));
    } catch (caught) {
      handleActionFailure(caught);
    } finally {
      setWorking(null);
    }
  };

  const save = () => {
    if (!checkTrustPrecondition()) return Promise.resolve();
    return run("save", () => webDeviceApi.saveProfile(buildProfileInput()), "settings.webDevice.toast.saved");
  };

  const saveAndConnect = async (mode: "start" | "restart") => {
    if (!checkTrustPrecondition()) return;
    const savedRevision = draft.revision;
    setValidationError(null);
    clearAttention();
    setWorking(mode);
    try {
      const saved = await webDeviceApi.saveProfile(buildProfileInput());
      applyProfile(saved.profile, savedRevision);
      await (mode === "start" ? webDeviceApi.start() : webDeviceApi.restart());
      toast.success(t(mode === "start" ? "settings.webDevice.toast.started" : "settings.webDevice.toast.restarted"));
    } catch (caught) {
      handleActionFailure(caught);
    } finally {
      setWorking(null);
    }
  };

  const createPairing = async () => {
    setWorking("pair");
    try {
      const pairing = await webDeviceApi.createPairing();
      await refresh();
      await navigator.clipboard.writeText(pairing.code).catch(() => undefined);
      toast.success(t("settings.webDevice.toast.pairingCreated"));
    } catch (caught) {
      toast.error(t("settings.webDevice.toast.actionFailed"), { description: String(caught) });
    } finally {
      setWorking(null);
    }
  };

  const stateKey: TranslationKey = status?.connected
    ? status.paired ? "settings.webDevice.state.online" : "settings.webDevice.state.waitingPairing"
    : status?.running ? "settings.webDevice.state.connecting" : "settings.webDevice.state.stopped";
  const busy = working !== null;
  const needsNetworkTrust = webDeviceNeedsNetworkTrust(serverUrl, publicAccessUrl, trustedNetwork);
  useEffect(() => {
    if (needsNetworkTrust) setAdvancedOpen(true);
  }, [serverUrl, publicAccessUrl, needsNetworkTrust]);

  const trustBlocked = Boolean(
    needsNetworkTrust && validationError?.key === "settings.webDevice.error.trustedNetworkRequired",
  );
  const statusErrorGuidance = status?.lastError ? webDeviceErrorGuidance(status.lastError) : null;
  const statusErrorMatchesTrust = Boolean(
    status?.lastError
    && needsNetworkTrust
    && webNetworkErrorKey(status.lastError) === "settings.webDevice.error.trustedNetworkRequired",
  );
  const topErrorCallout = validationError
    ? (trustBlocked ? null : validationError)
    : (status?.lastError && !statusErrorMatchesTrust
      ? { text: errorText(status.lastError), key: statusErrorGuidance?.messageKey ?? null, guidance: statusErrorGuidance }
      : null);

  return (
    <SettingsSection
      title={
        <Group gap="xs">
          <SettingsGlyph name="link" classic={Link2} size={17} />
          <span>{t("settings.webDevice.title")}</span>
        </Group>
      }
      description={t("settings.webDevice.remoteDescription")}
      actions={
        <Badge color={status?.connected && status.paired ? "green" : status?.running ? "yellow" : "gray"} variant="light">
          {t(stateKey)}
        </Badge>
      }
    >
      <Stack>
        <Stack gap="sm">
          <Group gap="xs" wrap="wrap">
            {!status?.running ? (
              <Button
                size="xs"
                color="cliPrimary"
                leftSection={<Play size={14} />}
                loading={working === "start"}
                disabled={busy || !serverUrl.trim()}
                onClick={() => void (draft.dirty || !status?.configured ? saveAndConnect("start") : run("start", webDeviceApi.start, "settings.webDevice.toast.started"))}
              >
                {t(draft.dirty || !status?.configured ? "settings.webDevice.saveAndConnect" : "settings.webDevice.start")}
              </Button>
            ) : (
              <>
                {draft.dirty && (
                  <Button
                    size="xs"
                    color="cliPrimary"
                    leftSection={<RefreshCw size={14} />}
                    loading={working === "restart"}
                    disabled={busy || !serverUrl.trim()}
                    onClick={() => void saveAndConnect("restart")}
                  >
                    {t("settings.webDevice.saveAndReconnect")}
                  </Button>
                )}
                <Button
                  size="xs"
                  variant="light"
                  color="red"
                  leftSection={<Square size={13} />}
                  loading={working === "stop"}
                  disabled={busy}
                  onClick={() => void run("stop", webDeviceApi.stop, "settings.webDevice.toast.stopped")}
                >
                  {t("settings.webDevice.stop")}
                </Button>
                {!draft.dirty && (
                  <Button
                    size="xs"
                    variant="default"
                    leftSection={<RefreshCw size={14} />}
                    loading={working === "restart"}
                    disabled={busy || !status?.configured}
                    onClick={() => void run("restart", webDeviceApi.restart, "settings.webDevice.toast.restarted")}
                  >
                    {t("settings.webDevice.restart")}
                  </Button>
                )}
              </>
            )}
            <Button
              size="xs"
              variant="default"
              leftSection={<Save size={14} />}
              loading={working === "save"}
              disabled={busy || !serverUrl.trim()}
              onClick={() => void save()}
            >
              {t("common.save")}
            </Button>
          </Group>

          {topErrorCallout && (
            <div className="settings-callout" data-tone="danger">
              <Stack gap="xs">
                <Group gap="xs" align="flex-start" wrap="nowrap">
                  <ShieldAlert size={16} color="var(--danger)" style={{ flexShrink: 0, marginTop: 2 }} />
                  <Text size="xs" c="var(--danger)" style={{ overflowWrap: "anywhere" }} role="alert">
                    {topErrorCallout.text}
                  </Text>
                </Group>
                {topErrorCallout.guidance?.target && topErrorCallout.guidance.actionLabelKey && (
                  <Group gap="xs" wrap="wrap">
                    <Button
                      size="xs"
                      variant="light"
                      color="red"
                      disabled={busy}
                      onClick={() => guideToTarget(topErrorCallout.guidance!.target!)}
                    >
                      {t(topErrorCallout.guidance.actionLabelKey)}
                    </Button>
                  </Group>
                )}
              </Stack>
            </div>
          )}
        </Stack>

        <Stack gap="sm">
          <Stack gap={2}>
            <Text fw={600} size="sm" c="var(--on-surface)">{t("settings.webDevice.connectionTitle")}</Text>
            <Text size="xs" c="var(--settings-muted)">{t("settings.webDevice.connectionDescription")}</Text>
          </Stack>
          <div className="settings-form-grid">
            <div
              ref={serverUrlWrapRef}
              className="settings-attention-field settings-attention-target"
              data-attention={attentionTarget === "serverUrl" ? "true" : undefined}
              data-attention-tone="danger"
            >
              <TextInput
                ref={serverUrlInputRef}
                label={t("settings.webDevice.serverUrl")}
                description={t("settings.webDevice.serverUrlHint")}
                inputWrapperOrder={INPUT_WRAPPER_ORDER}
                placeholder="https://example.com"
                value={serverUrl}
                onChange={(event) => edit({ serverUrl: event.currentTarget.value })}
              />
            </div>
            <div
              ref={publicAccessUrlWrapRef}
              className="settings-attention-field settings-attention-target"
              data-attention={attentionTarget === "publicAccessUrl" ? "true" : undefined}
              data-attention-tone="danger"
            >
              <TextInput
                ref={publicAccessUrlInputRef}
                label={t("settings.webDevice.publicAccessUrl")}
                description={t("settings.webDevice.publicAccessUrlHint")}
                inputWrapperOrder={INPUT_WRAPPER_ORDER}
                placeholder="https://cli.example.com"
                value={publicAccessUrl}
                onChange={(event) => edit({ publicAccessUrl: event.currentTarget.value })}
              />
            </div>
          </div>
          {needsNetworkTrust && (
            <div className="settings-callout" data-tone={trustBlocked ? "danger" : "warning"}>
              <Stack gap="xs">
                <Group gap="xs" align="flex-start" wrap="nowrap">
                  <ShieldAlert
                    size={16}
                    color={trustBlocked ? "var(--danger)" : "var(--warning)"}
                    style={{ flexShrink: 0, marginTop: 2 }}
                  />
                  <Text size="xs" c={trustBlocked ? "var(--danger)" : "var(--warning)"} role="status">
                    {t("settings.webDevice.error.trustedNetworkRequired")}
                  </Text>
                </Group>
                <Group gap="xs" wrap="wrap">
                  <Button
                    size="xs"
                    variant="light"
                    color={trustBlocked ? "red" : "yellow"}
                    disabled={busy}
                    onClick={() => guideToTarget("remoteTrust")}
                  >
                    {t("settings.webDevice.guide.focusTrustedNetwork")}
                  </Button>
                </Group>
              </Stack>
            </div>
          )}
        </Stack>

        <Stack gap="sm">
          <Stack gap={2}>
            <Text fw={600} size="sm" c="var(--on-surface)">{t("settings.webDevice.identityTitle")}</Text>
            <Text size="xs" c="var(--settings-muted)">{t("settings.webDevice.identityDescription")}</Text>
          </Stack>
          <div className="settings-form-grid">
            <TextInput
              label={t("settings.webDevice.deviceName")}
              inputWrapperOrder={INPUT_WRAPPER_ORDER}
              placeholder={t("settings.webDevice.defaultName")}
              value={deviceName}
              onChange={(event) => edit({ deviceName: event.currentTarget.value })}
            />
            <Switch
              mt="xs"
              checked={autoStart}
              onChange={(event) => edit({ autoStart: event.currentTarget.checked })}
              label={t("settings.webDevice.autoStart")}
              description={t("settings.webDevice.autoStartHint")}
            />
          </div>
        </Stack>

        <Box>
          <UnstyledButton
            className="settings-disclosure-trigger"
            onClick={() => setAdvancedOpen((open) => !open)}
            aria-expanded={advancedOpen}
          >
            <Group justify="space-between" wrap="nowrap">
              <div>
                <Text fw={600} size="sm" c="var(--on-surface)">{t("settings.webDevice.advancedTitle")}</Text>
                <Text size="xs" c="var(--settings-muted)">{t("settings.webDevice.advancedDescription")}</Text>
              </div>
              {advancedOpen ? <ChevronUp size={17} /> : <ChevronDown size={17} />}
            </Group>
          </UnstyledButton>
          <Collapse expanded={advancedOpen} keepMounted={false}>
            <Stack gap="sm" mt="sm">
              <Select
                label={t("settings.webDevice.outputBatch")}
                description={t("settings.webDevice.outputBatchHint")}
                inputWrapperOrder={INPUT_WRAPPER_ORDER}
                value={String(batchKiB)}
                allowDeselect={false}
                disabled={busy}
                data={[
                  { value: "96", label: t("settings.webDevice.outputBatchDefault") },
                  { value: "256", label: "256 KiB" },
                  { value: "512", label: "512 KiB" },
                ]}
                onChange={(value) => {
                  void useSettingsStore.getState().update("webTerminalBatchKiB", normalizeWebTerminalBatchKiB(Number(value)))
                    .catch((caught) => toast.error(t("settings.webDevice.toast.actionFailed"), { description: String(caught) }));
                }}
              />
              <div
                ref={remoteTrustWrapRef}
                className="settings-consent-box settings-attention-target"
                data-pending={needsNetworkTrust ? "true" : undefined}
                data-attention={attentionTarget === "remoteTrust" ? "true" : undefined}
                data-attention-tone={trustBlocked ? "danger" : "warning"}
              >
                <Switch
                  ref={remoteTrustInputRef}
                  checked={trustedNetwork}
                  onChange={(event) => edit({ trustedNetwork: event.currentTarget.checked })}
                  label={t("settings.webDevice.trustedNetwork")}
                  description={t("settings.webDevice.trustedNetworkHint")}
                />
              </div>
              <Switch
                checked={uploadWallpaper}
                onChange={(event) => edit({ uploadWallpaper: event.currentTarget.checked })}
                label={t("settings.webDevice.uploadWallpaper")}
                description={t("settings.webDevice.uploadWallpaperHint")}
              />
            </Stack>
          </Collapse>
        </Box>

        <Stack gap="sm">
          <Stack gap={2}>
            <Text fw={600} size="sm" c="var(--on-surface)">{t("settings.webDevice.pairingTitle")}</Text>
            <Text size="xs" c="var(--settings-muted)">{t("settings.webDevice.pairingDescription")}</Text>
          </Stack>
          {status?.pairingCode && (
            <div className="settings-callout" data-tone="info">
              <Group justify="space-between" wrap="wrap">
                <div>
                  <Text size="xs" c="var(--settings-muted)">{t("settings.webDevice.pairingCode")}</Text>
                  <Text ff="var(--font-ui-mono)" fw={600} size="xl" style={{ letterSpacing: "0.18em" }}>{status.pairingCode}</Text>
                </div>
                <Button size="xs" variant="light" leftSection={<Copy size={14} />} onClick={() => void navigator.clipboard.writeText(status.pairingCode ?? "")}>
                  {t("common.copy")}
                </Button>
              </Group>
            </div>
          )}
          <WebMobileAccess
            serverUrl={status?.profile?.serverUrl ?? ""}
            publicAccessUrl={status?.profile?.publicAccessUrl ?? ""}
            trustedNetwork={status?.profile?.trustedNetwork ?? false}
            paired={Boolean(status?.paired)}
          />
          <Group gap="xs" wrap="wrap">
            <Button
              size="xs"
              variant="default"
              leftSection={<Link2 size={14} />}
              loading={working === "pair"}
              disabled={busy || !status?.connected || !!status?.paired}
              onClick={() => void createPairing()}
            >
              {t("settings.webDevice.createPairing")}
            </Button>
            <Button
              size="xs"
              variant="subtle"
              color="red"
              leftSection={<Trash2 size={14} />}
              loading={working === "clear"}
              disabled={busy || !status?.configured}
              onClick={() => void run("clear", webDeviceApi.clearPairing, "settings.webDevice.toast.pairingCleared")}
            >
              {t("settings.webDevice.resetDevice")}
            </Button>
          </Group>
        </Stack>
      </Stack>
    </SettingsSection>
  );
}
