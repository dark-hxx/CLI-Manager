import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { test } from "node:test";
import vm from "node:vm";
import { createWebDeviceStatusSource } from "../../../shared/lib/webDeviceStatus.ts";

const require = createRequire(import.meta.url);
const ts = require("typescript");

function load(relativePath, dependencies = {}) {
  const exports = {};
  const source = readFileSync(new URL(relativePath, import.meta.url), "utf8");
  const code = ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, jsx: ts.JsxEmit.ReactJSX },
  }).outputText;
  vm.runInNewContext(code, {
    exports, URL, window: dependencies.window, navigator: { clipboard: { writeText: async () => {} } },
    require: (id) => {
      if (id in dependencies) return dependencies[id];
      throw new Error(`Unexpected dependency: ${id}`);
    },
  });
  return exports;
}

const guidance = load("./webNetworkGuidance.ts");
const drafts = load("./webSettingsDraft.ts");
const remoteMode = load("./webRemoteMode.ts", { "./webNetworkGuidance": guidance });
const zh = Object.values(load("../../../shared/i18n/messages/settings.zh-CN.ts"))[0];
const en = Object.values(load("../../../shared/i18n/messages/settings.en-US.ts"))[0];

test("listener guidance covers IPv4/IPv6, all interfaces, explicit trust and HTTPS", () => {
  for (const ip of ["127.0.0.1", "127.25.4.8", "::1", "0:0:0:0:0:0:0:1"]) {
    assert.equal(guidance.webBindScope(ip), "loopback");
    assert.equal(guidance.webServerNetworkRequirement(ip, "", false), null);
  }
  for (const ip of ["192.168.1.8", "100.64.0.2", "fd00::1", "::ffff:127.0.0.1"]) {
    assert.equal(guidance.webBindScope(ip), "network");
    assert.equal(guidance.webServerNetworkRequirement(ip, "", false), "settings.webServer.error.trustedNetworkRequired");
    assert.equal(guidance.webServerNetworkRequirement(ip, "", true), null);
    assert.equal(guidance.webServerNetworkRequirement(ip, "https://cli.example.com", false), null);
  }
  for (const ip of ["0.0.0.0", "::", "0:0:0:0:0:0:0:0"]) {
    assert.equal(guidance.webBindScope(ip), "all");
    assert.equal(guidance.webServerNetworkRequirement(ip, "", true), "settings.webServer.error.originRequired");
    assert.equal(guidance.webServerNetworkRequirement(ip, "http://192.168.1.8:8787", false), "settings.webServer.error.trustedNetworkRequired");
  }
  for (const ip of ["", "999.1.1.1", "192.168.01.1", "localhost", "[::1]", "::not-ip"]) {
    assert.equal(guidance.webBindScope(ip), "invalid");
  }
});

test("device and browser plaintext URLs each require explicit trust outside loopback", () => {
  for (const url of ["ws://192.168.1.8:8787/ws/device", "http://desktop.internal", "ws://[fd00::1]:8787"]) {
    assert.equal(guidance.webDeviceNeedsNetworkTrust(url, "https://cli.example.com", false), true);
    assert.equal(guidance.webDeviceNeedsNetworkTrust(url, "", true), false);
  }
  for (const url of ["ws://localhost:8787", "http://127.10.2.3:8787", "ws://[::1]:8787", "https://cli.example.com", "wss://cli.example.com", "", "invalid"]) {
    assert.equal(guidance.webDeviceNeedsNetworkTrust(url, "", false), false);
  }
  assert.equal(guidance.webDeviceNeedsNetworkTrust("ws://127.0.0.1:8787", "http://192.168.1.8:8787", false), true);
  assert.equal(guidance.webDeviceNeedsNetworkTrust("wss://cli.example.com", "http://desktop.internal", true), false);
});

test("remote mode auto-detection, access scope derivation, and DHCP NIC detection", () => {
  assert.equal(remoteMode.isRemoteServerUrl("https://cli.example.com"), true);
  assert.equal(remoteMode.isRemoteServerUrl("wss://cli.example.com/ws/device"), true);
  assert.equal(remoteMode.isRemoteServerUrl("ws://192.168.1.8:8787/ws/device"), true);
  assert.equal(remoteMode.isRemoteServerUrl("ws://127.0.0.1:8787/ws/device"), false);
  assert.equal(remoteMode.isRemoteServerUrl("http://localhost:8787"), false);
  assert.equal(remoteMode.isRemoteServerUrl(""), false);

  assert.equal(
    remoteMode.detectInitialRemoteMode({ running: false }, { profile: { serverUrl: "https://cli.example.com" } }),
    "remote",
  );
  assert.equal(
    remoteMode.detectInitialRemoteMode({ running: true }, { profile: { serverUrl: "https://cli.example.com" } }),
    "local",
  );
  assert.equal(
    remoteMode.detectInitialRemoteMode({ running: false }, { profile: { serverUrl: "ws://127.0.0.1:8787/ws/device" } }),
    "local",
  );

  assert.equal(remoteMode.deriveAccessScope("127.0.0.1", ""), "loopback");
  assert.equal(remoteMode.deriveAccessScope("192.168.1.8", ""), "lan");
  assert.equal(remoteMode.deriveAccessScope("192.168.1.8", "http://192.168.1.8:8787"), "lan");
  assert.equal(remoteMode.deriveAccessScope("127.0.0.1", "https://cli.example.com"), "domain");
  assert.equal(remoteMode.deriveAccessScope("192.168.1.8", "https://cli.example.com"), "domain");

  const picked = remoteMode.pickPreferredLanInterface([
    ["Loopback", "127.0.0.1"],
    ["APIPA", "169.254.10.2"],
    ["Wi-Fi", "192.168.1.25"],
    ["Tailscale", "100.64.0.8"],
  ], "Tailscale");
  assert.deepEqual(picked, ["Tailscale", "100.64.0.8"]);

  const dhcp = remoteMode.detectMissingNicBind({
    bind: "192.168.1.8",
    interfaces: [["Wi-Fi", "192.168.1.42"]],
    preferredInterface: "Wi-Fi",
    bindIpMissing: true,
    suggestedRebindIp: "192.168.1.42",
  });
  assert.deepEqual({ ...dhcp }, {
    missing: true,
    staleIp: "192.168.1.8",
    suggestedIp: "192.168.1.42",
    suggestedName: "Wi-Fi",
  });
});

