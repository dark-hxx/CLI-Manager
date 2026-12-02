import type { RefObject } from "react";
import { Button, Checkbox, Group, SegmentedControl, Stack, Text, TextInput } from "@mantine/core";
import { Check, ChevronDown, ChevronUp, RefreshCw, ShieldAlert } from "lucide-react";
import { useI18n, type TranslationKey } from "../../../shared/i18n/index";
import {
  webBindScope,
  webServerErrorGuidance,
  webServerNetworkRequirement,
  type WebServerGuidanceTarget,
} from "../lib/webNetworkGuidance";
import {
  classifyNetworkInterfaces,
  deriveLanBrowserOrigin,
  type ClassifiedNetworkInterface,
  type LocalAccessScope,
  type MissingNicBindInfo,
} from "../lib/webRemoteMode";

const INPUT_WRAPPER_ORDER: Array<"label" | "input" | "description" | "error"> = [
  "label",
  "input",
  "description",
  "error",
];

const NIC_CATEGORY_LABEL_KEY: Record<ClassifiedNetworkInterface["category"], TranslationKey> = {
  lan: "settings.webServer.nic.category.lan",
  vpn: "settings.webServer.nic.category.vpn",
  other: "settings.webServer.nic.category.other",
};

interface WebLocalAccessScopeProps {
  scopeMode: LocalAccessScope;
  bind: string;
  port: number | string;
  allowedOrigin: string;
  trustedNetwork: boolean;
  interfaces: Array<[string, string]>;
  missingNic: MissingNicBindInfo;
  serverRunning: boolean;
  busy: boolean;
  showOtherInterfaces?: boolean;
  attentionTarget?: WebServerGuidanceTarget | null;
  requirementBlocked?: boolean;
  lanTrustWrapRef?: RefObject<HTMLDivElement | null>;
  lanTrustInputRef?: RefObject<HTMLInputElement | null>;
  domainOriginWrapRef?: RefObject<HTMLDivElement | null>;
  domainOriginInputRef?: RefObject<HTMLInputElement | null>;
  onSelectScope: (next: LocalAccessScope) => void;
  onSelectInterface: (ip: string, interfaceName: string | null) => void;
  onToggleOtherInterfaces?: () => void;
  onChangeAllowedOrigin: (value: string) => void;
  onChangeTrustedNetwork: (checked: boolean) => void;
  onRebindSuggested: (ip: string, interfaceName: string | null) => void;
  onGuideToTarget?: (target: WebServerGuidanceTarget) => void;
  onSwitchToDomain?: () => void;
}

