import type { WebDeviceStatus } from "../../../shared/lib/webDevice";
import type { WebServerStatus } from "../../../shared/lib/webServer";
import { webBindScope } from "./webNetworkGuidance";

export type RemoteConnectionMode = "local" | "remote";
export type LocalAccessScope = "loopback" | "lan" | "domain";
export type NetworkInterfaceCategory = "lan" | "vpn" | "other";

export interface ClassifiedNetworkInterface {
  name: string;
  ip: string;
  category: NetworkInterfaceCategory;
  isCurrentBind: boolean;
}

export interface ClassifiedNetworkInterfaces {
  primary: ClassifiedNetworkInterface[];
  other: ClassifiedNetworkInterface[];
  all: ClassifiedNetworkInterface[];
}

export interface MissingNicBindInfo {
  missing: boolean;
  staleIp: string | null;
  suggestedIp: string | null;
  suggestedName: string | null;
}

const VPN_ADAPTER_RE = /(?:tailscale|netbird|wireguard|zerotier|easytier|headscale|\bwg\d*\b|\bwt\d*\b|\bnb\d*\b)/i;
const VIRTUAL_OR_PROXY_ADAPTER_RE = /(?:本地连接\s*\*|local area connection\s*\*|vethernet|\bwsl\b|docker|podman|vmware|vmnet|virtualbox|\bvbox|hyper-v|clash|mihomo|sing-?box|\bmeta\b|\butun\d*\b|wintun|loopback|npcap|teredo|isatap|bluetooth|蓝牙|^br-|^virbr)/i;

function parseIpv4Parts(ip: string): number[] | null {
  if (ip.includes(":")) return null;
  const parts = ip.split(".");
  if (parts.length !== 4) return null;
  const nums = parts.map((part) => Number(part));
  if (nums.some((part) => !Number.isInteger(part) || part < 0 || part > 255)) return null;
  return nums;
}

function isApipaIpv4(ip: string): boolean {
  const parts = parseIpv4Parts(ip);
  return parts !== null && parts[0] === 169 && parts[1] === 254;
}

function isMulticastOrReservedIpv4(ip: string): boolean {
  const parts = parseIpv4Parts(ip);
  return parts !== null && parts[0] >= 224;
}

function isLinkLocalOrMulticastIpv6(ip: string): boolean {
  if (!ip.includes(":")) return false;
  const normalized = ip.toLowerCase();
  return /^fe[89ab][0-9a-f]:/.test(normalized) || /^ff[0-9a-f]{2}:/.test(normalized);
}

function isUselessNetworkAddress(ip: string): boolean {
  return webBindScope(ip) !== "network"
    || isApipaIpv4(ip)
    || isMulticastOrReservedIpv4(ip)
    || isLinkLocalOrMulticastIpv6(ip);
}

function isRfc1918Ipv4(ip: string): boolean {
  const parts = parseIpv4Parts(ip);
  if (!parts) return false;
  if (parts[0] === 10) return true;
  if (parts[0] === 192 && parts[1] === 168) return true;
  return parts[0] === 172 && parts[1] >= 16 && parts[1] <= 31;
}

function isCgnatIpv4(ip: string): boolean {
  const parts = parseIpv4Parts(ip);
  return parts !== null && parts[0] === 100 && parts[1] >= 64 && parts[1] <= 127;
}

function normalizeIpKey(ip: string): string {
  const trimmed = ip.trim();
  return trimmed.includes(":") ? trimmed.toLowerCase() : trimmed;
}

export function classifyNetworkInterfaces(
  interfaces: Array<[string, string]>,
  currentBind?: string | null,
): ClassifiedNetworkInterfaces {
  const bindKey = currentBind?.trim() ? normalizeIpKey(currentBind) : null;
  const seen = new Set<string>();
  const lan: ClassifiedNetworkInterface[] = [];
  const vpn: ClassifiedNetworkInterface[] = [];
  const promotedCurrent: ClassifiedNetworkInterface[] = [];
  const other: ClassifiedNetworkInterface[] = [];

  for (const [rawName, rawIp] of interfaces) {
    const ip = rawIp.trim();
    const name = rawName.trim() || ip;
    if (!ip || webBindScope(ip) !== "network") continue;
    const key = normalizeIpKey(ip);
    if (seen.has(key)) continue;
    seen.add(key);

    const isCurrentBind = bindKey !== null && key === bindKey;
    if (isUselessNetworkAddress(ip)) {
      if (isCurrentBind) {
        promotedCurrent.push({ name, ip, category: "other", isCurrentBind: true });
      }
      continue;
    }

    if (ip.includes(":")) {
      const item: ClassifiedNetworkInterface = { name, ip, category: "other", isCurrentBind };
      if (isCurrentBind) promotedCurrent.push(item);
      else other.push(item);
      continue;
    }

    if (VPN_ADAPTER_RE.test(name) || isCgnatIpv4(ip)) {
      vpn.push({ name, ip, category: "vpn", isCurrentBind });
      continue;
    }

    if (isRfc1918Ipv4(ip) && !VIRTUAL_OR_PROXY_ADAPTER_RE.test(name)) {
      lan.push({ name, ip, category: "lan", isCurrentBind });
      continue;
    }

    const item: ClassifiedNetworkInterface = { name, ip, category: "other", isCurrentBind };
    if (isCurrentBind) promotedCurrent.push(item);
    else other.push(item);
  }

  const primary = [...lan, ...vpn, ...promotedCurrent];
  return {
    primary,
    other,
    all: [...primary, ...other],
  };
}