test("initial status, dirty tracking, reset and delayed save cannot overwrite newer edits", () => {
  const { createWebSettingsDraft, webSettingsDraftReducer: reduce } = drafts;
  let state = createWebSettingsDraft({ bind: "127.0.0.1", trustedNetwork: false });
  assert.equal(state.dirty, false);
  state = reduce(state, { type: "edit", patch: { bind: "192.168.1.8" } });
  assert.equal(state.dirty, true);
  state = reduce(state, { type: "status", patch: { bind: "127.0.0.1" } });
  assert.equal(state.values.bind, "192.168.1.8");
  const revision = state.revision;
  state = reduce(state, { type: "edit", patch: { bind: "192.168.1.9" } });
  state = reduce(state, { type: "saved", revision, patch: { bind: "192.168.1.8", trustedNetwork: true } });
  assert.equal(state.values.bind, "192.168.1.9");
  assert.equal(state.values.trustedNetwork, false);
  assert.equal(state.dirty, true);
  state = reduce(state, { type: "saved", revision: state.revision, patch: { trustedNetwork: true } });
  assert.equal(state.dirty, false);
  state = reduce(state, { type: "status", patch: { bind: "127.0.0.1", trustedNetwork: false } });
  assert.equal(state.values.bind, "192.168.1.9");
  assert.equal(state.values.trustedNetwork, true);
  state = reduce(state, { type: "edit", patch: { bind: "10.0.0.5" } });
  assert.equal(state.dirty, true);
  state = reduce(state, { type: "reset" });
  assert.equal(state.values.bind, "192.168.1.9");
  assert.equal(state.dirty, false);
});

test("both locales translate existing and new backend errors, remove stale copy, and keep key parity", () => {
  for (const message of [
    "admin_password_required",
    "Web server bind address must be a valid IP address",
    "Web server bind address is not assigned to a local network interface",
    "Web server port must be between 1 and 65535",
    "Enable trusted network HTTP explicitly, or configure an HTTPS browser origin",
    "Allowed Origin is required when listening on all network interfaces",
    "Allowed Origin must be a valid HTTP or HTTPS origin",
    "Allowed Origin must contain only an HTTP or HTTPS scheme, host, and optional port",
    "remote web device server must use TLS",
    "public access URL requires HTTPS or explicit trusted network mode",
    "invalid web device server URL",
    "invalid public access URL",
  ]) {
    const key = guidance.webNetworkErrorKey(message);
    assert.ok(zh[key], key);
    assert.ok(en[key], key);
    assert.notEqual(zh[key], en[key]);
  }
  assert.equal(guidance.webNetworkErrorKey("connection refused"), null);

  // Stale "高级网络设置" / "Advanced network settings" copy must not remain anywhere in either locale.
  for (const [key, value] of Object.entries(zh)) {
    assert.equal(value.includes("高级网络设置"), false, `stale zh copy in ${key}: ${value}`);
  }
  for (const [key, value] of Object.entries(en)) {
    assert.equal(value.includes("Advanced network settings"), false, `stale en copy in ${key}: ${value}`);
  }
  assert.ok(zh["settings.webServer.error.trustedNetworkRequired"].includes("我确认当前局域网 / 虚拟组网受信任，允许 HTTP 访问"));
  assert.ok(zh["settings.webServer.error.trustedNetworkRequired"].includes("自定义域名 / HTTPS"));
  assert.ok(en["settings.webServer.error.trustedNetworkRequired"].includes("Custom domain / HTTPS"));
  assert.ok(zh["settings.webDevice.error.trustedNetworkRequired"].includes("高级连接设置"));
  assert.ok(zh["settings.webDevice.error.trustedNetworkRequired"].includes("允许受信任内网 HTTP / WS 连接"));
  assert.ok(en["settings.webDevice.error.trustedNetworkRequired"].includes("Advanced connection settings"));
  assert.ok(en["settings.webDevice.error.trustedNetworkRequired"].includes("Allow trusted network HTTP / WS connections"));

  const prefixes = ["settings.webServer.", "settings.webDevice.", "settings.webMobile.", "settings.remoteConnections."];
  const zhKeys = Object.keys(zh).filter((key) => prefixes.some((prefix) => key.startsWith(prefix))).sort();
  const enKeys = Object.keys(en).filter((key) => prefixes.some((prefix) => key.startsWith(prefix))).sort();
  assert.deepEqual(zhKeys, enKeys);
});