export function WebLocalAccessScope({
  scopeMode,
  bind,
  port,
  allowedOrigin,
  trustedNetwork,
  interfaces,
  missingNic,
  serverRunning,
  busy,
  showOtherInterfaces = false,
  attentionTarget = null,
  requirementBlocked = false,
  lanTrustWrapRef,
  lanTrustInputRef,
  domainOriginWrapRef,
  domainOriginInputRef,
  onSelectScope,
  onSelectInterface,
  onToggleOtherInterfaces,
  onChangeAllowedOrigin,
  onChangeTrustedNetwork,
  onRebindSuggested,
  onGuideToTarget,
  onSwitchToDomain,
}: WebLocalAccessScopeProps) {
  const { t } = useI18n();
  const bindScope = webBindScope(bind);
  const networkExposed = bindScope === "network" || bindScope === "all";
  const networkRequirement = webServerNetworkRequirement(bind, allowedOrigin, trustedNetwork);
  const requirementGuidance = networkRequirement ? webServerErrorGuidance(networkRequirement) : null;
  const lanPreview = deriveLanBrowserOrigin(bind, port);

  const classifiedNics = classifyNetworkInterfaces(interfaces, bind);
  const hasPrimaryNics = classifiedNics.primary.length > 0;
  const visiblePrimaryNics = hasPrimaryNics ? classifiedNics.primary : classifiedNics.other;
  const collapsibleOtherNics = hasPrimaryNics ? classifiedNics.other : [];
  const domainUsesPlainHttp = /^http:\/\//i.test(allowedOrigin.trim());
  const trustPending = !trustedNetwork && networkExposed && !/^https:\/\//i.test(allowedOrigin.trim());

  const suggestedTarget = missingNic.suggestedIp
    ? (missingNic.suggestedName ? `${missingNic.suggestedName} (${missingNic.suggestedIp})` : missingNic.suggestedIp)
    : "";

  const renderNicCard = (item: ClassifiedNetworkInterface) => {
    const selected = item.isCurrentBind;
    return (
      <button
        key={item.ip}
        type="button"
        className="settings-nic-card"
        data-selected={selected ? "true" : undefined}
        aria-pressed={selected}
        disabled={busy}
        onClick={() => onSelectInterface(item.ip, item.name)}
      >
        <div className="settings-nic-card-head">
          <span className="settings-nic-badge" data-category={item.category}>
            {t(NIC_CATEGORY_LABEL_KEY[item.category])}
          </span>
          <span className="settings-nic-name" title={item.name}>
            {item.name}
          </span>
          {selected && (
            <span className="settings-nic-check" aria-hidden="true">
              <Check size={12} strokeWidth={2.5} />
            </span>
          )}
        </div>
        <div className="settings-nic-ip">{item.ip}</div>
      </button>
    );
  };

  const renderTrustCheckbox = () => (
    <div
      ref={lanTrustWrapRef}
      className="settings-consent-box settings-attention-target"
      data-pending={trustPending ? "true" : undefined}
      data-attention={attentionTarget === "lanTrust" ? "true" : undefined}
      data-attention-tone={requirementBlocked ? "danger" : "warning"}
    >
      <Checkbox
        ref={lanTrustInputRef}
        checked={trustedNetwork}
        disabled={busy}
        onChange={(event) => onChangeTrustedNetwork(event.currentTarget.checked)}
        label={t("settings.webServer.scope.lanTrustLabel")}
        description={t("settings.webServer.trustedNetworkHint")}
      />
    </div>
  );

  return (
    <Stack gap="sm">
      <Stack gap={2}>
        <Text fw={600} size="sm" c="var(--on-surface)">{t("settings.webServer.scope.title")}</Text>
        <Text size="xs" c="var(--settings-muted)">{t("settings.webServer.scope.description")}</Text>
      </Stack>

      {missingNic.missing && missingNic.staleIp && (
        <div className="settings-callout" data-tone="warning">
          <Stack gap="xs">
            <Group gap="xs" align="flex-start" wrap="nowrap">
              <ShieldAlert size={16} color="var(--warning)" style={{ flexShrink: 0, marginTop: 2 }} />
              <Stack gap={2}>
                <Text fw={600} size="xs" c="var(--on-surface)">{t("settings.webServer.dhcp.title")}</Text>
                <Text size="xs" c="var(--settings-muted)">
                  {t("settings.webServer.dhcp.description", { staleIp: missingNic.staleIp })}
                </Text>
              </Stack>
            </Group>
            {missingNic.suggestedIp && (
              <Group gap="xs" wrap="wrap">
                <Button
                  size="xs"
                  variant="light"
                  color="yellow"
                  leftSection={<RefreshCw size={14} />}
                  disabled={busy}
                  onClick={() => onRebindSuggested(missingNic.suggestedIp!, missingNic.suggestedName)}
                >
                  {t(serverRunning ? "settings.webServer.dhcp.rebind" : "settings.webServer.dhcp.rebindDraft", {
                    target: suggestedTarget,
                  })}
                </Button>
              </Group>
            )}
          </Stack>
        </div>
      )}

      <SegmentedControl
        size="xs"
        disabled={busy}
        value={scopeMode}
        onChange={(value) => onSelectScope(value as LocalAccessScope)}
        data={[
          { value: "loopback", label: t("settings.webServer.scope.loopback") },
          { value: "lan", label: t("settings.webServer.scope.lan") },
          { value: "domain", label: t("settings.webServer.scope.domain") },
        ]}
      />

      {scopeMode === "loopback" && (
        <Text size="xs" c="var(--settings-muted)">{t("settings.webServer.scope.loopbackHint")}</Text>
      )}

      {scopeMode === "lan" && (
        <Stack gap="sm">
          {visiblePrimaryNics.length > 0 ? (
            <Stack gap="xs">
              <Stack gap={2}>
                <Text fw={500} size="sm" c="var(--on-surface)">{t("settings.webServer.interface")}</Text>
                <Text size="xs" c="var(--settings-muted)">
                  {t(hasPrimaryNics ? "settings.webServer.interfaceHint" : "settings.webServer.nic.onlyOtherHint")}
                </Text>
              </Stack>
              <div className="settings-nic-grid" role="group" aria-label={t("settings.webServer.interface")}>
                {visiblePrimaryNics.map(renderNicCard)}
              </div>
              {collapsibleOtherNics.length > 0 && (
                <>
                  <button
                    type="button"
                    className="settings-nic-toggle"
                    aria-expanded={showOtherInterfaces}
                    disabled={busy}
                    onClick={() => onToggleOtherInterfaces?.()}
                  >
                    {showOtherInterfaces ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
                    <span>
                      {showOtherInterfaces
                        ? t("settings.webServer.nic.hideOther")
                        : t("settings.webServer.nic.showOther", { count: collapsibleOtherNics.length })}
                    </span>
                  </button>
                  {showOtherInterfaces && (
                    <div className="settings-nic-grid">
                      {collapsibleOtherNics.map(renderNicCard)}
                    </div>
                  )}
                </>
              )}
            </Stack>
          ) : (
            <div className="settings-callout" data-tone="warning">
              <Stack gap="xs">
                <Text size="xs" c="var(--warning)">{t("settings.webServer.scope.lanNoInterface")}</Text>
                {onGuideToTarget && (
                  <Group gap="xs" wrap="wrap">
                    <Button
                      size="xs"
                      variant="light"
                      color="yellow"
                      disabled={busy}
                      onClick={() => onGuideToTarget("advancedBind")}
                    >
                      {t("settings.webServer.guide.openAdvanced")}
                    </Button>
                  </Group>
                )}
              </Stack>
            </div>
          )}

          {lanPreview && (
            <div className="settings-subpanel">
              <Text size="xs" c="var(--settings-muted)">{t("settings.webServer.scope.lanPreview")}</Text>
              <Text ff="var(--font-ui-mono)" size="xs" fw={500} style={{ overflowWrap: "anywhere" }}>{lanPreview}</Text>
            </div>
          )}

          {renderTrustCheckbox()}

          {networkExposed && (
            <Group gap="xs" align="flex-start" wrap="nowrap">
              <ShieldAlert size={16} color="var(--warning)" style={{ flexShrink: 0, marginTop: 2 }} />
              <Text size="xs" c="var(--warning)">
                {t(bindScope === "all" ? "settings.webServer.allInterfacesWarning" : "settings.webServer.networkWarning")}
              </Text>
            </Group>
          )}
        </Stack>
      )}

      {scopeMode === "domain" && (
        <Stack gap="sm">
          <div
            ref={domainOriginWrapRef}
            className="settings-attention-field settings-attention-target"
            data-attention={attentionTarget === "domainOrigin" ? "true" : undefined}
            data-attention-tone="danger"
          >
            <TextInput
              ref={domainOriginInputRef}
              label={t("settings.webServer.allowedOrigin")}
              description={t("settings.webServer.allowedOriginHint")}
              inputWrapperOrder={INPUT_WRAPPER_ORDER}
              placeholder="https://cli.example.com"
              value={allowedOrigin}
              disabled={busy}
              onChange={(event) => onChangeAllowedOrigin(event.currentTarget.value)}
            />
          </div>
          <Text size="xs" c="var(--settings-muted)">{t("settings.webServer.scope.domainHint")}</Text>
          {(domainUsesPlainHttp || networkExposed) && renderTrustCheckbox()}
          {networkExposed && (
            <Group gap="xs" align="flex-start" wrap="nowrap">
              <ShieldAlert size={16} color="var(--warning)" style={{ flexShrink: 0, marginTop: 2 }} />
              <Text size="xs" c="var(--warning)">
                {t(bindScope === "all" ? "settings.webServer.allInterfacesWarning" : "settings.webServer.networkWarning")}
              </Text>
            </Group>
          )}
        </Stack>
      )}

      {networkRequirement && (
        <div className="settings-callout" data-tone={requirementBlocked ? "danger" : "warning"}>
          <Stack gap="xs">
            <Group gap="xs" align="flex-start" wrap="nowrap">
              <ShieldAlert
                size={16}
                color={requirementBlocked ? "var(--danger)" : "var(--warning)"}
                style={{ flexShrink: 0, marginTop: 2 }}
              />
              <Text size="xs" c={requirementBlocked ? "var(--danger)" : "var(--warning)"} role="status">
                {t(networkRequirement)}
              </Text>
            </Group>
            {requirementGuidance && (requirementGuidance.target || requirementGuidance.secondaryAction) && (
              <Group gap="xs" wrap="wrap">
                {requirementGuidance.target && requirementGuidance.actionLabelKey && (
                  <Button
                    size="xs"
                    variant="light"
                    color={requirementBlocked ? "red" : "yellow"}
                    disabled={busy}
                    onClick={() => onGuideToTarget?.(requirementGuidance.target!)}
                  >
                    {t(requirementGuidance.actionLabelKey)}
                  </Button>
                )}
                {requirementGuidance.secondaryAction === "switchToDomain" && (
                  scopeMode === "domain" ? (
                    <Button
                      size="xs"
                      variant="default"
                      disabled={busy}
                      onClick={() => onGuideToTarget?.("domainOrigin")}
                    >
                      {t("settings.webServer.guide.fillDomainOrigin")}
                    </Button>
                  ) : (
                    <Button
                      size="xs"
                      variant="default"
                      disabled={busy}
                      onClick={() => onSwitchToDomain?.()}
                    >
                      {t(requirementGuidance.secondaryLabelKey!)}
                    </Button>
                  )
                )}
              </Group>
            )}
          </Stack>
        </div>
      )}
    </Stack>
  );
}
