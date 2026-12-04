import { invoke } from "@tauri-apps/api/core";
import type { WebDeviceStatus } from "./webDevice";
import { webDeviceStatusSource } from "./webDeviceStatus";

export interface WebServerStatus {
  trustedNetwork: boolean;
  localDeviceUrl: string;
  interfaces: Array<[string, string]>;
  configured: boolean;
  running: boolean;
  stopping: boolean;
  autoStart: boolean;
  bind: string;
  port: number;
  url: string;
  allowedOrigin: string | null;
  networkExposed: boolean;
  lastError: string | null;
  adminUsername?: string;
  preferredInterface?: string | null;
  bindIpMissing?: boolean;
  suggestedRebindIp?: string | null;
}

export interface WebServerConfigInput {
  trustedNetwork: boolean;
  autoStart: boolean;
  bind: string;
  port: number;
  adminUsername: string;
  adminPassword?: string;
  allowedOrigin?: string;
}

export interface EnableLocalWebRequest {
  bind: string;
  port: number;
  preferredInterface?: string | null;
  trustedNetwork: boolean;
  allowedOrigin?: string | null;
  autoStart: boolean;
  adminUsername: string;
  adminPassword?: string | null;
  deviceName?: string | null;
  uploadWallpaper: boolean;
}

export interface LocalWebStatus {
  server: WebServerStatus;
  device: WebDeviceStatus;
}

export const webServerApi = {
  getStatus: () => invoke<WebServerStatus>("web_server_get_status"),
  saveConfig: (request: WebServerConfigInput) => invoke<WebServerStatus>("web_server_save_config", { request }),
  start: () => invoke<WebServerStatus>("web_server_start"),
  stop: () => invoke<WebServerStatus>("web_server_stop"),
  restart: () => invoke<WebServerStatus>("web_server_restart"),
  enableLocal: (request: EnableLocalWebRequest) =>
    webDeviceStatusSource.applyOrdered(
      () => invoke<LocalWebStatus>("web_remote_enable_local", { request }),
      (result) => result.device,
    ),
  disableLocal: () =>
    webDeviceStatusSource.applyOrdered(
      () => invoke<LocalWebStatus>("web_remote_disable_local"),
      (result) => result.device,
    ),
};