test("error-to-target guidance maps local and remote errors to concrete UI controls", () => {
  assert.deepEqual({ ...guidance.webServerErrorGuidance("settings.webServer.error.trustedNetworkRequired") }, {
    messageKey: "settings.webServer.error.trustedNetworkRequired",
    target: "lanTrust",
    actionLabelKey: "settings.webServer.guide.checkLanTrust",
    secondaryAction: "switchToDomain",
    secondaryLabelKey: "settings.webServer.guide.switchToDomain",
  });
  assert.equal(
    guidance.webServerErrorGuidance("Enable trusted network HTTP explicitly, or configure an HTTPS browser origin").target,
    "lanTrust",
  );
  assert.equal(
    guidance.webServerErrorGuidance("Allowed Origin is required when listening on all network interfaces").target,
    "domainOrigin",
  );
  assert.equal(
    guidance.webServerErrorGuidance("Allowed Origin must be a valid HTTP or HTTPS origin").target,
    "domainOrigin",
  );
  assert.equal(guidance.webServerErrorGuidance("admin_password_required").target, "adminPassword");
  assert.equal(
    guidance.webServerErrorGuidance("Web server admin username must contain 1 to 128 bytes").target,
    "adminUsername",
  );
  assert.equal(
    guidance.webServerErrorGuidance("Web server bind address must be a valid IP address").target,
    "advancedBind",
  );
  assert.equal(
    guidance.webServerErrorGuidance("Web server port must be between 1 and 65535").target,
    "advancedPort",
  );
  assert.deepEqual({ ...guidance.webServerErrorGuidance("bind failed: address already in use (os error 10048)") }, {
    messageKey: null,
    target: "advancedPort",
    actionLabelKey: "settings.webServer.guide.openAdvanced",
  });
  assert.equal(guidance.webServerErrorGuidance("web_server_still_stopping").target, null);
  assert.equal(guidance.webServerErrorGuidance("connection refused"), null);

  assert.deepEqual({ ...guidance.webDeviceErrorGuidance("remote web device server must use TLS") }, {
    messageKey: "settings.webDevice.error.trustedNetworkRequired",
    target: "remoteTrust",
    actionLabelKey: "settings.webDevice.guide.focusTrustedNetwork",
  });
  assert.equal(guidance.webDeviceErrorGuidance("invalid web device server URL").target, "serverUrl");
  assert.equal(guidance.webDeviceErrorGuidance("invalid public access URL").target, "publicAccessUrl");
  assert.equal(guidance.webDeviceErrorGuidance("connection refused"), null);
});

const listenerStatus = {
  configured: true, running: false, stopping: false, autoStart: false, bind: "127.0.0.1", port: 8787,
  url: "http://127.0.0.1:8787", localDeviceUrl: "ws://127.0.0.1:8787/ws/device",
  allowedOrigin: null, trustedNetwork: false, networkExposed: false, lastError: null,
  adminUsername: "admin", preferredInterface: null, bindIpMissing: false, suggestedRebindIp: null,
  interfaces: [["LAN", "192.168.1.8"]],
};
const deviceStatus = {
  configured: true, running: false, connected: false, paired: false,
  profile: {
    serverUrl: "ws://127.0.0.1:8787/ws/device", trustedNetwork: false, publicAccessUrl: "",
    clientId: "client-1", machineId: "machine-1", clientKind: "release",
    name: "Desktop", autoStart: true, uploadWallpaper: true, capabilities: [],
  },
  pairingCode: null, pairingExpiresAt: null, pendingOperations: 0, lastError: null,
};

