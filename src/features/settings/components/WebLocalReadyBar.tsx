import { Badge, Button, Divider, Group, Stack, Text } from "@mantine/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Copy, ExternalLink } from "lucide-react";
import { toast } from "sonner";
import { useI18n, type TranslationKey } from "../../../shared/i18n/index";
import type { WebDeviceStatus } from "../../../shared/lib/webDevice";
import type { WebServerStatus } from "../../../shared/lib/webServer";
import { WebMobileAccess } from "./WebMobileAccess";

interface WebLocalReadyBarProps {
  status: WebServerStatus;
  deviceStatus: WebDeviceStatus | null;
}

export function WebLocalReadyBar({ status, deviceStatus }: WebLocalReadyBarProps) {
  const { t } = useI18n();
  const effectiveUrl = status.allowedOrigin || status.url;
  const isLoopbackOnly = !status.networkExposed && !status.allowedOrigin;

  const deviceBadgeColor = deviceStatus?.connected && deviceStatus?.paired
    ? "green"
    : deviceStatus?.running
      ? "yellow"
      : "gray";
  const deviceBadgeKey: TranslationKey = deviceStatus?.connected && deviceStatus?.paired
    ? "settings.webServer.ready.deviceReady"
    : deviceStatus?.running
      ? "settings.webServer.ready.deviceConnecting"
      : "settings.webServer.ready.deviceOffline";

  const copyEffectiveUrl = async () => {
    try {
      await navigator.clipboard.writeText(effectiveUrl);
      toast.success(t("settings.webServer.toast.copied"));
    } catch (caught) {
      toast.error(t("settings.webServer.toast.actionFailed"), { description: String(caught) });
    }
  };

  const openInBrowser = async () => {
    try {
      await openUrl(effectiveUrl);
    } catch (caught) {
      toast.error(t("settings.webServer.toast.openFailed"), { description: String(caught) });
    }
  };

  return (
    <div className="settings-subpanel">
      <Stack gap="sm">
        <Group justify="space-between" align="center" gap="xs" wrap="wrap">
          <Stack gap={2} style={{ minWidth: 0, flex: "1 1 200px" }}>
            <Text size="xs" c="var(--settings-muted)">{t("settings.webServer.ready.title")}</Text>
            <Text ff="var(--font-ui-mono)" fw={600} size="sm" style={{ overflowWrap: "anywhere" }}>
              {effectiveUrl}
            </Text>
          </Stack>
          <Badge color={deviceBadgeColor} variant="light">
            {t(deviceBadgeKey)}
          </Badge>
        </Group>

        <Group gap="xs" wrap="wrap">
          <Button size="xs" variant="light" leftSection={<ExternalLink size={14} />} onClick={() => void openInBrowser()}>
            {t("settings.webServer.ready.openBrowser")}
          </Button>
          <Button size="xs" variant="default" leftSection={<Copy size={14} />} onClick={() => void copyEffectiveUrl()}>
            {t("settings.webServer.ready.copyUrl")}
          </Button>
        </Group>

        <Divider color="var(--settings-divider)" />

        <WebMobileAccess
          serverUrl={status.localDeviceUrl}
          publicAccessUrl={isLoopbackOnly ? "" : effectiveUrl}
          trustedNetwork={status.trustedNetwork}
          paired={Boolean(deviceStatus?.paired)}
          loopbackScope={isLoopbackOnly}
        />
      </Stack>
    </div>
  );
}
