import assert from "node:assert/strict";
import { createTranscriptSignals } from "./transcriptSignals.ts";
import { test } from "node:test";
import { deferred, hookHarness, loadModule } from "../tests/reactHarness.mjs";

const device = (id, supported = false) => ({ id, status: "online", capabilities: supported ? ["terminal.transcript"] : [] });
class ApiError extends Error {
  constructor(status) { super(`HTTP ${status}`); this.status = status; }
}

async function workspaceFixture(deviceScope, extra = {}) {
  const h = hookHarness(), requests = [], sockets = [], cleared = [], sent = [], urls = [];
  const storage = new Map();
  const { useWorkspace } = loadModule("useWorkspace.ts", {
    "./transcriptSignals": { createTranscriptSignals },
    react: h.react,
    "./operations": { createOperationRunner: () => ({ cancel() {}, publish() {}, run: extra.run ?? (async () => null) }) },
    "./protocol": {
      ApiError,
      api: {
        auth: async () => ({ authenticated: true, user: { id: "u" }, deviceScope }),
        devices: () => { const request = deferred(); requests.push(request); return request.promise; },
        workspace: extra.workspace ?? (async () => ({ workspace: null })),
        logout: async () => {},
      },
      createTerminalStream: () => ({ clear(id) { cleared.push(id ?? "*"); }, start() {}, renderedSequence: () => 0 }),
      connectBrowserSocket: (options) => {
        const socket = {
          ...options,
          closed: false,
          close() { this.closed = true; },
          sendTerminal: (dev, payload) => { sent.push({ deviceId: dev, payload }); return true; },
        };
        sockets.push(socket); return socket;
      },
    },
  }, {
    location: { hash: "", search: "", href: "https://test.invalid/tap/" },
    history: { replaceState(_s, _t, url) { urls.push(url); } },
    localStorage: {
      getItem: (k) => storage.get(k) ?? null,
      setItem: (k, v) => storage.set(k, v),
      removeItem: (k) => storage.delete(k),
    },
    window: { addEventListener() {}, removeEventListener() {} },
    setTimeout: () => 1, clearTimeout() {}, URLSearchParams,
  });
  h.mount(useWorkspace); await h.settle();
  assert.equal(requests.length, 1);
  requests[0].resolve({ devices: [device("a"), device("b")] }); await h.settle();
  assert.equal(sockets.length, 1);
  const ready = (sequence = 5) => sockets.at(-1).onMessage({ type: "ready", latestSequence: sequence });
  const update = (value, sequence = 6) => sockets.at(-1).onMessage({ type: "event", sequence,
    payload: { type: "device.updated", device: value } });
  const pushWorkspace = (workspace, sequence = 6, dev = "a") => sockets.at(-1).onMessage({
    type: "event", sequence, payload: { type: "workspace.updated", deviceId: dev, workspace },
  });
  const pushStatus = (sessionId, status, sequenceExtra = {}, dev = "a") => sockets.at(-1).onMessage({
    type: "terminal_status", deviceId: dev, sessionId, status, ...sequenceExtra,
  });
  return { h, requests, sockets, cleared, sent, urls, storage, ready, update, pushWorkspace, pushStatus };
}

test("ready refreshes old capabilities even when device.updated is a replay; mobile scope stays restricted", async () => {
  const { h, requests, ready, update } = await workspaceFixture("a");
  ready(); await h.settle();
  assert.equal(requests.length, 2, "ready must re-read the capability snapshot");
  update(device("a", true), 4); await h.settle();
  assert.equal(h.value.device.capabilities.length, 0, "historical events remain excluded");
  requests[1].resolve({ devices: [device("a", true), device("b", true), device("new", true)] });
  await h.settle();
  assert.equal(h.value.device.capabilities[0], "terminal.transcript");
  assert.deepEqual([...h.value.devices].map((item) => item.id), ["a"]);
  assert.equal(h.value.link, "open");
  h.dispose();
});

test("new device events win over pending snapshots without blocking refreshes for other devices", async () => {
  const { h, requests, ready, update } = await workspaceFixture();
  ready(); await h.settle();
  update({ ...device("b", true), name: "new event" }); await h.settle();
  requests[1].resolve({ devices: [device("a", true), device("b")] }); await h.settle();
  assert.equal(h.value.device.capabilities[0], "terminal.transcript");
  assert.equal(h.value.devices.find((item) => item.id === "b").name, "new event");
  assert.equal(h.value.devices.find((item) => item.id === "b").capabilities[0], "terminal.transcript");
  h.dispose();
});

test("a delayed snapshot cannot restore revoked capability from a newer device event", async () => {
  const { h, requests, ready, update } = await workspaceFixture();
  ready(); await h.settle();
  update({ ...device("a"), name: "revoked" }); await h.settle();
  requests[1].resolve({ devices: [device("a", true), device("b", true)] }); await h.settle();
  assert.equal(h.value.device.name, "revoked");
  assert.equal(h.value.device.capabilities.length, 0);
  h.dispose();
});