// 执行真实组件的回调/副作用，替换宿主 IPC 和渲染器；不启动桌面应用或改变本机配置。
function componentHarness(kind, initialServerStatus = listenerStatus) {
  const hooks = [];
  const effects = [];
  let cursor = 0;
  let tree;
  let listener;
  let poll;
  let language = zh;
  const toasts = [];
  const requests = [];
  let statusReads = 0;
  let currentServerStatus = initialServerStatus;
  let currentDeviceStatus = deviceStatus;
  const statusSource = createWebDeviceStatusSource();
  const failure = kind === "server"
    ? "Enable trusted network HTTP explicitly, or configure an HTTPS browser origin"
    : "remote web device server must use TLS";
  let saveAction = async () => { throw failure; };
  let enableAction = async () => { throw failure; };
  const same = (a, b) => a && b && a.length === b.length && a.every((value, i) => Object.is(value, b[i]));
  const react = {
    useState(initial) {
      const index = cursor++;
      hooks[index] ??= {
        value: typeof initial === "function" ? initial() : initial,
        set: (next) => { hooks[index].value = typeof next === "function" ? next(hooks[index].value) : next; },
      };
      return [hooks[index].value, hooks[index].set];
    },
    useRef(initial) {
      const index = cursor++;
      hooks[index] ??= { value: { current: initial } };
      return hooks[index].value;
    },
    useReducer(reducer, initial) {
      const [value, set] = react.useState(initial);
      return [value, (action) => set((previous) => reducer(previous, action))];
    },
    useCallback(callback, deps) {
      const index = cursor++;
      if (!same(hooks[index]?.deps, deps)) hooks[index] = { value: callback, deps };
      return hooks[index].value;
    },
    useEffect(callback, deps) {
      const index = cursor++;
      if (!same(hooks[index]?.deps, deps)) {
        hooks[index]?.cleanup?.();
        hooks[index] = { deps };
        effects.push(() => { hooks[index].cleanup = callback(); });
      }
    },
  };
  const serverApi = {
    getStatus: async () => { statusReads++; return currentServerStatus; },
    saveConfig: async (request) => { requests.push(request); return saveAction(request); },
    enableLocal: async (request) => { requests.push(request); return enableAction(request); },
    disableLocal: async () => ({
      server: { ...currentServerStatus, running: false },
      device: { ...currentDeviceStatus, running: false, connected: false },
    }),
    start: async () => ({ ...currentServerStatus, running: true }),
    stop: async () => ({ ...currentServerStatus, running: false }),
  };
  const deviceApi = {
    getStatus: () => statusSource.refresh(async () => { statusReads++; return currentDeviceStatus; }),
    saveProfile: (request) => statusSource.request(async () => { requests.push(request); return saveAction(request); }),
    start: () => statusSource.request(async () => ({ ...currentDeviceStatus, running: true })),
    stop: () => statusSource.request(async () => ({ ...currentDeviceStatus, running: false })),
    restart: () => statusSource.request(async () => ({ ...currentDeviceStatus, running: true })),
    clearPairing: () => statusSource.request(async () => ({ ...currentDeviceStatus, paired: false })),
  };
  const jsx = (type, props) => ({ type, props });
  const components = new Proxy({}, { get: (_, name) => name });
  const translate = (key, params) => {
    let text = language[key] ?? key;
    if (params) {
      for (const [k, v] of Object.entries(params)) text = text.replace(`{${k}}`, String(v));
    }
    return text;
  };
  const sharedDeps = {
    react,
    "react/jsx-runtime": { jsx, jsxs: jsx, Fragment: "Fragment" },
    "@mantine/core": components,
    "lucide-react": components,
    "@tauri-apps/api/event": { listen: async (_, handler) => { listener = handler; return () => {}; } },
    "@tauri-apps/plugin-opener": { openUrl: async () => {} },
    sonner: { toast: { error: (...args) => toasts.push(args), success: (...args) => toasts.push(args) } },
    "../../../shared/i18n/index": { useI18n: () => ({ t: translate }) },
    "../../../shared/lib/webServer": { webServerApi: serverApi },
    "../../../shared/lib/webDevice": { webDeviceApi: deviceApi },
    "../../../shared/lib/webDeviceStatus": { webDeviceStatusSource: statusSource },
    "../../../shared/preferences/settingsStore": { useSettingsStore: () => 96 },
    "../../../shared/lib/webTerminalFrames": {},
    "./SettingsIcons": components,
    "./SettingsPrimitives": components,
    "./WebMobileAccess": { WebMobileAccess: "WebMobileAccess" },
    "../lib/webPairingLifecycle": { pairingRefreshDelay: () => null },
    "../lib/webSettingsDraft": drafts,
    "../lib/webNetworkGuidance": guidance,
    "../lib/webRemoteMode": remoteMode,
    window: { setInterval: (handler) => { poll = handler; return 1; }, clearInterval() {} },
  };
  const accessScope = load("../components/WebLocalAccessScope.tsx", sharedDeps).WebLocalAccessScope;
  const readyBar = load("../components/WebLocalReadyBar.tsx", sharedDeps).WebLocalReadyBar;
  const dependencies = {
    ...sharedDeps,
    "./WebLocalAccessScope": { WebLocalAccessScope: accessScope },
    "./WebLocalReadyBar": { WebLocalReadyBar: readyBar },
  };
  const name = kind === "server" ? "WebServerSettingsSection" : "WebDeviceSettingsSection";
  const component = load(`../components/${name}.tsx`, dependencies)[name];
  const expand = (node) => {
    if (!node || typeof node !== "object") return [];
    if (typeof node.type === "function") return expand(node.type(node.props ?? {}));
    return [node, ...[node.props?.children, node.props?.actions].flat(Infinity).flatMap(expand)];
  };
  const render = () => {
    cursor = 0;
    tree = component({});
    effects.splice(0).forEach((effect) => effect());
  };
  const findAll = (type, key) => expand(tree).filter(
    (node) => node.type === type && (!key || node.props?.label === translate(key) || node.props?.children === translate(key)),
  );
  const find = (type, key) => {
    const match = findAll(type, key)[0];
    assert.ok(match, `${type} ${key ?? ""}`);
    return match.props;
  };
  const flush = async () => {
    for (let i = 0; i < 4; i++) { await new Promise(setImmediate); render(); }
  };
  render();
  return {
    find, findAll, flush, toasts, requests,
    statusReads: () => statusReads,
    change(type, key, value) {
      const props = find(type, key);
      props.onChange(type === "Select" || type === "SegmentedControl" ? value : { currentTarget: { value, checked: value } });
      render();
    },
    click(key) { find("Button", key).onClick(); },
    status(next) { currentServerStatus = next; listener({ payload: next }); render(); },
    event(payload) { listener({ payload }); render(); },
    poll: async (next) => {
      if (kind === "device") {
        if (next) currentDeviceStatus = next;
        await deviceApi.getStatus();
      } else {
        if (next) currentServerStatus = next;
        await poll?.();
      }
      render();
    },
    unmount() { for (const hook of hooks) hook?.cleanup?.(); },
    language(next) { language = next; render(); },
    saveWith(action) { saveAction = action; },
    enableWith(action) { enableAction = action; },
  };
}

