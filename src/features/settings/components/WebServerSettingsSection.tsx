import { useCallback, useEffect, useReducer, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  Badge,
  Box,
  Button,
  Collapse,
  Group,
  NumberInput,
  PasswordInput,
  Select,
  Stack,
  Switch,
  Text,
  TextInput,
  UnstyledButton,
} from "@mantine/core";
import { ChevronDown, ChevronUp, Globe, Play, RefreshCw, RotateCcw, ShieldAlert, Square, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { useI18n, type TranslationKey } from "../../../shared/i18n/index";
import { webDeviceApi, type WebDeviceStatus } from "../../../shared/lib/webDevice";
import { webDeviceStatusSource } from "../../../shared/lib/webDeviceStatus";
import { webServerApi, type EnableLocalWebRequest, type WebServerStatus } from "../../../shared/lib/webServer";
import { normalizeWebTerminalBatchKiB } from "../../../shared/lib/webTerminalFrames";
import { useSettingsStore } from "../../../shared/preferences/settingsStore";
import {
  webBindScope,
  webNetworkErrorKey,
  webServerErrorGuidance,
  webServerNetworkRequirement,
  type WebServerErrorGuidance,
  type WebServerGuidanceTarget,
} from "../lib/webNetworkGuidance";
import {
  deriveAccessScope,
  detectMissingNicBind,
  pickPreferredLanInterface,
  type LocalAccessScope,
} from "../lib/webRemoteMode";
import { createWebSettingsDraft, webSettingsDraftReducer } from "../lib/webSettingsDraft";
import { SettingsGlyph } from "./SettingsIcons";
import { SettingsSection } from "./SettingsPrimitives";
import { WebLocalAccessScope } from "./WebLocalAccessScope";
import { WebLocalReadyBar } from "./WebLocalReadyBar";

const STATUS_EVENT = "web-server-status-changed";
const ATTENTION_DURATION_MS = 2_400;
const INPUT_WRAPPER_ORDER: Array<"label" | "input" | "description" | "error"> = [
  "label",
  "input",
  "description",
  "error",
];

interface ValidationErrorState {
  text: string;
  key: TranslationKey | null;
  guidance: WebServerErrorGuidance | null;
}

const initialDraft = {
  autoStart: false,
  bind: "127.0.0.1",
  port: 8787 as number | string,
  preferredInterface: null as string | null,
  adminUsername: "admin",
  adminPassword: "",
  allowedOrigin: "",
  trustedNetwork: false,
  deviceName: "",
  uploadWallpaper: true,
};

export function WebServerSettingsSection() {
  const { t } = useI18n();
  const batchKiB = useSettingsStore((state) => state.webTerminalBatchKiB);
  const [status, setStatus] = useState<WebServerStatus | null>(null);
  const [deviceStatus, setDeviceStatus] = useState<WebDeviceStatus | null>(null);
  const [draft, dispatchDraft] = useReducer(
    webSettingsDraftReducer<typeof initialDraft>,
    createWebSettingsDraft(initialDraft),
  );
  const [scopeMode, setScopeMode] = useState<LocalAccessScope>("loopback");
  const [working, setWorking] = useState<string | null>(null);
  const [credentialsOpen, setCredentialsOpen] = useState(false);
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [showOtherInterfaces, setShowOtherInterfaces] = useState(false);
  const [attentionTarget, setAttentionTarget] = useState<WebServerGuidanceTarget | null>(null);
  const [focusRequest, setFocusRequest] = useState<{ target: WebServerGuidanceTarget; seq: number } | null>(null);
  const [validationError, setValidationError] = useState<ValidationErrorState | null>(null);
  const scopeTouchedRef = useRef(false);
  const uploadWallpaperTouchedRef = useRef(false);
  const attentionTimerRef = useRef<number | null>(null);

  const lanTrustWrapRef = useRef<HTMLDivElement | null>(null);
  const lanTrustInputRef = useRef<HTMLInputElement | null>(null);
  const domainOriginWrapRef = useRef<HTMLDivElement | null>(null);
  const domainOriginInputRef = useRef<HTMLInputElement | null>(null);
  const adminUsernameWrapRef = useRef<HTMLDivElement | null>(null);
  const adminUsernameInputRef = useRef<HTMLInputElement | null>(null);
  const adminPasswordWrapRef = useRef<HTMLDivElement | null>(null);
  const adminPasswordInputRef = useRef<HTMLInputElement | null>(null);
  const advancedBindWrapRef = useRef<HTMLDivElement | null>(null);
  const advancedBindInputRef = useRef<HTMLInputElement | null>(null);
  const advancedPortWrapRef = useRef<HTMLDivElement | null>(null);
  const advancedPortInputRef = useRef<HTMLInputElement | null>(null);

  const {
    autoStart,
    bind,
    port,
    preferredInterface,
    adminUsername,
    adminPassword,
    allowedOrigin,
    trustedNetwork,
    deviceName,
    uploadWallpaper,
  } = draft.values;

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
      WebServerGuidanceTarget,
      { wrap: typeof lanTrustWrapRef; input: typeof lanTrustInputRef }
    > = {
      lanTrust: { wrap: lanTrustWrapRef, input: lanTrustInputRef },
      domainOrigin: { wrap: domainOriginWrapRef, input: domainOriginInputRef },
      adminUsername: { wrap: adminUsernameWrapRef, input: adminUsernameInputRef },
      adminPassword: { wrap: adminPasswordWrapRef, input: adminPasswordInputRef },
      advancedBind: { wrap: advancedBindWrapRef, input: advancedBindInputRef },
      advancedPort: { wrap: advancedPortWrapRef, input: advancedPortInputRef },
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

  const applyStatus = useCallback((next: WebServerStatus, savedRevision?: number) => {
    setStatus(next);
    const patch: Partial<typeof initialDraft> = {
      autoStart: next.autoStart,
      bind: next.bind,
      port: next.port,
      preferredInterface: next.preferredInterface ?? null,
      adminUsername: next.adminUsername ?? "admin",
      allowedOrigin: next.allowedOrigin ?? "",
      trustedNetwork: next.trustedNetwork ?? false,
    };
    dispatchDraft(savedRevision === undefined
      ? { type: "status", patch }
      : { type: "saved", patch: { ...patch, adminPassword: "" }, revision: savedRevision });
    if (savedRevision !== undefined || !scopeTouchedRef.current) {
      setScopeMode(deriveAccessScope(next.bind, next.allowedOrigin));
      scopeTouchedRef.current = false;
    }
  }, []);

  const refresh = useCallback(async () => {
    try {
      applyStatus(await webServerApi.getStatus());
    } catch (caught) {
      toast.error(t("settings.webServer.toast.loadFailed"), { description: String(caught) });
    }
  }, [applyStatus, t]);

  useEffect(() => {
    void refresh();
    const unlisten = listen<WebServerStatus>(STATUS_EVENT, (event) => applyStatus(event.payload));
    const unsubscribeDevice = webDeviceStatusSource.subscribe(setDeviceStatus);
    void webDeviceApi.getStatus().catch(() => undefined);
    let disposed = false;
    let pending = false;
    const timer = window.setInterval(async () => {
      if (pending) return;
      pending = true;
      try {
        const next = await webServerApi.getStatus();
        if (!disposed) applyStatus(next);
      } catch { /* Explicit actions and initial load report failures. */ }
      finally { pending = false; }
    }, 2_000);
    return () => {
      disposed = true;
      window.clearInterval(timer);
      unsubscribeDevice();
      void unlisten.then((dispose) => dispose());
    };
  }, [applyStatus, refresh]);

  const effectiveUploadWallpaper = uploadWallpaperTouchedRef.current
    ? uploadWallpaper
    : (deviceStatus?.profile?.uploadWallpaper ?? uploadWallpaper);

  const errorText = (error: unknown) => {
    const key = webNetworkErrorKey(error);
    return key ? t(key) : String(error);
  };

  const handleSelectScope = (next: LocalAccessScope, options?: { preserveError?: boolean }) => {
    scopeTouchedRef.current = true;
    setScopeMode(next);
    const applyPatch = (patch: Partial<typeof initialDraft>) => {
      if (options?.preserveError) {
        dispatchDraft({ type: "edit", patch });
      } else {
        edit(patch);
      }
    };
    if (next === "loopback") {
      applyPatch({ bind: "127.0.0.1", preferredInterface: null, allowedOrigin: "", trustedNetwork: false });
      return;
    }
    if (next === "lan") {
      if (webBindScope(bind) === "network") {
        applyPatch({ allowedOrigin: "" });
        return;
      }
      const picked = pickPreferredLanInterface(status?.interfaces ?? [], preferredInterface ?? status?.preferredInterface);
      applyPatch({
        bind: picked?.[1] ?? bind,
        preferredInterface: picked?.[0] ?? null,
        allowedOrigin: "",
      });
      return;
    }
    const nextBind = webBindScope(bind) === "network" ? "127.0.0.1" : bind;
    applyPatch({
      bind: nextBind,
      preferredInterface: null,
      trustedNetwork: /^http:\/\//i.test(allowedOrigin.trim()) ? trustedNetwork : false,
    });
  };

  const guideToTarget = (target: WebServerGuidanceTarget, options?: { preserveError?: boolean }) => {
    if (target === "domainOrigin" && scopeMode !== "domain") {
      handleSelectScope("domain", options);
    } else if (target === "lanTrust" && scopeMode === "loopback") {
      handleSelectScope("lan", options);
    } else if (target === "adminPassword" || target === "adminUsername") {
      if (status?.configured) setCredentialsOpen(true);
    } else if (target === "advancedBind" || target === "advancedPort") {
      setAdvancedOpen(true);
    }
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

  const handleSwitchToDomain = () => {
    guideToTarget("domainOrigin");
  };

  const buildEnableRequest = (overrides?: Partial<EnableLocalWebRequest>): EnableLocalWebRequest => {
    const nextBind = (overrides?.bind ?? bind).trim();
    const nextPreferred = overrides?.preferredInterface !== undefined
      ? overrides.preferredInterface
      : (webBindScope(nextBind) === "network"
        ? (preferredInterface ?? (status?.interfaces ?? []).find(([, ip]) => ip === nextBind)?.[0] ?? null)
        : null);
    const nextOrigin = (overrides?.allowedOrigin !== undefined ? overrides.allowedOrigin : allowedOrigin)?.trim() || null;
    const nextPassword = adminPassword.trim() || null;
    const nextDeviceName = deviceName.trim() || null;
    return {
      bind: nextBind,
      port: Number(overrides?.port ?? port),
      preferredInterface: nextPreferred,
      trustedNetwork: overrides?.trustedNetwork ?? trustedNetwork,
      allowedOrigin: nextOrigin,
      autoStart: overrides?.autoStart ?? autoStart,
      adminUsername: adminUsername.trim(),
      adminPassword: nextPassword,
      deviceName: nextDeviceName,
      uploadWallpaper: effectiveUploadWallpaper,
    };
  };

  const failPrecheck = (messageKey: TranslationKey) => {
    const guidance = webServerErrorGuidance(messageKey);
    const text = t(messageKey);
    setValidationError({ text, key: messageKey, guidance });
    if (guidance?.target) guideToTarget(guidance.target, { preserveError: true });
    toast.error(t("settings.webServer.toast.actionFailed"), { description: text });
  };

  const runEnable = async (
    key: "enable" | "restart" | "rebind",
    successKey: TranslationKey,
    overrides?: Partial<EnableLocalWebRequest>,
  ) => {
    if (!status?.configured && !adminPassword.trim()) {
      failPrecheck("settings.webServer.errorPasswordRequired");
      return;
    }
    const nextBind = (overrides?.bind ?? bind).trim();
    const nextPort = Number(overrides?.port ?? port);
    const nextOrigin = (overrides?.allowedOrigin !== undefined ? overrides.allowedOrigin : allowedOrigin)?.trim() ?? "";
    const nextTrusted = overrides?.trustedNetwork ?? trustedNetwork;

    if (webBindScope(nextBind) === "invalid") {
      failPrecheck("settings.webServer.error.invalidBind");
      return;
    }
    if (!Number.isInteger(nextPort) || nextPort < 1 || nextPort > 65535) {
      failPrecheck("settings.webServer.error.invalidPort");
      return;
    }
    const reqKey = webServerNetworkRequirement(nextBind, nextOrigin, nextTrusted);
    if (reqKey) {
      failPrecheck(reqKey);
      return;
    }

    const savedRevision = draft.revision;
    setValidationError(null);
    clearAttention();
    setWorking(key);
    try {
      const result = await webServerApi.enableLocal(buildEnableRequest(overrides));
      uploadWallpaperTouchedRef.current = false;
      applyStatus(result.server, savedRevision);
      setDeviceStatus(result.device);
      toast.success(t(successKey));
    } catch (caught) {
      const guidance = webServerErrorGuidance(caught);
      const text = errorText(caught);
      setValidationError({ text, key: guidance?.messageKey ?? null, guidance });
      if (guidance?.target) guideToTarget(guidance.target, { preserveError: true });
      toast.error(t("settings.webServer.toast.actionFailed"), { description: text });
      await refresh();
    } finally {
      setWorking(null);
    }
  };

  const runDisable = async () => {
    setWorking("stop");
    setValidationError(null);
    clearAttention();
    try {
      const result = await webServerApi.disableLocal();
      applyStatus(result.server);
      setDeviceStatus(result.device);
      toast.success(t("settings.webServer.toast.stopped"));
    } catch (caught) {
      toast.error(t("settings.webServer.toast.actionFailed"), { description: errorText(caught) });
      await refresh();
    } finally {
      setWorking(null);
    }
  };

  const resetLocalDevice = async () => {
    setWorking("clear");
    try {
      const next = await webDeviceApi.clearPairing();
      setDeviceStatus(next);
      toast.success(t("settings.webDevice.toast.pairingCleared"));
    } catch (caught) {
      toast.error(t("settings.webDevice.toast.actionFailed"), { description: errorText(caught) });
    } finally {
      setWorking(null);
    }
  };

  const handleRebindSuggested = (ip: string, interfaceName: string | null) => {
    scopeTouchedRef.current = true;
    setScopeMode("lan");
    edit({ bind: ip, preferredInterface: interfaceName, allowedOrigin: "" });
    if (status?.running) {
      void runEnable("rebind", "settings.webServer.toast.restartedApplied", {
        bind: ip,
        preferredInterface: interfaceName,
        allowedOrigin: null,
      });
    }
  };

  const busy = working !== null;
  const isConfigured = Boolean(status?.configured);
  const missingNic = detectMissingNicBind(status);
  const networkRequirement = webServerNetworkRequirement(bind, allowedOrigin, trustedNetwork);
  const requirementBlocked = Boolean(networkRequirement && validationError?.key === networkRequirement);
  const statusErrorGuidance = status?.lastError ? webServerErrorGuidance(status.lastError) : null;
  const statusErrorMatchesRequirement = Boolean(
    status?.lastError
    && networkRequirement
    && webNetworkErrorKey(status.lastError) === networkRequirement,
  );
  const topErrorCallout = validationError
    ? (requirementBlocked ? null : validationError)
    : (status?.lastError && !statusErrorMatchesRequirement
      ? { text: errorText(status.lastError), key: statusErrorGuidance?.messageKey ?? null, guidance: statusErrorGuidance }
      : null);

  const stateKey: TranslationKey = status?.stopping
    ? "settings.webServer.state.stopping"
    : status?.running
      ? "settings.webServer.state.running"
      : isConfigured
        ? "settings.webServer.state.stopped"
        : "settings.webServer.state.unconfigured";

  return (
    <SettingsSection
      title={
        <Group gap="xs">
          <SettingsGlyph name="globe" classic={Globe} size={17} />
          <span>{t("settings.webServer.title")}</span>
        </Group>
      }
      description={t("settings.webServer.description")}
      actions={
        <Badge color={status?.running ? "green" : isConfigured ? "gray" : "yellow"} variant="light">
          {t(stateKey)}
        </Badge>
      }
    >
      <Stack gap="md">
        <Stack gap="sm">
          <Group gap="xs" wrap="wrap">
            {!status?.running ? (
              <Button
                size="xs"
                color="green"
                leftSection={<Play size={14} />}
                loading={working === "enable"}
                disabled={busy || Boolean(status?.stopping)}
                onClick={() => void runEnable("enable", "settings.webServer.toast.enabled")}
              >
                {t("settings.webServer.enable")}
              </Button>
            ) : (
              <>
                {draft.dirty && (
                  <Button
                    size="xs"
                    leftSection={<RefreshCw size={14} />}
                    loading={working === "restart" || working === "rebind"}
                    disabled={busy}
                    onClick={() => void runEnable("restart", "settings.webServer.toast.restartedApplied")}
                  >
                    {t("settings.webServer.saveAndRestart")}
                  </Button>
                )}
                <Button
                  size="xs"
                  variant="light"
                  color="red"
                  leftSection={<Square size={13} />}
                  loading={working === "stop"}
                  disabled={busy}
                  onClick={() => void runDisable()}
                >
                  {t("settings.webServer.stop")}
                </Button>
                {draft.dirty && (
                  <Button
                    size="xs"
                    variant="subtle"
                    leftSection={<RotateCcw size={13} />}
                    disabled={busy}
                    onClick={() => {
                      clearAttention();
                      setValidationError(null);
                      dispatchDraft({ type: "reset" });
                      uploadWallpaperTouchedRef.current = false;
                      scopeTouchedRef.current = false;
                      if (status) setScopeMode(deriveAccessScope(status.bind, status.allowedOrigin));
                    }}
                  >
                    {t("settings.webServer.discardChanges")}
                  </Button>
                )}
              </>
            )}
            {status?.stopping && (
              <Button
                size="xs"
                variant="light"
                color="red"
                leftSection={<Square size={13} />}
                loading={working === "stop"}
                disabled={busy}
                onClick={() => void runDisable()}
              >
                {t("settings.webServer.stop")}
              </Button>
            )}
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
                {topErrorCallout.guidance && (topErrorCallout.guidance.target || topErrorCallout.guidance.secondaryAction) && (
                  <Group gap="xs" wrap="wrap">
                    {topErrorCallout.guidance.target && topErrorCallout.guidance.actionLabelKey && (
                      <Button
                        size="xs"
                        variant="light"
                        color="red"
                        disabled={busy}
                        onClick={() => guideToTarget(topErrorCallout.guidance!.target!)}
                      >
                        {t(topErrorCallout.guidance.actionLabelKey)}
                      </Button>
                    )}
                    {topErrorCallout.guidance.secondaryAction === "switchToDomain"
                      && topErrorCallout.guidance.secondaryLabelKey && (
                        <Button
                          size="xs"
                          variant="default"
                          disabled={busy}
                          onClick={handleSwitchToDomain}
                        >
                          {t(topErrorCallout.guidance.secondaryLabelKey)}
                        </Button>
                      )}
                  </Group>
                )}
              </Stack>
            </div>
          )}

          {status?.running && <WebLocalReadyBar status={status} deviceStatus={deviceStatus} />}
        </Stack>

        <WebLocalAccessScope
          scopeMode={scopeMode}
          bind={bind}
          port={port}
          allowedOrigin={allowedOrigin}
          trustedNetwork={trustedNetwork}
          interfaces={status?.interfaces ?? []}
          missingNic={missingNic}
          serverRunning={Boolean(status?.running)}
          busy={busy}
          showOtherInterfaces={showOtherInterfaces}
          attentionTarget={attentionTarget}
          requirementBlocked={requirementBlocked}
          lanTrustWrapRef={lanTrustWrapRef}
          lanTrustInputRef={lanTrustInputRef}
          domainOriginWrapRef={domainOriginWrapRef}
          domainOriginInputRef={domainOriginInputRef}
          onSelectScope={handleSelectScope}
          onSelectInterface={(ip, name) => {
            scopeTouchedRef.current = true;
            edit({ bind: ip, preferredInterface: name, allowedOrigin: "" });
          }}
          onToggleOtherInterfaces={() => setShowOtherInterfaces((open) => !open)}
          onChangeAllowedOrigin={(value) => {
            scopeTouchedRef.current = true;
            edit({ allowedOrigin: value });
          }}
          onChangeTrustedNetwork={(checked) => edit({ trustedNetwork: checked })}
          onRebindSuggested={handleRebindSuggested}
          onGuideToTarget={guideToTarget}
          onSwitchToDomain={handleSwitchToDomain}
        />

        {!isConfigured ? (
          <Stack gap="sm">
            <Stack gap={2}>
              <Text fw={600} size="sm" c="var(--on-surface)">{t("settings.webServer.passwordFirstTimeTitle")}</Text>
              <Text size="xs" c="var(--settings-muted)">{t("settings.webServer.passwordFirstTimeDescription")}</Text>
            </Stack>
            <div className="settings-form-grid">
              <div
                ref={adminUsernameWrapRef}
                className="settings-attention-field settings-attention-target"
                data-attention={attentionTarget === "adminUsername" ? "true" : undefined}
                data-attention-tone="danger"
              >
                <TextInput
                  ref={adminUsernameInputRef}
                  label={t("settings.webServer.adminUsername")}
                  inputWrapperOrder={INPUT_WRAPPER_ORDER}
                  value={adminUsername}
                  disabled={busy}
                  onChange={(event) => edit({ adminUsername: event.currentTarget.value })}
                />
              </div>
              <div
                ref={adminPasswordWrapRef}
                className="settings-attention-field settings-attention-target"
                data-attention={attentionTarget === "adminPassword" ? "true" : undefined}
                data-attention-tone="danger"
              >
                <PasswordInput
                  ref={adminPasswordInputRef}
                  label={t("settings.webServer.adminPassword")}
                  inputWrapperOrder={INPUT_WRAPPER_ORDER}
                  value={adminPassword}
                  disabled={busy}
                  required
                  placeholder={t("settings.webServer.passwordFirstTimePlaceholder")}
                  onChange={(event) => edit({ adminPassword: event.currentTarget.value })}
                />
              </div>
            </div>
          </Stack>
        ) : (
          <Box>
            <UnstyledButton
              className="settings-disclosure-trigger"
              onClick={() => setCredentialsOpen((open) => !open)}
              aria-expanded={credentialsOpen}
            >
              <Group justify="space-between" wrap="nowrap">
                <div>
                  <Text fw={600} size="sm" c="var(--on-surface)">{t("settings.webServer.changeCredentialsTitle")}</Text>
                  <Text size="xs" c="var(--settings-muted)">{t("settings.webServer.changeCredentialsDescription")}</Text>
                </div>
                {credentialsOpen ? <ChevronUp size={17} /> : <ChevronDown size={17} />}
              </Group>
            </UnstyledButton>
            <Collapse expanded={credentialsOpen} keepMounted={false}>
              <div className="settings-form-grid" style={{ marginTop: 12 }}>
                <div
                  ref={adminUsernameWrapRef}
                  className="settings-attention-field settings-attention-target"
                  data-attention={attentionTarget === "adminUsername" ? "true" : undefined}
                  data-attention-tone="danger"
                >
                  <TextInput
                    ref={adminUsernameInputRef}
                    label={t("settings.webServer.adminUsername")}
                    inputWrapperOrder={INPUT_WRAPPER_ORDER}
                    value={adminUsername}
                    disabled={busy}
                    onChange={(event) => edit({ adminUsername: event.currentTarget.value })}
                  />
                </div>
                <div
                  ref={adminPasswordWrapRef}
                  className="settings-attention-field settings-attention-target"
                  data-attention={attentionTarget === "adminPassword" ? "true" : undefined}
                  data-attention-tone="danger"
                >
                  <PasswordInput
                    ref={adminPasswordInputRef}
                    label={t("settings.webServer.adminPassword")}
                    inputWrapperOrder={INPUT_WRAPPER_ORDER}
                    value={adminPassword}
                    disabled={busy}
                    placeholder={t("settings.webServer.passwordUnchanged")}
                    onChange={(event) => edit({ adminPassword: event.currentTarget.value })}
                  />
                </div>
              </div>
            </Collapse>
          </Box>
        )}

        <Box>
          <UnstyledButton
            className="settings-disclosure-trigger"
            onClick={() => setAdvancedOpen((open) => !open)}
            aria-expanded={advancedOpen}
          >
            <Group justify="space-between" wrap="nowrap">
              <div>
                <Text fw={600} size="sm" c="var(--on-surface)">{t("settings.webServer.localAdvancedTitle")}</Text>
                <Text size="xs" c="var(--settings-muted)">{t("settings.webServer.localAdvancedDescription")}</Text>
              </div>
              {advancedOpen ? <ChevronUp size={17} /> : <ChevronDown size={17} />}
            </Group>
          </UnstyledButton>
          <Collapse expanded={advancedOpen} keepMounted={false}>
            <Stack gap="sm" mt="sm">
              <div className="settings-form-grid">
                <div
                  ref={advancedPortWrapRef}
                  className="settings-attention-field settings-attention-target"
                  data-attention={attentionTarget === "advancedPort" ? "true" : undefined}
                  data-attention-tone="danger"
                >
                  <NumberInput
                    ref={advancedPortInputRef}
                    label={t("settings.webServer.port")}
                    inputWrapperOrder={INPUT_WRAPPER_ORDER}
                    min={1}
                    max={65535}
                    value={port}
                    disabled={busy}
                    onChange={(value) => edit({ port: value })}
                  />
                </div>
                <div
                  ref={advancedBindWrapRef}
                  className="settings-attention-field settings-attention-target"
                  data-attention={attentionTarget === "advancedBind" ? "true" : undefined}
                  data-attention-tone="danger"
                >
                  <TextInput
                    ref={advancedBindInputRef}
                    label={t("settings.webServer.bind")}
                    description={t("settings.webServer.bindHint")}
                    inputWrapperOrder={INPUT_WRAPPER_ORDER}
                    value={bind}
                    disabled={busy}
                    placeholder="127.0.0.1"
                    onChange={(event) => {
                      const value = event.currentTarget.value;
                      scopeTouchedRef.current = true;
                      edit({ bind: value, preferredInterface: null });
                      setScopeMode(deriveAccessScope(value, allowedOrigin));
                    }}
                  />
                </div>
                <TextInput
                  label={t("settings.webDevice.deviceName")}
                  inputWrapperOrder={INPUT_WRAPPER_ORDER}
                  placeholder={deviceStatus?.profile?.name || t("settings.webDevice.defaultName")}
                  value={deviceName}
                  disabled={busy}
                  onChange={(event) => edit({ deviceName: event.currentTarget.value })}
                />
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
              </div>

              <Switch
                checked={autoStart}
                disabled={busy}
                onChange={(event) => edit({ autoStart: event.currentTarget.checked })}
                label={t("settings.webServer.localAutoStart")}
                description={t("settings.webServer.localAutoStartHint")}
              />
              <Switch
                checked={effectiveUploadWallpaper}
                disabled={busy}
                onChange={(event) => {
                  uploadWallpaperTouchedRef.current = true;
                  edit({ uploadWallpaper: event.currentTarget.checked });
                }}
                label={t("settings.webDevice.uploadWallpaper")}
                description={t("settings.webDevice.uploadWallpaperHint")}
              />

              <Group gap="xs" wrap="wrap">
                <Button
                  size="xs"
                  variant="subtle"
                  color="red"
                  leftSection={<Trash2 size={14} />}
                  loading={working === "clear"}
                  disabled={busy || !deviceStatus?.configured}
                  onClick={() => void resetLocalDevice()}
                >
                  {t("settings.webDevice.resetDevice")}
                </Button>
              </Group>
            </Stack>
          </Collapse>
        </Box>
      </Stack>
    </SettingsSection>
  );
}