test("device switch discards a delayed old response or 401", async () => {
  for (const error of [false, true]) {
    const { h, requests, ready, sockets } = await workspaceFixture();
    ready(); await h.settle();
    h.value.setDeviceId("b");
    // Settle the old flight before React has committed effect cleanup for the new device.
    if (error) requests[1].reject(new ApiError(401));
    else requests[1].resolve({ devices: [{ ...device("b", true), name: "stale" }] });
    await h.settle();
    assert.equal(sockets[0].closed, true);
    assert.equal(sockets.length, 2);
    assert.equal(h.value.user.id, "u");
    assert.equal(h.value.deviceId, "b");
    assert.equal(h.value.device.capabilities.length, 0);
    assert.equal(h.value.authError, "");
    h.dispose();
  }
});

test("logout prevents pending capability reads from restoring devices", async () => {
  const { h, requests, ready } = await workspaceFixture();
  ready(); await h.settle();
  await h.value.logout(); await h.settle();
  requests[1].resolve({ devices: [device("a", true)] }); await h.settle();
  assert.equal(h.value.user, null);
  assert.equal(h.value.devices.length, 0);
  h.dispose();
});

test("a later ready supersedes old success and error responses, while current authentication failures expire", async () => {
  for (const error of [false, true]) {
    const { h, requests, ready } = await workspaceFixture();
    ready(5); ready(8); await h.settle();
    assert.equal(requests.length, 3);
    requests[2].resolve({ devices: [device("a", true)] }); await h.settle();
    if (error) requests[1].reject(new ApiError(401));
    else requests[1].resolve({ devices: [device("a")] });
    await h.settle();
    assert.equal(h.value.device.capabilities[0], "terminal.transcript");
    assert.equal(h.value.user.id, "u");
    ready(9); await h.settle();
    requests[3].reject(new ApiError(401)); await h.settle();
    assert.equal(h.value.user, null);
    assert.equal(h.value.authError, "authExpired");
    h.dispose();
  }
});

test("reconnect discovers newly paired development devices without silently changing the current session", async () => {
  const { h, requests, ready, update } = await workspaceFixture();
  ready(); await h.settle();
  requests[1].resolve({ devices: [device("a"), device("b"), { ...device("dev", true), clientKind: "development" }] });
  await h.settle();
  assert.ok(h.value.devices.some((item) => item.id === "dev" && item.capabilities.includes("terminal.transcript")));
  assert.equal(h.value.deviceId, "a", "discovering another host must not move existing sessions");
  update({ ...device("live-dev", true), clientKind: "development" }, 6); await h.settle();
  assert.equal(h.value.devices.filter((item) => item.id === "live-dev").length, 1);
  update({ ...device("live-dev", true), name: "renamed" }, 7); await h.settle();
  assert.equal(h.value.devices.filter((item) => item.id === "live-dev").length, 1);
  h.value.setDeviceId("dev"); await h.settle();
  assert.equal(h.value.deviceId, "dev");
  assert.ok(h.value.device.capabilities.includes("terminal.transcript"));
  h.dispose();
});

test("mobile authorization excludes newly discovered devices from snapshots and live updates", async () => {
  const { h, requests, ready, update } = await workspaceFixture("a");
  ready(); await h.settle();
  update(device("dev", true)); await h.settle();
  requests[1].resolve({ devices: [device("a", true), device("dev", true)] }); await h.settle();
  assert.deepEqual([...h.value.devices].map((item) => item.id), ["a"]);
  h.value.setDeviceId("dev"); await h.settle();
  assert.equal(h.value.deviceId, "a");
  h.dispose();
});

test("workspace.updated evicts desktop-closed sessions, exits single session to launchpad, and switches to sibling when mounted", async () => {
  const { h, ready, pushWorkspace, pushStatus, cleared, sent, urls, storage } = await workspaceFixture();
  ready(5); await h.settle();
  const snap = (terminals, updatedAt) => ({ groups: [], projects: [{ id: "p1", name: "Proj", groupId: null, sortOrder: 1, source: "claude", environmentType: "local" }], worktrees: [], terminals, updatedAt });
  const s1 = { sessionId: "pty-1", projectId: "p1", worktreeId: null, title: "One" };
  const s2 = { sessionId: "pty-2", projectId: "p1", worktreeId: null, title: "Two" };
  pushWorkspace(snap([s1, s2], 100), 6); await h.settle();
  h.value.attach("pty-1"); h.value.attach("pty-2"); await h.settle();
  pushStatus("pty-1", "running"); pushStatus("pty-2", "running"); await h.settle();
  assert.equal(h.value.activeId, "pty-2");
  assert.deepEqual([...h.value.mounted], ["pty-1", "pty-2"]);

  // Closing inactive mounted session leaves activeId untouched.
  pushWorkspace(snap([s2], 101), 7); await h.settle();
  assert.equal(h.value.activeId, "pty-2");
  assert.deepEqual([...h.value.mounted], ["pty-2"]);
  assert.equal("pty-1" in h.value.states, false);
  assert.ok(cleared.includes("pty-1"));
  assert.ok(sent.some((item) => item.payload.type === "detach" && item.payload.sessionId === "pty-1"));

  // Re-attach both, then close active session -> switches back to remaining mounted session.
  pushWorkspace(snap([s1, s2], 102), 8); await h.settle();
  h.value.attach("pty-1"); h.value.attach("pty-2"); await h.settle();
  pushStatus("pty-1", "running"); pushStatus("pty-2", "running"); await h.settle();
  pushWorkspace(snap([s1], 103), 9); await h.settle();
  assert.equal(h.value.activeId, "pty-1");
  assert.deepEqual([...h.value.mounted], ["pty-1"]);
  assert.equal(urls.at(-1), "/tap/#/s/pty-1");

  // Process exiting in an OPEN desktop tab (still in workspace.terminals) stays mounted as exited.
  pushStatus("pty-1", "exited", { controlMode: "desktop" }); await h.settle();
  assert.equal(h.value.activeId, "pty-1");
  assert.equal(h.value.states["pty-1"].status, "exited");
  assert.equal(h.value.states["pty-1"].activity, "idle");

  // Closing the last open tab on desktop exits to launchpad and clears persisted selection/URL.
  pushWorkspace(snap([], 104), 10); await h.settle();
  assert.equal(h.value.activeId, undefined);
  assert.deepEqual([...h.value.mounted], []);
  assert.equal("pty-1" in h.value.states, false);
  assert.equal(urls.at(-1), "/tap/");
  assert.equal(storage.get(JSON.stringify(["cli-manager.tap.selected", "u", "a"])), undefined);
  h.dispose();
});