test("Option B: unconfigured local mode shows first-time password prompt and rejects empty start", async () => {
  const h = componentHarness("server", { ...listenerStatus, configured: false });
  await h.flush();
  const pwd = h.find("PasswordInput", "settings.webServer.adminPassword");
  assert.equal(pwd.placeholder, zh["settings.webServer.passwordFirstTimePlaceholder"]);
  h.click("settings.webServer.enable");
  await h.flush();
  assert.equal(h.requests.length, 0);
  assert.equal(h.toasts.at(-1)[1].description, zh["settings.webServer.errorPasswordRequired"]);
  h.unmount();
});

test("Local mode: switching to LAN requires explicit trust, then one-click enables and shows ReadyBar", async () => {
  const h = componentHarness("server");
  await h.flush();
  // Configured credentials start collapsed behind disclosure trigger.
  assert.equal(h.findAll("Collapse").every((node) => node.props.expanded === false), true);
  h.change("SegmentedControl", undefined, "lan");
  await h.flush();
  // Switching to LAN picks NIC without silently granting HTTP trust.
  assert.equal(h.find("Checkbox", "settings.webServer.scope.lanTrustLabel").checked, false);
  assert.equal(h.find("Text", "settings.webServer.error.trustedNetworkRequired").role, "status");
  h.change("Checkbox", "settings.webServer.scope.lanTrustLabel", true);
  h.enableWith(async (req) => ({
    server: {
      ...listenerStatus, running: true, bind: req.bind, port: req.port,
      preferredInterface: req.preferredInterface, trustedNetwork: req.trustedNetwork,
      networkExposed: true, url: `http://${req.bind}:${req.port}`,
    },
    device: { ...deviceStatus, running: true, connected: true, paired: true },
  }));
  h.click("settings.webServer.enable");
  await h.flush();
  assert.equal(h.requests.at(-1).bind, "192.168.1.8");
  assert.equal(h.requests.at(-1).preferredInterface, "LAN");
  assert.equal(h.requests.at(-1).trustedNetwork, true);
  assert.ok(h.find("Button", "settings.webServer.ready.openBrowser"));
  assert.ok(h.find("Button", "settings.webServer.stop"));
  h.unmount();
});

test("Local mode: credential error opens credentials section without opening unrelated advanced settings", async () => {
  const h = componentHarness("server");
  await h.flush();
  h.enableWith(async () => { throw "Web server admin password cannot exceed 1024 bytes"; });
  for (const language of [zh, en]) {
    h.language(language);
    h.click("settings.webServer.enable");
    await h.flush();
    assert.equal(h.toasts.at(-1)[1].description, language["settings.webServer.error.adminPassword"]);
    const collapses = h.findAll("Collapse");
    assert.equal(collapses[0].props.expanded, true, "credentials disclosure opens");
    assert.equal(collapses[1].props.expanded, false, "advanced settings stays closed");
  }
  h.unmount();
});

test("Local mode: DHCP missing NIC banner triggers one-click rebind when running", async () => {
  const h = componentHarness("server", {
    ...listenerStatus,
    running: true,
    bind: "192.168.1.8",
    trustedNetwork: true,
    networkExposed: true,
    preferredInterface: "Wi-Fi",
    bindIpMissing: true,
    suggestedRebindIp: "192.168.1.42",
    interfaces: [["Wi-Fi", "192.168.1.42"]],
  });
  await h.flush();
  h.enableWith(async (req) => ({
    server: { ...listenerStatus, running: true, bind: req.bind, bindIpMissing: false, interfaces: [["Wi-Fi", "192.168.1.42"]] },
    device: { ...deviceStatus, running: true, connected: true, paired: true },
  }));
  const rebindBtn = h.findAll("Button").find((node) => String(node.props?.children ?? "").includes("192.168.1.42"));
  assert.ok(rebindBtn, "DHCP rebind button rendered");
  rebindBtn.props.onClick();
  await h.flush();
  assert.equal(h.requests.at(-1).bind, "192.168.1.42");
  assert.equal(h.requests.at(-1).preferredInterface, "Wi-Fi");
  h.unmount();
});

