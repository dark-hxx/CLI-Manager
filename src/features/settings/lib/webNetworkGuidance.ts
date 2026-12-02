import type { TranslationKey } from "../../../shared/i18n/index";

type BindScope = "loopback" | "network" | "all" | "invalid";

export type WebServerGuidanceTarget =
  | "lanTrust"
  | "domainOrigin"
  | "adminPassword"
  | "adminUsername"
  | "advancedBind"
  | "advancedPort";

export type WebServerSecondaryAction = "switchToDomain";

export interface WebServerErrorGuidance {
  messageKey: TranslationKey | null;
  target: WebServerGuidanceTarget | null;
  actionLabelKey: TranslationKey | null;
  secondaryAction?: WebServerSecondaryAction;
  secondaryLabelKey?: TranslationKey;
}

export type WebDeviceGuidanceTarget =
  | "serverUrl"
  | "publicAccessUrl"
  | "remoteTrust";

export interface WebDeviceErrorGuidance {
  messageKey: TranslationKey | null;
  target: WebDeviceGuidanceTarget | null;
  actionLabelKey: TranslationKey | null;
}

// 仅供界面提示，不代替 Rust 的本机网卡、地址和 Origin 校验，也不自动授予信任。
export function webBindScope(value: string): BindScope {
  const ip = value.trim();
  if (/^(0|[1-9]\d{0,2})(\.(0|[1-9]\d{0,2})){3}$/.test(ip)) {
    const parts = ip.split(".").map(Number);
    if (parts.some((part) => part > 255)) return "invalid";
    if (parts[0] === 127) return "loopback";
    return ip === "0.0.0.0" ? "all" : "network";
  }
  if (!ip.includes(":") || !/^[\da-f:.]+$/i.test(ip)) return "invalid";
  try {
    const host = new URL(`http://[${ip}]`).hostname;
    return host === "[::1]" ? "loopback" : host === "[::]" ? "all" : "network";
  } catch { return "invalid"; }
}

export function webServerNetworkRequirement(bind: string, origin: string, trusted: boolean): TranslationKey | null {
  const scope = webBindScope(bind);
  if (scope === "all" && !origin.trim()) return "settings.webServer.error.originRequired";
  if ((scope === "network" || scope === "all") && !trusted && !/^https:\/\//i.test(origin.trim())) {
    return "settings.webServer.error.trustedNetworkRequired";
  }
  return null;
}

// 设备地址和浏览器来源分别检查；HTTPS 浏览器来源不能替代设备 WS 通道的显式信任。
export function webDeviceNeedsNetworkTrust(serverUrl: string, publicUrl: string, trusted: boolean): boolean {
  if (trusted) return false;
  return [serverUrl, publicUrl].some((value) => {
    try {
      const url = new URL(value.trim());
      if (url.protocol !== "http:" && url.protocol !== "ws:") return false;
      const host = url.hostname.replace(/^\[|\]$/g, "");
      return host.toLowerCase() !== "localhost" && webBindScope(host) !== "loopback";
    } catch { return false; }
  });
}

// 保留现有 IPC 错误字符串兼容性；未知错误仍显示原始诊断。
export function webNetworkErrorKey(error: unknown): TranslationKey | null {
  switch (String(error)) {
    case "admin_password_required": return "settings.webServer.errorPasswordRequired";
    case "web_server_still_stopping": return "settings.webServer.error.stopping";
    case "Web server admin username must contain 1 to 128 bytes":
      return "settings.webServer.error.adminUsername";
    case "Web server admin password cannot exceed 1024 bytes":
      return "settings.webServer.error.adminPassword";
    case "Web server bind address must be a valid IP address":
      return "settings.webServer.error.invalidBind";
    case "Web server bind address is not assigned to a local network interface":
      return "settings.webServer.error.bindUnavailable";
    case "Web server port must be between 1 and 65535":
      return "settings.webServer.error.invalidPort";
    case "Enable trusted network HTTP explicitly, or configure an HTTPS browser origin":
      return "settings.webServer.error.trustedNetworkRequired";
    case "Allowed Origin is required when listening on all network interfaces":
      return "settings.webServer.error.originRequired";
    case "Allowed Origin must be a valid HTTP or HTTPS origin":
    case "Allowed Origin must contain only an HTTP or HTTPS scheme, host, and optional port":
    case "Allowed Origin is not a valid network origin":
      return "settings.webServer.error.invalidOrigin";
    case "remote web device server must use TLS":
    case "public access URL requires HTTPS or explicit trusted network mode":
      return "settings.webDevice.error.trustedNetworkRequired";
    case "invalid web device server URL":
    case "web device URL must not contain credentials, query, or fragment":
    case "web device server URL requires a scheme":
    case "web device server URL requires a host":
    case "web device server URL must use http, https, ws, or wss":
    case "web device server URL requires an authority":
      return "settings.webDevice.error.invalidServerUrl";
    case "invalid public access URL":
    case "public access URL must be an HTTP(S) origin without credentials or path":
      return "settings.webDevice.error.invalidPublicUrl";
    default: return null;
  }
}