test("end(id) exits immediately and pendingCloses prevents stale snapshots from resurrecting closed sessions", async () => {
  const { h, ready, pushWorkspace, pushStatus, sent, urls } = await workspaceFixture();
  ready(5); await h.settle();
  const snap = (terminals, updatedAt) => ({ groups: [], projects: [{ id: "p1", name: "Proj", groupId: null, sortOrder: 1, source: "claude", environmentType: "local" }], worktrees: [], terminals, updatedAt });
  const s1 = { sessionId: "pty-1", projectId: "p1", worktreeId: null, title: "One" };
  pushWorkspace(snap([s1], 200), 6); await h.settle();
  h.value.attach("pty-1"); await h.settle();
  pushStatus("pty-1", "running"); await h.settle();

  h.value.end("pty-1"); await h.settle();
  assert.ok(sent.some((item) => item.payload.type === "close" && item.payload.sessionId === "pty-1"));
  assert.equal(h.value.activeId, undefined);
  assert.deepEqual([...h.value.mounted], []);
  assert.deepEqual([...h.value.workspace.terminals], []);
  assert.equal(urls.at(-1), "/tap/");

  // In-flight pre-close snapshot and late exited status must not resurrect the closed session.
  pushStatus("pty-1", "exited", { controlMode: "desktop" }); await h.settle();
  assert.equal("pty-1" in h.value.states, false);
  pushWorkspace(snap([s1], 201), 7); await h.settle();
  assert.deepEqual([...h.value.workspace.terminals], []);
  assert.equal(h.value.activeId, undefined);

  // Reconnect while close is still pending re-sends close (not attach).
  sent.length = 0;
  ready(7); await h.settle();
  assert.ok(sent.some((item) => item.payload.type === "close" && item.payload.sessionId === "pty-1"));
  assert.equal(sent.some((item) => item.payload.type === "attach" && item.payload.sessionId === "pty-1"), false);

  // Authoritative removal clears pendingCloses.
  pushWorkspace(snap([], 202), 8); await h.settle();
  sent.length = 0;
  ready(8); await h.settle();
  assert.equal(sent.some((item) => item.payload.type === "close"), false);
  h.dispose();
});

test("optimistic start() survives a slightly stale workspace snapshot until desktop confirms it", async () => {
  const { h, ready, pushWorkspace } = await workspaceFixture(undefined, {
    run: async () => ({ sessionIds: ["pty-new"] }),
  });
  ready(5); await h.settle();
  const project = { id: "p1", name: "Proj", groupId: null, sortOrder: 1, source: "claude", environmentType: "local" };
  const snap = (terminals, updatedAt) => ({ groups: [], projects: [project], worktrees: [], terminals, updatedAt });
  pushWorkspace(snap([], 300), 6); await h.settle();

  await h.value.start(project); await h.settle();
  assert.equal(h.value.activeId, "pty-new");
  assert.deepEqual([...h.value.mounted], ["pty-new"]);

  // Pre-start snapshot without pty-new must not evict the freshly started session.
  pushWorkspace(snap([], 301), 7); await h.settle();
  assert.equal(h.value.activeId, "pty-new");
  assert.deepEqual([...h.value.mounted], ["pty-new"]);
  assert.equal(h.value.workspace.terminals.length, 1);

  // Once desktop confirms pty-new, subsequent removal works normally.
  pushWorkspace(snap([{ sessionId: "pty-new", projectId: "p1", worktreeId: null, title: "Proj" }], 302), 8); await h.settle();
  pushWorkspace(snap([], 303), 9); await h.settle();
  assert.equal(h.value.activeId, undefined);
  assert.deepEqual([...h.value.mounted], []);
  h.dispose();
});