test("device background snapshots update badges without saving or overwriting drafts", async () => {
  const h = componentHarness("device");
  await h.flush();
  h.change("TextInput", "settings.webDevice.serverUrl", "https://unsaved.example.com");
  for (const [running, connected, paired] of [
    [true, true, false], [true, true, true], [true, false, true], [false, false, false],
  ]) {
    await h.poll({ ...deviceStatus, running, connected, paired });
    await h.flush();
    assert.equal(h.find("TextInput", "settings.webDevice.serverUrl").value, "https://unsaved.example.com");
  }
  assert.equal(h.requests.length, 0, "observing daemon state never saves configuration");
  h.unmount();
});

test("unmounted device settings ignore native callbacks before async unlisten settles", async () => {
  const h = componentHarness("device");
  await h.flush();
  const reads = h.statusReads();
  h.unmount();
  h.event({ ...deviceStatus, running: true, connected: true, paired: true });
  await h.flush();
  assert.equal(h.statusReads(), reads);
  assert.equal(h.find("Badge").children, zh["settings.webDevice.state.stopped"]);
});

test("device badge and buttons follow daemon snapshots without Tauri status events in both languages", async () => {
  const h = componentHarness("device");
  await h.flush();
  const prefix = "settings.webDevice";
  for (const language of [zh, en]) {
    h.language(language);
    for (const [running, connected, paired, state] of [
      [false, false, false, "stopped"], [true, false, false, "connecting"],
      [true, true, false, "waitingPairing"], [true, true, true, "online"],
      [true, false, false, "connecting"], [true, true, true, "online"],
    ]) {
      await h.poll({ ...deviceStatus, running, connected, paired });
      await h.flush();
      assert.equal(h.find("Badge").children, language[`${prefix}.state.${state}`]);
      if (running) {
        assert.equal(h.find("Button", `${prefix}.stop`).disabled, false);
      } else {
        assert.equal(h.find("Button", `${prefix}.start`).disabled, false);
      }
      assert.equal(h.find("Badge").color, connected && paired ? "green" : running ? "yellow" : "gray");
    }
  }
  h.unmount();
});

test("device native events refresh authority instead of applying another transport's payload", async () => {
  const h = componentHarness("device");
  await h.flush();
  await h.poll({ ...deviceStatus, running: true, connected: true, paired: true });
  h.event(deviceStatus);
  await h.flush();
  assert.equal(h.find("Badge").children, zh["settings.webDevice.state.online"]);
  h.unmount();
});

test("late save response updates only its submitted draft and cannot regress newer connection state", async () => {
  const h = componentHarness("device");
  await h.flush();
  let complete;
  h.saveWith(() => new Promise((resolve) => { complete = resolve; }));
  h.click("common.save");
  await h.poll({ ...deviceStatus, running: true, connected: true, paired: true });
  complete(deviceStatus);
  await h.flush();
  assert.equal(h.find("Badge").children, zh["settings.webDevice.state.online"]);
  h.unmount();
});

test("remote device component guides plaintext setup and preserves input after failure, events and language changes", async () => {
  const h = componentHarness("device");
  await h.flush();
  const prefix = "settings.webDevice";
  const field = `${prefix}.serverUrl`;
  const value = "ws://192.168.1.8:8787/ws/device";
  h.change("TextInput", field, value);
  await h.flush();
  assert.equal(h.find("Collapse").expanded, true);
  assert.equal(h.find("Switch", `${prefix}.trustedNetwork`).checked, false);
  h.click("common.save");
  await h.flush();
  assert.equal(h.find("TextInput", field).value, value);
  assert.equal(h.toasts.at(-1)[1].description, zh[`${prefix}.error.trustedNetworkRequired`]);
  await h.poll();
  h.language(en);
  await h.flush();
  assert.equal(h.find("TextInput", field).value, value);
  assert.equal(h.find("Text", `${prefix}.error.trustedNetworkRequired`).role, "status");
  h.change("Switch", `${prefix}.trustedNetwork`, true);
  h.saveWith(async (request) => ({ ...deviceStatus, profile: { ...deviceStatus.profile, ...request } }));
  h.click("common.save");
  await h.flush();
  assert.equal(h.requests.at(-1).trustedNetwork, true);
  assert.equal(h.find("TextInput", field).value, value);
  h.unmount();
});

test("remote device component protects edits made while save is in flight", async () => {
  const h = componentHarness("device");
  await h.flush();
  const field = "settings.webDevice.serverUrl";
  let complete;
  h.saveWith(() => new Promise((resolve) => { complete = resolve; }));
  h.click("common.save");
  h.change("TextInput", field, "https://new.example.com");
  const edited = h.find("TextInput", field).value;
  complete(deviceStatus);
  await h.flush();
  assert.equal(h.find("TextInput", field).value, edited);
  h.unmount();
});