export function webServerErrorGuidance(errorOrKey: unknown): WebServerErrorGuidance | null {
  const raw = String(errorOrKey ?? "");
  const key: TranslationKey | null = raw.startsWith("settings.webServer.")
    ? (raw as TranslationKey)
    : webNetworkErrorKey(errorOrKey);

  switch (key) {
    case "settings.webServer.error.trustedNetworkRequired":
      return {
        messageKey: key,
        target: "lanTrust",
        actionLabelKey: "settings.webServer.guide.checkLanTrust",
        secondaryAction: "switchToDomain",
        secondaryLabelKey: "settings.webServer.guide.switchToDomain",
      };
    case "settings.webServer.error.originRequired":
    case "settings.webServer.error.invalidOrigin":
      return {
        messageKey: key,
        target: "domainOrigin",
        actionLabelKey: "settings.webServer.guide.fillDomainOrigin",
      };
    case "settings.webServer.errorPasswordRequired":
    case "settings.webServer.error.adminPassword":
      return {
        messageKey: key,
        target: "adminPassword",
        actionLabelKey: "settings.webServer.guide.fillAdminPassword",
      };
    case "settings.webServer.error.adminUsername":
      return {
        messageKey: key,
        target: "adminUsername",
        actionLabelKey: "settings.webServer.guide.fillAdminUsername",
      };
    case "settings.webServer.error.invalidBind":
    case "settings.webServer.error.bindUnavailable":
      return {
        messageKey: key,
        target: "advancedBind",
        actionLabelKey: "settings.webServer.guide.openAdvanced",
      };
    case "settings.webServer.error.invalidPort":
      return {
        messageKey: key,
        target: "advancedPort",
        actionLabelKey: "settings.webServer.guide.openAdvanced",
      };
    case "settings.webServer.error.stopping":
      return {
        messageKey: key,
        target: null,
        actionLabelKey: null,
      };
    default:
      break;
  }

  if (/os error 10048|address already in use|addrinuse/i.test(raw)) {
    return {
      messageKey: null,
      target: "advancedPort",
      actionLabelKey: "settings.webServer.guide.openAdvanced",
    };
  }
  if (/os error 10049|cannot assign requested address|addrnotavailable/i.test(raw)) {
    return {
      messageKey: null,
      target: "advancedBind",
      actionLabelKey: "settings.webServer.guide.openAdvanced",
    };
  }
  return null;
}

export function webDeviceErrorGuidance(errorOrKey: unknown): WebDeviceErrorGuidance | null {
  const raw = String(errorOrKey ?? "");
  const key: TranslationKey | null = raw.startsWith("settings.webDevice.")
    ? (raw as TranslationKey)
    : webNetworkErrorKey(errorOrKey);

  switch (key) {
    case "settings.webDevice.error.trustedNetworkRequired":
      return {
        messageKey: key,
        target: "remoteTrust",
        actionLabelKey: "settings.webDevice.guide.focusTrustedNetwork",
      };
    case "settings.webDevice.error.invalidServerUrl":
      return {
        messageKey: key,
        target: "serverUrl",
        actionLabelKey: "settings.webDevice.guide.focusServerUrl",
      };
    case "settings.webDevice.error.invalidPublicUrl":
      return {
        messageKey: key,
        target: "publicAccessUrl",
        actionLabelKey: "settings.webDevice.guide.focusPublicUrl",
      };
    default:
      return null;
  }
}
