import { useEffect, useRef, useState } from "react";
import { SegmentedControl, Stack } from "@mantine/core";
import { useI18n } from "../../../../shared/i18n/index";
import { webDeviceApi, type WebDeviceStatus } from "../../../../shared/lib/webDevice";
import { webDeviceStatusSource } from "../../../../shared/lib/webDeviceStatus";
import { webServerApi, type WebServerStatus } from "../../../../shared/lib/webServer";
import { detectInitialRemoteMode, type RemoteConnectionMode } from "../../lib/webRemoteMode";
import { WebDeviceSettingsSection } from "../WebDeviceSettingsSection";
import { WebServerSettingsSection } from "../WebServerSettingsSection";

// 远程连接按「本机 Web 服务 / 连接远程服务器」模式切换；不加载已退役的消息平台或托管状态。
export function RemoteConnectionsSettingsPage() {
  const { t } = useI18n();
  const [mode, setMode] = useState<RemoteConnectionMode>("local");
  const manualModeRef = useRef(false);
  const autoDetectedRef = useRef(false);

  useEffect(() => {
    let disposed = false;
    let serverStatus: WebServerStatus | null = null;
    let deviceStatus: WebDeviceStatus | null = null;
    let serverLoaded = false;
    let deviceLoaded = false;

    const tryAutoDetect = () => {
      if (disposed || manualModeRef.current || autoDetectedRef.current) return;
      if (!serverLoaded || !deviceLoaded) return;
      autoDetectedRef.current = true;
      setMode(detectInitialRemoteMode(serverStatus, deviceStatus));
    };

    const unsubscribe = webDeviceStatusSource.subscribe((next) => {
      deviceStatus = next;
      deviceLoaded = true;
      tryAutoDetect();
    });

    void webServerApi.getStatus()
      .then((next) => {
        serverStatus = next;
        serverLoaded = true;
        tryAutoDetect();
      })
      .catch(() => {
        serverLoaded = true;
        tryAutoDetect();
      });

    void webDeviceApi.getStatus()
      .then((next) => {
        deviceStatus = next;
        deviceLoaded = true;
        tryAutoDetect();
      })
      .catch(() => {
        deviceLoaded = true;
        tryAutoDetect();
      });

    return () => {
      disposed = true;
      unsubscribe();
    };
  }, []);

  const handleModeChange = (next: string) => {
    manualModeRef.current = true;
    setMode(next as RemoteConnectionMode);
  };

  return (
    <Stack gap="md" w="100%">
      <SegmentedControl
        aria-label={t("settings.remoteConnections.mode.label")}
        value={mode}
        onChange={handleModeChange}
        data={[
          { value: "local", label: t("settings.remoteConnections.mode.local") },
          { value: "remote", label: t("settings.remoteConnections.mode.remote") },
        ]}
      />
      {mode === "local" ? <WebServerSettingsSection /> : <WebDeviceSettingsSection />}
    </Stack>
  );
}