test("Local mode: missing LAN consent highlights checkbox without auto-checking, avoids duplicate banner, and supports jumping to HTTPS domain", async () => {
  const h = componentHarness("server", {
    ...listenerStatus,
    lastError: "Enable trusted network HTTP explicitly, or configure an HTTPS browser origin",
  });
  await h.flush();
  h.change("SegmentedControl", undefined, "lan");
  await h.flush();
  // Deduplicates status.lastError against the inline LAN consent callout.
  assert.equal(h.findAll("Text", "settings.webServer.error.trustedNetworkRequired").length, 1);

  // Clicking Enable without checking LAN trust blocks client-side and highlights consent box.
  h.click("settings.webServer.enable");
  await h.flush();
  assert.equal(h.requests.length, 0);
  assert.equal(h.find("Checkbox", "settings.webServer.scope.lanTrustLabel").checked, false);
  const highlightedBefore = h.findAll("div").filter((node) => node.props?.["data-attention"] === "true");
  assert.equal(highlightedBefore.length, 1);
  assert.ok(highlightedBefore[0].props.className.includes("settings-consent-box"));
  assert.equal(h.findAll("Text", "settings.webServer.error.trustedNetworkRequired").length, 1);

  // Clicking "Use Custom domain / HTTPS" switches scope and highlights domain input.
  h.click("settings.webServer.guide.switchToDomain");
  await h.flush();
  assert.equal(h.find("SegmentedControl").value, "domain");
  assert.ok(h.find("TextInput", "settings.webServer.allowedOrigin"));
  const highlightedDomain = h.findAll("div").filter((node) => node.props?.["data-attention"] === "true");
  assert.equal(highlightedDomain.length, 1);
  h.unmount();
});

test("Local mode: bind/port backend error expands advanced settings only and provides jump button", async () => {
  const h = componentHarness("server");
  await h.flush();
  h.enableWith(async () => { throw "Web server bind address is not assigned to a local network interface"; });
  h.click("settings.webServer.enable");
  await h.flush();
  const collapses = h.findAll("Collapse");
  assert.equal(collapses[0].props.expanded, false, "credentials disclosure stays closed");
  assert.equal(collapses[1].props.expanded, true, "advanced settings expands");
  assert.ok(h.find("Button", "settings.webServer.guide.openAdvanced"));
  assert.equal(h.findAll("div").filter((node) => node.props?.["data-attention"] === "true").length, 1);
  h.unmount();
});

test("Remote mode: guided jump buttons highlight trust switch and invalid URL inputs without duplicate callout", async () => {
  const h = componentHarness("device");
  await h.flush();
  h.change("TextInput", "settings.webDevice.serverUrl", "ws://192.168.1.8:8787/ws/device");
  await h.flush();
  assert.ok(h.find("Button", "settings.webDevice.guide.focusTrustedNetwork"));
  h.click("common.save");
  await h.flush();
  assert.equal(h.findAll("Text", "settings.webDevice.error.trustedNetworkRequired").length, 1);
  assert.equal(h.findAll("div").filter((node) => node.props?.["data-attention"] === "true").length, 1);

  // Invalid HTTPS serverUrl failure highlights serverUrl input and renders jump button.
  h.change("TextInput", "settings.webDevice.serverUrl", "https://bad.example.com?token=1");
  h.saveWith(async () => { throw "web device URL must not contain credentials, query, or fragment"; });
  h.click("common.save");
  await h.flush();
  assert.ok(h.find("Button", "settings.webDevice.guide.focusServerUrl"));
  assert.equal(h.findAll("div").filter((node) => node.props?.["data-attention"] === "true").length, 1);
  h.unmount();
});