export function isRemoteServerUrl(serverUrl: string | null | undefined): boolean {
  const trimmed = serverUrl?.trim() ?? "";
  if (!trimmed) return false;
  try {
    const url = new URL(trimmed);
    if (!/^(http:|https:|ws:|wss:)$/i.test(url.protocol)) return false;
    const host = url.hostname.replace(/^\[|\]$/g, "").toLowerCase();
    return host !== "localhost" && webBindScope(host) !== "loopback";
  } catch {
    return false;
  }
}

// 首次打开时，仅当本机服务未运行且已保存非回环远程设备地址时自动切到远程模式。
export function detectInitialRemoteMode(
  serverStatus: Pick<WebServerStatus, "running"> | null,
  deviceStatus: Pick<WebDeviceStatus, "profile"> | null,
): RemoteConnectionMode {
  if (serverStatus?.running) return "local";
  return isRemoteServerUrl(deviceStatus?.profile?.serverUrl) ? "remote" : "local";
}

export function deriveLanBrowserOrigin(bind: string, port: number | string): string | null {
  const ip = bind.trim();
  const numericPort = Number(port);
  if (webBindScope(ip) !== "network" || !Number.isInteger(numericPort) || numericPort < 1 || numericPort > 65535) {
    return null;
  }
  const host = ip.includes(":") ? `[${ip}]` : ip;
  return `http://${host}:${numericPort}`;
}

export function deriveAccessScope(bind: string, allowedOrigin: string | null | undefined): LocalAccessScope {
  const scope = webBindScope(bind);
  const origin = allowedOrigin?.trim() ?? "";
  if (origin) {
    if (scope === "loopback" || scope === "all" || /^https:\/\//i.test(origin)) return "domain";
    try {
      const originHost = new URL(origin).hostname.replace(/^\[|\]$/g, "").toLowerCase();
      if (originHost !== bind.trim().toLowerCase()) return "domain";
    } catch {
      return "domain";
    }
  }
  if (scope === "network" || scope === "all") return "lan";
  return "loopback";
}

export function pickPreferredLanInterface(
  interfaces: Array<[string, string]>,
  preferredInterface?: string | null,
): [string, string] | null {
  const classified = classifyNetworkInterfaces(interfaces);
  if (classified.all.length === 0) return null;
  const resolveEntry = (target: ClassifiedNetworkInterface | undefined): [string, string] | null => {
    if (!target) return null;
    return interfaces.find(([, rawIp]) => rawIp.trim() === target.ip) ?? [target.name, target.ip];
  };
  if (preferredInterface) {
    const matchedIpv4 = classified.all.find((item) => item.name === preferredInterface && !item.ip.includes(":"));
    if (matchedIpv4) return resolveEntry(matchedIpv4);
    const matched = classified.all.find((item) => item.name === preferredInterface);
    if (matched) return resolveEntry(matched);
  }
  const preferred = classified.primary[0]
    ?? classified.other.find((item) => !item.ip.includes(":"))
    ?? classified.other[0];
  return resolveEntry(preferred);
}

export function detectMissingNicBind(
  status: Pick<WebServerStatus, "bind" | "interfaces" | "bindIpMissing" | "suggestedRebindIp" | "preferredInterface"> | null,
): MissingNicBindInfo {
  if (!status) return { missing: false, staleIp: null, suggestedIp: null, suggestedName: null };
  const interfaces = status.interfaces ?? [];
  const bind = status.bind.trim();
  const missing = typeof status.bindIpMissing === "boolean"
    ? status.bindIpMissing
    : webBindScope(bind) === "network" && !interfaces.some(([, ip]) => ip === bind);
  if (!missing) return { missing: false, staleIp: null, suggestedIp: null, suggestedName: null };

  const suggestedIp = status.suggestedRebindIp ?? pickPreferredLanInterface(interfaces, status.preferredInterface)?.[1] ?? null;
  const suggestedName = suggestedIp
    ? (interfaces.find(([, ip]) => ip === suggestedIp)?.[0] ?? status.preferredInterface ?? null)
    : null;
  return { missing: true, staleIp: bind, suggestedIp, suggestedName };
}