test("classifyNetworkInterfaces filters junk, prioritizes LAN/VPN, hides virtual/IPv6 under other, and preserves currentBind", () => {
  const sample = [
    ["Loopback Pseudo-Interface 1", "127.0.0.1"],
    ["Loopback Pseudo-Interface 1", "::1"],
    ["Unspecified", "0.0.0.0"],
    ["Unspecified", "::"],
    ["本地连接* 1", "192.168.137.1"],
    ["本地连接* 2", "169.254.12.34"],
    ["WLAN", "fe80::1a2b:3c4d:5e6f"],
    ["Mihomo", "2.0.0.1"],
    ["Clash", "198.18.0.1"],
    ["vEthernet (WSL)", "172.28.144.1"],
    ["VMware Network Adapter VMnet8", "192.168.152.1"],
    ["Tailscale", "100.101.2.3"],
    ["NetBird", "100.64.0.8"],
    ["WireGuard", "10.8.0.2"],
    ["WLAN", "192.168.1.25"],
    ["WLAN", "192.168.1.25"],
    ["以太网", "10.0.0.12"],
    ["以太网", "240e:3b1::1"],
    ["Tailscale", "fd7a:115c:a1e0::1"],
    ["Multicast", "224.0.0.251"],
    ["Multicast6", "ff02::1"],
  ];

  const defaultResult = remoteMode.classifyNetworkInterfaces(sample, "192.168.1.25");
  assert.deepEqual(
    Array.from(defaultResult.primary, (item) => [item.category, item.name, item.ip, item.isCurrentBind]),
    [
      ["lan", "WLAN", "192.168.1.25", true],
      ["lan", "以太网", "10.0.0.12", false],
      ["vpn", "Tailscale", "100.101.2.3", false],
      ["vpn", "NetBird", "100.64.0.8", false],
      ["vpn", "WireGuard", "10.8.0.2", false],
    ],
  );
  assert.deepEqual(
    Array.from(defaultResult.other, (item) => [item.category, item.name, item.ip]),
    [
      ["other", "本地连接* 1", "192.168.137.1"],
      ["other", "Mihomo", "2.0.0.1"],
      ["other", "Clash", "198.18.0.1"],
      ["other", "vEthernet (WSL)", "172.28.144.1"],
      ["other", "VMware Network Adapter VMnet8", "192.168.152.1"],
      ["other", "以太网", "240e:3b1::1"],
      ["other", "Tailscale", "fd7a:115c:a1e0::1"],
    ],
  );
  // Filtered junk addresses never appear in default primary or other.
  for (const dropped of ["127.0.0.1", "::1", "0.0.0.0", "::", "169.254.12.34", "fe80::1a2b:3c4d:5e6f", "224.0.0.251", "ff02::1"]) {
    assert.equal(defaultResult.all.some((item) => item.ip === dropped), false, `should filter ${dropped}`);
  }

  // Preserves currentBind even if it belongs to `other` or a normally-filtered address.
  const preservedOther = remoteMode.classifyNetworkInterfaces(sample, "2.0.0.1");
  assert.equal(preservedOther.primary.some((item) => item.ip === "2.0.0.1" && item.isCurrentBind), true);
  assert.equal(preservedOther.other.some((item) => item.ip === "2.0.0.1"), false);

  const preservedFiltered = remoteMode.classifyNetworkInterfaces(sample, "fe80::1a2b:3c4d:5e6f");
  assert.equal(preservedFiltered.primary.some((item) => item.ip === "fe80::1a2b:3c4d:5e6f" && item.isCurrentBind), true);

  // Never promotes loopback or 0.0.0.0 as a LAN NIC card.
  const loopbackBind = remoteMode.classifyNetworkInterfaces(sample, "127.0.0.1");
  assert.equal(loopbackBind.all.some((item) => item.ip === "127.0.0.1"), false);

  // pickPreferredLanInterface picks physical LAN over virtual/proxy adapters.
  assert.deepEqual(remoteMode.pickPreferredLanInterface(sample), ["WLAN", "192.168.1.25"]);
});

test("Local NIC cards render primary adapters cleanly, toggle other adapters on demand, and align form grid inputs", async () => {
  const h = componentHarness("server", {
    ...listenerStatus,
    interfaces: [
      ["本地连接* 1", "192.168.137.1"],
      ["本地连接* 2", "169.254.12.34"],
      ["WLAN", "fe80::1a2b:3c4d:5e6f"],
      ["Mihomo", "2.0.0.1"],
      ["WLAN", "192.168.1.25"],
      ["Tailscale", "100.64.0.8"],
    ],
  });
  await h.flush();
  h.change("SegmentedControl", undefined, "lan");
  await h.flush();

  const nicCardsBefore = h.findAll("button").filter((node) => node.props?.className === "settings-nic-card");
  assert.equal(nicCardsBefore.length, 2, "only LAN and VPN cards visible by default");
  assert.equal(nicCardsBefore[0].props["data-selected"], "true");

  // Click Tailscale VPN card to switch bind IP.
  nicCardsBefore[1].props.onClick();
  await h.flush();
  const nicCardsAfterSelect = h.findAll("button").filter((node) => node.props?.className === "settings-nic-card");
  assert.equal(nicCardsAfterSelect[1].props["data-selected"], "true");

  // Expand "Show other virtual adapters / IPv6 (2)" toggle.
  const toggleBtn = h.findAll("button").find((node) => node.props?.className === "settings-nic-toggle");
  assert.ok(toggleBtn, "other adapters toggle rendered");
  assert.equal(toggleBtn.props["aria-expanded"], false);
  toggleBtn.props.onClick();
  await h.flush();
  const nicCardsExpanded = h.findAll("button").filter((node) => node.props?.className === "settings-nic-card");
  assert.equal(nicCardsExpanded.length, 4, "2 primary + 2 other virtual/proxy adapters visible when expanded");

  // Advanced settings inputs all use ["label", "input", "description", "error"] order for row alignment.
  const expectedOrder = ["label", "input", "description", "error"];
  assert.deepEqual([...h.find("NumberInput", "settings.webServer.port").inputWrapperOrder], expectedOrder);
  assert.deepEqual([...h.find("TextInput", "settings.webServer.bind").inputWrapperOrder], expectedOrder);
  assert.deepEqual([...h.find("TextInput", "settings.webDevice.deviceName").inputWrapperOrder], expectedOrder);
  assert.deepEqual([...h.find("Select", "settings.webDevice.outputBatch").inputWrapperOrder], expectedOrder);
  h.unmount();

  // Remote mode form grid inputs also align with the same wrapper order.
  const remoteH = componentHarness("device");
  await remoteH.flush();
  assert.deepEqual([...remoteH.find("TextInput", "settings.webDevice.serverUrl").inputWrapperOrder], expectedOrder);
  assert.deepEqual([...remoteH.find("TextInput", "settings.webDevice.publicAccessUrl").inputWrapperOrder], expectedOrder);
  assert.deepEqual([...remoteH.find("TextInput", "settings.webDevice.deviceName").inputWrapperOrder], expectedOrder);
  remoteH.unmount();
});
