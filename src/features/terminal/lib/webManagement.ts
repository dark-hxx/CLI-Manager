import { invoke } from "@tauri-apps/api/core";
import { executeWebGitRead, validateWebGitRead, WEB_GIT_READ_KINDS } from "./webGitRead";
import { useProjectStore } from "../../projects/api/projectStore";
import { useSettingsStore } from "../../../shared/preferences/settingsStore";
import { useSshHostStore } from "../../remote/api/sshHostStore";
import { useTerminalStore } from "../state";
import { useWorktreeStore } from "../../projects/api/worktreeStore";
import type { CreateSshHostInput, Project, SshAuthMode, UpdateSshHostInput, WorktreeRecord } from "../../../shared/types/index";
import { buildSshConnectionSpec } from "../../remote/api/ssh";
import { projectWithWorktreeProviderOverrides } from "../api/terminalProject";
import { resolveProjectStartupCommand } from "../../projects/api/projectStartupCommand";
import { parseProjectEnvVars, getProviderSwitchAppType } from "../../providers/api/providerSwitching";
import { inferWslDistroName, resolveWslCapabilityLocation } from "../../agents/api/agentCapabilities";
import { getHistoryPathArgs } from "../../history/api/historyPathArgs";
import type { TerminalTranscript } from "../../../shared/types/webBrowser";
import { normalizeProjectPath } from "../api/terminalProject";
import { terminalTranscriptPage } from "./webTerminalTranscript";
import { executeTerminalSkills } from "./webTerminalSkills";
import { executeTerminalModels } from "./webTerminalModels";
import { openWindowsTerminal } from "../api/externalTerminal";
import { requestWebDeviceAction, type WebDeviceActionTarget } from "../../../shared/lib/webDeviceActionBus";
import { webDeviceApi, type WebDeviceOperation } from "../../../shared/lib/webDevice";

const MANAGEMENT_KINDS = new Set([
  ...WEB_GIT_READ_KINDS,
  "project.tree.reorder",
  "terminal.attach_image",
  "terminal.attach_file",
  "terminal.read_attachment",
  "terminal.transcript",
  "terminal.skills",
  "terminal.models",
  "project.start",
  "project.action",
  "ssh.hosts.list", "ssh.client_status", "ssh.test_connection", "ssh.check_path", "ssh.list_directories",
  "ssh.host.create", "ssh.host.update", "ssh.host.delete",
  "file.list", "file.search", "file.search_content", "file.read_text", "file.read_image", "file.create", "file.create_directory",
  "file.rename", "file.copy", "file.move", "file.delete",
  "git.status", "git.branches", "git.diff", "git.fetch", "git.checkout", "git.create_branch", "git.stage",
  "git.unstage", "git.commit", "git.pull", "git.push", "git.discard", "git.delete_untracked",
  "worktree.list", "worktree.create", "worktree.check_deps", "worktree.merge", "worktree.remove",
  "hook.status", "hook.install", "hook.repair", "hook.test", "hook.uninstall",
]);

const CONFIRMED_KINDS = new Set([
  "ssh.host.create", "ssh.host.update", "ssh.host.delete",
  "file.create", "file.create_directory", "file.rename", "file.copy", "file.move", "file.delete",
  "git.fetch", "git.checkout", "git.create_branch", "git.stage", "git.unstage", "git.commit", "git.pull", "git.push",
  "git.discard", "git.delete_untracked", "worktree.create", "worktree.merge", "worktree.remove",
  "hook.install", "hook.repair", "hook.uninstall",
]);

const PROJECT_ACTIONS = new Set([
  "project.openDirectory", "project.openFiles", "project.history", "project.clone", "project.edit", "project.rename", "project.provider", "project.delete",
  "group.newChild", "group.addProject", "group.batchShell", "group.stop", "group.focus", "group.rename", "group.delete",
  "worktree.openDirectory", "worktree.openFiles", "worktree.history", "worktree.provider", "worktree.installDeps", "worktree.finish", "worktree.discard",
]);

const PROJECT_ACTIONS_REQUIRING_CONFIRMATION = new Set([
  "project.delete", "group.stop", "group.delete", "worktree.discard", "worktree.finish",
]);

const SAFE_SSH_AUTH_MODES = new Set<SshAuthMode>(["ssh_config", "agent", "password_prompt", "interactive"]);

type Payload = Record<string, unknown>;

type LocalContext = {
  project: Project;
  worktree: WorktreeRecord | null;
  rootPath: string;
};

type ProjectTreeOrder = {
  itemType: "group" | "project";
  itemId: string;
  targetParentId: string | null;
  orderedIds: string[];
};

type ProjectStartTargetType = "project" | "worktree" | "group" | "selection";

type ProjectStartTarget = {
  id: string;
  project: Project;
  worktree: WorktreeRecord | null;
};

type ProjectLaunch = {
  project: Project;
  worktree: WorktreeRecord | null;
  cwd: string;
  title: string;
  startupCmd?: string;
  envVars?: Record<string, string>;
  shell?: string;
};

function managementError(code: string, message = code): never {
  throw { code, message };
}

function payloadObject(operation: WebDeviceOperation): Payload {
  if (!operation.payload || typeof operation.payload !== "object" || Array.isArray(operation.payload)) {
    managementError("invalid_operation_payload", "operation payload must be an object");
  }
  return operation.payload as Payload;
}

function requiredString(payload: Payload, key: string, maxLength = 4096): string {
  const value = typeof payload[key] === "string" ? payload[key].trim() : "";
  if (!value || value.length > maxLength || /[\0\r\n]/.test(value)) {
    managementError("invalid_operation_payload", `${key} is invalid`);
  }
  return value;
}

function requiredUploadId(payload: Payload): string {
  const raw = payload.uploadId;
  if (typeof raw !== "string" || !/^[A-Za-z0-9_-]{1,64}$/.test(raw)) {
    managementError("invalid_operation_payload", "uploadId is invalid");
  }
  return raw;
}

function requiredGeneralAttachmentFileName(payload: Payload): string {
  const raw = payload.fileName;
  if (typeof raw !== "string") {
    managementError("invalid_operation_payload", "fileName is invalid");
  }
  const value = raw.trim();
  if (
    !value
    || value === "."
    || value === ".."
    || new TextEncoder().encode(value).byteLength > 255
    || value.includes("/")
    || value.includes("\\")
    || /[\u0000-\u001f\u007f-\u009f]/.test(value)
  ) {
    managementError("invalid_operation_payload", "fileName is invalid");
  }
  return value;
}

function requiredAttachmentFileName(payload: Payload): string {
  const raw = payload.fileName;
  if (typeof raw !== "string") {
    managementError("invalid_operation_payload", "fileName is invalid");
  }
  const value = raw.trim();
  if (
    !value
    || value !== raw
    || value === "."
    || value.endsWith(".")
    || new TextEncoder().encode(value).byteLength > 255
    || value.includes("/")
    || value.includes("\\")
    || value.includes("..")
    || /[\u0000-\u001f\u007f-\u009f]/.test(value)
  ) {
    managementError("invalid_operation_payload", "fileName is invalid");
  }
  return value;
}

function optionalString(payload: Payload, key: string, maxLength = 4096): string | undefined {
  if (payload[key] === undefined || payload[key] === null) return undefined;
  if (typeof payload[key] === "string" && !payload[key].trim()) return undefined;
  return requiredString(payload, key, maxLength);
}

function booleanValue(payload: Payload, key: string, fallback = false): boolean {
  return typeof payload[key] === "boolean" ? payload[key] : fallback;
}

function numberValue(payload: Payload, key: string, fallback: number, min: number, max: number): number {
  const value = payload[key];
  if (value === undefined || value === null) return fallback;
  if (typeof value !== "number" || !Number.isInteger(value) || value < min || value > max) {
    managementError("invalid_operation_payload", `${key} is invalid`);
  }
  return value;
}

function stringArray(payload: Payload, key: string, maxItems = 500): string[] {
  const value = payload[key];
  if (!Array.isArray(value) || value.length === 0 || value.length > maxItems) {
    managementError("invalid_operation_payload", `${key} is invalid`);
  }
  return value.map((item) => {
    if (typeof item !== "string" || !item.trim() || item.length > 4096 || /[\0\r\n]/.test(item)) {
      managementError("invalid_operation_payload", `${key} contains an invalid item`);
    }
    return item.trim();
  });
}

function requireConfirmation(operation: WebDeviceOperation, payload: Payload) {
  if (CONFIRMED_KINDS.has(operation.kind) && payload.confirmed !== true) {
    managementError("operation_confirmation_required", "explicit confirmation is required");
  }
  if (operation.kind === "project.action") {
    const action = typeof payload.action === "string" ? payload.action : "";
    if (PROJECT_ACTIONS_REQUIRING_CONFIRMATION.has(action) && payload.confirmed !== true) {
      managementError("operation_confirmation_required", "explicit confirmation is required");
    }
  }
  if (operation.kind === "ssh.test_connection" && payload.acceptNewHostKey === true && payload.confirmed !== true) {
    managementError("operation_confirmation_required", "accepting a new SSH host key requires confirmation");
  }
}

async function projectTreeOrder(payload: Payload): Promise<ProjectTreeOrder> {
  const projectStore = useProjectStore.getState();
  if (!projectStore.loaded) await projectStore.fetchAll("startup");
  const { groups, projects } = useProjectStore.getState();
  const itemType = requiredString(payload, "itemType", 16);
  if (itemType !== "group" && itemType !== "project") {
    managementError("invalid_operation_payload", "itemType is invalid");
  }
  const itemId = requiredString(payload, "itemId", 128);
  const targetValue = payload.targetParentId;
  if (targetValue !== null && targetValue !== undefined && typeof targetValue !== "string") {
    managementError("invalid_operation_payload", "targetParentId is invalid");
  }
  const targetParentId = optionalString(payload, "targetParentId", 128) ?? null;
  const orderedIds = stringArray(payload, "orderedIds", 1_000);
  if (new Set(orderedIds).size !== orderedIds.length) {
    managementError("invalid_operation_payload", "orderedIds contains duplicates");
  }
  if (new Set([...groups.map((group) => group.id), ...projects.map((project) => project.id)]).size !== groups.length + projects.length) {
    managementError("project_tree_conflict", "project tree contains colliding ids");
  }
  if (targetParentId && !groups.some((group) => group.id === targetParentId)) {
    managementError("project_tree_conflict", "target group no longer exists");
  }
  if (itemType === "group") {
    if (!groups.some((group) => group.id === itemId)) managementError("project_tree_conflict", "group no longer exists");
    let ancestorId = targetParentId;
    while (ancestorId) {
      if (ancestorId === itemId) managementError("invalid_operation_payload", "group cannot move into itself or a descendant");
      ancestorId = groups.find((group) => group.id === ancestorId)?.parent_id ?? null;
    }
  } else if (!projects.some((project) => project.id === itemId)) {
    managementError("project_tree_conflict", "project no longer exists");
  }

  const expectedIds = [
    ...groups.filter((group) => group.parent_id === targetParentId && group.id !== itemId).map((group) => group.id),
    ...projects.filter((project) => project.group_id === targetParentId && project.id !== itemId).map((project) => project.id),
    itemId,
  ];
  const expected = new Set(expectedIds);
  if (orderedIds.length !== expected.size || orderedIds.some((id) => !expected.has(id))) {
    managementError("project_tree_conflict", "project tree changed; refresh before reordering");
  }
  return { itemType, itemId, targetParentId, orderedIds };
}

async function executeProjectTree(payload: Payload): Promise<unknown> {
  const order = await projectTreeOrder(payload);
  const store = useProjectStore.getState();
  if (order.itemType === "group") await store.moveGroupToParent(order.itemId, order.targetParentId);
  else await store.moveProjectToGroup(order.itemId, order.targetParentId);
  await useProjectStore.getState().reorderItems(order.targetParentId, order.orderedIds);
  return { reordered: true };
}

async function loadedProjectStore() {
  const store = useProjectStore.getState();
  if (!store.loaded) await store.fetchAll("startup");
  return useProjectStore.getState();
}

function projectStartTargetType(payload: Payload): ProjectStartTargetType {
  const targetType = requiredString(payload, "targetType", 16);
  if (!new Set<ProjectStartTargetType>(["project", "worktree", "group", "selection"]).has(targetType as ProjectStartTargetType)) {
    managementError("invalid_operation_payload", "targetType is invalid");
  }
  return targetType as ProjectStartTargetType;
}

async function resolveProjectStartTargets(payload: Payload): Promise<ProjectStartTarget[]> {
  const store = await loadedProjectStore();
  const targetType = projectStartTargetType(payload);
  if (targetType === "project") {
    const projectId = requiredString(payload, "targetId", 128);
    const project = store.projects.find((item) => item.id === projectId);
    if (!project) managementError("project_not_found", "project was not found");
    return [{ id: project.id, project, worktree: null }];
  }
  if (targetType === "worktree") {
    const worktreeId = requiredString(payload, "targetId", 128);
    const worktree = store.worktrees.find((item) => item.id === worktreeId);
    if (!worktree) managementError("worktree_not_found", "Worktree was not found");
    if (worktree.status === "missing") managementError("worktree_missing", "target Worktree no longer exists");
    const project = store.projects.find((item) => item.id === worktree.project_id);
    if (!project) managementError("project_not_found", "Worktree project was not found");
    return [{ id: worktree.id, project, worktree }];
  }
  if (targetType === "selection") {
    const ids = stringArray(payload, "targetIds");
    const projects = ids.map((id) => store.projects.find((item) => item.id === id));
    if (projects.some((project) => !project)) managementError("project_not_found", "selected project was not found");
    return projects.map((project) => ({ id: project!.id, project: project!, worktree: null }));
  }

  const groupId = requiredString(payload, "targetId", 128);
  if (!store.groups.some((group) => group.id === groupId)) managementError("group_not_found", "group was not found");
  const childMap = new Map<string | null, typeof store.groups>();
  for (const group of store.groups) childMap.set(group.parent_id, [...(childMap.get(group.parent_id) ?? []), group]);
  const groupIds = new Set<string>();
  const visit = (id: string) => {
    if (groupIds.has(id)) return;
    groupIds.add(id);
    for (const child of childMap.get(id) ?? []) visit(child.id);
  };
  visit(groupId);
  return store.projects
    .filter((project) => project.group_id !== null && groupIds.has(project.group_id))
    .map((project) => ({ id: project.id, project, worktree: null }));
}

function projectLaunch(target: ProjectStartTarget): ProjectLaunch {
  const project = target.worktree ? projectWithWorktreeProviderOverrides(target.project, target.worktree) : target.project;
  const cwd = target.worktree?.path ?? (project.environment_type === "ssh" ? project.remote_path : project.path);
  if (!cwd.trim()) managementError("project_path_required", "project path is not configured");
  if (target.worktree?.status === "missing") managementError("worktree_missing", "target Worktree no longer exists");
  return {
    project,
    worktree: target.worktree,
    cwd,
    title: target.worktree?.name ?? project.name,
    startupCmd: resolveProjectStartupCommand(project, { includeCodexProviderProfile: false }),
    envVars: parseProjectEnvVars(project),
    shell: project.shell || undefined,
  };
}

async function validateProjectStart(payload: Payload) {
  const launchMode = requiredString(payload, "launchMode", 16);
  if (!new Set(["internal", "external", "split"]).has(launchMode)) {
    managementError("invalid_operation_payload", "launchMode is invalid");
  }
  const direction = optionalString(payload, "direction", 16);
  if (direction && !new Set(["horizontal", "vertical"]).has(direction)) {
    managementError("invalid_operation_payload", "direction is invalid");
  }
  const targets = await resolveProjectStartTargets(payload);
  if (launchMode === "split" && targets.length !== 1) {
    managementError("invalid_operation_payload", "split launch requires exactly one target");
  }
  if (launchMode === "external" && targets.some((target) => target.project.environment_type === "ssh")) {
    managementError("ssh_project_unsupported", "external terminal launch is unavailable for SSH projects");
  }
}

async function executeProjectStart(payload: Payload): Promise<unknown> {
  const launchMode = requiredString(payload, "launchMode", 16) as "internal" | "external" | "split";
  const direction = (optionalString(payload, "direction", 16) ?? "horizontal") as "horizontal" | "vertical";
  const targets = await resolveProjectStartTargets(payload);
  const launches = targets.map(projectLaunch);
  if (launchMode === "external") {
    await openWindowsTerminal(launches.map((launch) => ({
      cwd: launch.cwd,
      title: launch.title,
      startupCmd: launch.startupCmd,
      shell: launch.shell,
    })));
    return { launched: targets.map((target) => target.id), launchMode };
  }
  if (launchMode === "split") {
    const activeSessionId = useTerminalStore.getState().activeSessionId;
    if (!activeSessionId) managementError("active_session_required", "an active terminal is required for split launch");
    const launch = launches[0]!;
    if (launch.project.environment_type === "ssh") managementError("ssh_project_unsupported", "split launch is unavailable for SSH projects");
    const sessionId = await useTerminalStore.getState().splitTerminal(activeSessionId, direction, {
      projectId: launch.project.id,
      cwd: launch.cwd,
      title: launch.title,
      startupCmd: launch.startupCmd,
      envVars: launch.envVars,
      shell: launch.shell,
      worktreeId: launch.worktree?.id,
    });
    if (!sessionId) managementError("active_session_required", "the active terminal is no longer available");
    return { launched: [targets[0]!.id], sessionIds: [sessionId], launchMode, direction };
  }

  const sessionIds: string[] = [];
  for (const launch of launches) {
    sessionIds.push(await useTerminalStore.getState().createSession(
      launch.project.id,
      launch.cwd,
      launch.title,
      launch.startupCmd,
      launch.envVars,
      launch.shell,
      undefined,
      launch.worktree?.id,
      launch.project.ssh_host_id ?? undefined,
    ));
  }
  return { launched: targets.map((target) => target.id), sessionIds, launchMode };
}

function projectActionTarget(payload: Payload): { action: string; targetType: WebDeviceActionTarget; targetId?: string; targetIds?: string[] } {
  const action = requiredString(payload, "action", 64);
  if (!PROJECT_ACTIONS.has(action)) managementError("unsupported_operation_action", `unsupported project action: ${action}`);
  const targetType = requiredString(payload, "targetType", 16);
  if (!new Set<WebDeviceActionTarget>(["project", "group", "worktree", "selection"]).has(targetType as WebDeviceActionTarget)) {
    managementError("invalid_operation_payload", "targetType is invalid");
  }
  const expectedTargetType = action.split(".", 1)[0];
  if (targetType !== expectedTargetType) {
    managementError("invalid_operation_payload", "action target type does not match action");
  }
  return { action, targetType: targetType as WebDeviceActionTarget, targetId: requiredString(payload, "targetId", 128) };
}

async function validateProjectAction(payload: Payload) {
  const { action } = projectActionTarget(payload);
  if (["project.rename", "project.clone", "group.rename"].includes(action)) requiredString(payload, "name", 255);
  await loadedProjectStore();
}

async function executeProjectAction(payload: Payload): Promise<unknown> {
  const target = projectActionTarget(payload);
  const store = await loadedProjectStore();
  if (target.action === "project.rename" || target.action === "project.clone") {
    const project = store.projects.find((item) => item.id === target.targetId);
    if (!project) managementError("project_not_found");
    const name = requiredString(payload, "name", 255);
    if (target.action === "project.rename") {
      await store.updateProject(project.id, { name });
      return { renamed: true, projectId: project.id };
    }
    const created = await store.createProject({ ...project, name });
    return { cloned: true, projectId: created.id };
  }
  if (target.action === "group.rename") {
    if (!store.groups.some((group) => group.id === target.targetId)) managementError("group_not_found");
    await store.renameGroup(target.targetId!, requiredString(payload, "name", 255));
    return { renamed: true, groupId: target.targetId };
  }
  if (target.action === "worktree.installDeps") {
    const context = (await resolveProjectStartTargets({ targetType: "worktree", targetId: target.targetId }))[0]!;
    const launch = projectLaunch(context);
    const deps = await useWorktreeStore.getState().checkDeps(context.worktree!);
    if (!deps.needsInstall || !deps.command) return { started: false, reason: deps.reason };
    const sessionId = await useTerminalStore.getState().createSession(
      launch.project.id, launch.cwd, launch.title, deps.command, launch.envVars, launch.shell,
      undefined, context.worktree!.id,
    );
    await useWorktreeStore.getState().dismissDepsPrompt(context.worktree!.id);
    return { started: true, sessionIds: [sessionId] };
  }
  return requestWebDeviceAction({ ...target, confirmed: payload.confirmed === true });
}

async function resolveLocalContext(payload: Payload): Promise<LocalContext> {
  const projectId = requiredString(payload, "projectId", 128);
  const worktreeId = optionalString(payload, "worktreeId", 128);
  const projectStore = useProjectStore.getState();
  if (!projectStore.loaded) await projectStore.fetchAll("startup");
  const { projects, worktrees } = useProjectStore.getState();
  const project = projects.find((item) => item.id === projectId) ?? null;
  if (!project) managementError("project_not_found", "desktop project context was not found");
  const worktree = worktreeId
    ? worktrees.find((item) => item.id === worktreeId && item.project_id === project.id) ?? null
    : null;
  if (worktreeId && !worktree) managementError("worktree_not_found", "Worktree was not found");
  if (project.environment_type === "ssh") managementError("ssh_project_unsupported", "local management is unavailable for SSH projects");
  if (worktree?.status === "missing") managementError("worktree_missing", "target Worktree no longer exists");
  const rootPath = worktree?.path ?? project.path;
  await webDeviceApi.validateContext(rootPath, rootPath);
  return { project, worktree: worktree ?? null, rootPath };
}

/** Resolve the selected PTY against its authoritative registered context. */
async function transcriptContext(payload: Payload) {
  const context = await resolveLocalContext(payload);
  const sessionId = requiredString(payload, "sessionId", 128);
  const session = useTerminalStore.getState().sessions.find((item) => item.id === sessionId);
  if (!session || session.projectId !== context.project.id
    || (session.worktreeId ?? null) !== (context.worktree?.id ?? null)
    || session.environmentType === "ssh" || (session.kind && session.kind !== "pty"))
    managementError("history_context_not_found");
  numberValue(payload, "before", 0, 0, 10_000_000);
  return { ...context, session };
}

function resolveTranscriptCliSource(
  session: { cliTool?: string },
  project: Pick<Project, "cli_tool">,
): "claude" | "codex" | null {
  const trimmed = session.cliTool?.trim();
  const resolved = trimmed
    ? getProviderSwitchAppType({ cli_tool: trimmed })
    : getProviderSwitchAppType(project);
  return resolved === "claude" || resolved === "codex" ? resolved : null;
}

/** Exact live binding only: do not substitute a recent conversation in the cwd. */
async function executeTerminalTranscript(payload: Payload) {
  const { project, rootPath, session } = await transcriptContext(payload);
  if (!session.cliSessionId) return terminalTranscriptPage(session, null);
  const cliSessionId = session.cliSessionId;
  const source = resolveTranscriptCliSource(session, project);
  if (!source)
    return { available: false, reason: "unsupported", messages: [], start: 0, total: 0 };
  const revision = optionalString(payload, "revision", 128);
  const historyPaths = await getHistoryPathArgs();
  const configKey = source === "codex" ? "CODEX_HOME" : "CLAUDE_CONFIG_DIR";
  const sessionConfigRoot = session.envVars?.[configKey]?.trim() || project.cli_config_root?.trim() || null;
  const isWsl = session.environmentType === "wsl"
    || project.environment_type === "wsl"
    || session.shell === "wsl"
    || Boolean(inferWslDistroName(session.cwd, rootPath, sessionConfigRoot));
  const wsl = isWsl
    ? resolveWslCapabilityLocation({
      hookDistroName: session.wslDistroName,
      sessionCwd: session.cwd,
      projectPath: rootPath,
      configRoot: sessionConfigRoot,
    })
    : null;
  const claudeConfigDir = source === "claude"
    ? (sessionConfigRoot ?? historyPaths.claudeConfigDir ?? null)
    : (historyPaths.claudeConfigDir ?? null);
  const codexConfigDir = source === "codex"
    ? (sessionConfigRoot ?? historyPaths.codexConfigDir ?? null)
    : (historyPaths.codexConfigDir ?? null);
  let page: TerminalTranscript;
  try {
    page = await invoke<TerminalTranscript>("history_read_live_transcript", { request: {
      ...historyPaths,
      claudeConfigDir,
      codexConfigDir,
      wslDistroName: wsl?.distroName ?? null,
      source, cliSessionId, sessionId: session.id, cwd: rootPath,
      before: payload.before ?? null, includeDetails: booleanValue(payload, "includeDetails"), revision: revision ?? null,
    } });
  } catch (error) {
    if (String(error) === "session_file_not_found" || String(error) === "history_source_not_found")
      page = terminalTranscriptPage(session, null);
    else throw error;
  }
  // Session may have been closed/rebound during I/O. Revalidate before publishing content.
  const current = await transcriptContext(payload);
  const currentConfigRoot = current.session.envVars?.[configKey]?.trim() || current.project.cli_config_root?.trim() || null;
  if (current.session.cliSessionId !== cliSessionId
    || resolveTranscriptCliSource(current.session, current.project) !== source
    || currentConfigRoot !== sessionConfigRoot
    || normalizeProjectPath(current.rootPath) !== normalizeProjectPath(rootPath)) return terminalTranscriptPage(current.session, null);
  return boundedResult(page,
    "transcript_too_large", "transcript_too_large");
}

const MAX_WEB_RESULT_BYTES = 3 * 1024 * 1024;

function boundedResult<T>(value: T, code: string, message: string): T {
  const serialized = JSON.stringify(value);
  const encoded = serialized ? new TextEncoder().encode(serialized).byteLength : 0;
  if (encoded > MAX_WEB_RESULT_BYTES) managementError(code, message);
  return value;
}

async function ensureSshHostsLoaded() {
  const store = useSshHostStore.getState();
  if (!store.loaded) await store.fetchHosts();
  if (useSshHostStore.getState().loadError) managementError("ssh_hosts_load_failed", useSshHostStore.getState().loadError!);
}

function publicSshHost(host: ReturnType<typeof useSshHostStore.getState>["hosts"][number]) {
  return {
    id: host.id,
    name: host.name,
    groupName: host.group_name,
    groupId: host.group_id,
    port: host.port,
    authMode: host.auth_mode,
    jumpMode: host.jump_mode,
    jumpHostId: host.jump_host_id,
    proxyType: host.proxy_type,
    connectTimeoutSec: host.connect_timeout_sec,
    serverAliveIntervalSec: host.server_alive_interval_sec,
    serverAliveCountMax: host.server_alive_count_max,
    terminalEncoding: host.terminal_encoding,
    hasIdentityFile: Boolean(host.identity_file),
    hasCredential: Boolean(host.credential_ref),
    hasProxyCommand: Boolean(host.proxy_command),
    updatedAt: host.updated_at,
  };
}

function publicSshConnectionTest(value: unknown): unknown {
  if (!value || typeof value !== "object" || Array.isArray(value)) return { success: false, stages: [] };
  const result = value as Payload;
  const stages = Array.isArray(result.stages) ? result.stages.flatMap((item) => {
    if (!item || typeof item !== "object" || Array.isArray(item)) return [];
    const stage = item as Payload;
    const key = typeof stage.key === "string" ? stage.key : "unknown";
    const status = typeof stage.status === "string" ? stage.status : "failed";
    const rawDetail = typeof stage.detail === "string" ? stage.detail : "";
    const stableCode = rawDetail.split(/\r?\n/).find((line) => /^ssh_[a-z0-9_]+$/.test(line.trim()))?.trim();
    const fingerprint = rawDetail.match(/SHA256:[A-Za-z0-9+/=]+/)?.[0];
    const detail = stableCode
      ?? (key === "client" ? (status === "passed" ? "ssh_client_available" : "ssh_client_unavailable")
        : key === "proxy" ? (status === "passed" ? "ssh_proxy_ready" : "ssh_proxy_failed")
          : status === "passed" ? "ssh_connection_ready" : "ssh_connection_failed");
    return [{ key, status, detail, ...(fingerprint ? { fingerprint } : {}) }];
  }) : [];
  return { success: result.success === true, stages };
}

function sshHostInput(payload: Payload): CreateSshHostInput {
  const authMode = (optionalString(payload, "authMode", 32) ?? "agent") as SshAuthMode;
  if (!SAFE_SSH_AUTH_MODES.has(authMode)) {
    managementError("ssh_sensitive_auth_mode_forbidden", "Web cannot configure identity files or saved credentials");
  }
  const configAlias = optionalString(payload, "configAlias", 255) ?? "";
  return {
    name: requiredString(payload, "name", 255),
    host: configAlias ? "" : requiredString(payload, "host", 255),
    port: numberValue(payload, "port", 22, 1, 65535),
    username: configAlias ? "" : (optionalString(payload, "username", 255) ?? ""),
    config_alias: configAlias,
    auth_mode: configAlias ? "ssh_config" : authMode,
    jump_mode: "none",
    proxy_type: "none",
    connect_timeout_sec: numberValue(payload, "connectTimeoutSec", 15, 1, 300),
    server_alive_interval_sec: numberValue(payload, "serverAliveIntervalSec", 30, 0, 3600),
    server_alive_count_max: numberValue(payload, "serverAliveCountMax", 3, 1, 100),
    terminal_encoding: optionalString(payload, "terminalEncoding", 64) ?? "UTF-8",
  };
}

async function executeSsh(operation: WebDeviceOperation, payload: Payload): Promise<unknown> {
  if (operation.kind === "ssh.client_status") return invoke("ssh_client_status");
  await ensureSshHostsLoaded();
  const store = useSshHostStore.getState();
  if (operation.kind === "ssh.hosts.list") {
    return { hosts: store.hosts.map(publicSshHost), groups: store.groups };
  }
  if (operation.kind === "ssh.host.create") {
    const host = await store.createHost(sshHostInput(payload));
    return publicSshHost(host);
  }
  const hostId = requiredString(payload, "hostId", 128);
  const host = store.hosts.find((item) => item.id === hostId);
  if (!host) managementError("ssh_host_not_found", "SSH host was not found");
  if (operation.kind === "ssh.host.update") {
    const input: UpdateSshHostInput = {};
    if (payload.name !== undefined) input.name = requiredString(payload, "name", 255);
    if (payload.host !== undefined) input.host = requiredString(payload, "host", 255);
    if (payload.port !== undefined) input.port = numberValue(payload, "port", host.port, 1, 65535);
    if (payload.username !== undefined) input.username = requiredString(payload, "username", 255);
    if (payload.configAlias !== undefined) input.config_alias = requiredString(payload, "configAlias", 255);
    if (payload.authMode !== undefined) {
      const authMode = requiredString(payload, "authMode", 32) as SshAuthMode;
      if (!SAFE_SSH_AUTH_MODES.has(authMode)) managementError("ssh_sensitive_auth_mode_forbidden", "Web cannot configure identity files or saved credentials");
      input.auth_mode = authMode;
    }
    if (payload.connectTimeoutSec !== undefined) input.connect_timeout_sec = numberValue(payload, "connectTimeoutSec", host.connect_timeout_sec, 1, 300);
    if (payload.serverAliveIntervalSec !== undefined) input.server_alive_interval_sec = numberValue(payload, "serverAliveIntervalSec", host.server_alive_interval_sec, 0, 3600);
    if (payload.serverAliveCountMax !== undefined) input.server_alive_count_max = numberValue(payload, "serverAliveCountMax", host.server_alive_count_max, 1, 100);
    if (payload.terminalEncoding !== undefined) input.terminal_encoding = requiredString(payload, "terminalEncoding", 64);
    await store.updateHost(hostId, input);
    return publicSshHost(useSshHostStore.getState().hosts.find((item) => item.id === hostId)!);
  }
  if (operation.kind === "ssh.host.delete") {
    await store.deleteHost(hostId);
    return { deleted: true, hostId };
  }
  const spec = buildSshConnectionSpec(host, store.hosts);
  if (operation.kind === "ssh.test_connection") {
    return publicSshConnectionTest(await invoke("ssh_test_connection", { spec, acceptNewHostKey: booleanValue(payload, "acceptNewHostKey") }));
  }
  const path = requiredString(payload, "path");
  if (operation.kind === "ssh.check_path") return invoke("ssh_check_path", { spec, path });
  return invoke("ssh_list_directories", { spec, path });
}

async function executeFile(operation: WebDeviceOperation, payload: Payload): Promise<unknown> {
  const { rootPath } = await resolveLocalContext(payload);
  switch (operation.kind) {
    case "file.list":
      return boundedResult(await invoke("file_list_dir", { rootPath, relativePath: optionalString(payload, "path") ?? "" }), "file_result_too_large", "the file list is too large to transfer to the browser");
    case "file.search":
      return boundedResult(await invoke("file_search", { rootPath, query: requiredString(payload, "query", 512) }), "file_result_too_large", "the search result is too large to transfer to the browser");
    case "file.search_content":
      return boundedResult(await invoke("file_search_content", { rootPath, query: requiredString(payload, "query", 512) }), "file_result_too_large", "the content search result is too large to transfer to the browser");
    case "file.read_text":
      return boundedResult(
        await invoke("file_read_project_text", { rootPath, relativePath: requiredString(payload, "path") }),
        "file_result_too_large",
        "the text file is too large to transfer to the browser",
      );
    case "file.read_image":
      return boundedResult(
        await invoke("file_read_image", { rootPath, relativePath: requiredString(payload, "path") }),
        "file_result_too_large",
        "the image is too large to transfer to the browser",
      );
    case "file.create":
      await invoke("file_create_file", { rootPath, parentPath: optionalString(payload, "parentPath") ?? "", name: requiredString(payload, "name", 255), overwrite: booleanValue(payload, "overwrite") });
      break;
    case "file.create_directory":
      await invoke("file_create_dir", { rootPath, parentPath: optionalString(payload, "parentPath") ?? "", name: requiredString(payload, "name", 255), overwrite: booleanValue(payload, "overwrite") });
      break;
    case "file.rename":
      await invoke("file_rename", { rootPath, relativePath: requiredString(payload, "path"), newName: requiredString(payload, "name", 255), overwrite: booleanValue(payload, "overwrite") });
      break;
    case "file.copy":
    case "file.move":
      await invoke(operation.kind === "file.copy" ? "file_copy" : "file_move", { rootPath, sourcePath: requiredString(payload, "sourcePath"), targetParentPath: optionalString(payload, "targetParentPath") ?? "", name: requiredString(payload, "name", 255), overwrite: booleanValue(payload, "overwrite") });
      break;
    case "file.delete":
      await invoke("file_delete", { rootPath, relativePath: requiredString(payload, "path") });
      break;
  }
  return { ok: true };
}

async function executeGit(operation: WebDeviceOperation, payload: Payload): Promise<unknown> {
  const { rootPath } = await resolveLocalContext(payload);
  if (WEB_GIT_READ_KINDS.has(operation.kind)) {
    return boundedResult(await executeWebGitRead(operation.kind, payload, rootPath), "git_result_too_large", "Git result exceeds Web transfer limit");
  }
  switch (operation.kind) {
    case "git.fetch": await invoke("git_fetch", { projectPath: rootPath }); break;
    case "git.checkout": await invoke("git_checkout_branch", { projectPath: rootPath, branch: requiredString(payload, "branch", 255), remote: booleanValue(payload, "remote") }); break;
    case "git.create_branch": await invoke("git_create_branch", { projectPath: rootPath, branch: requiredString(payload, "branch", 255) }); break;
    case "git.stage": await invoke("git_stage_paths", { projectPath: rootPath, paths: stringArray(payload, "paths") }); break;
    case "git.unstage": await invoke("git_unstage_paths", { projectPath: rootPath, paths: stringArray(payload, "paths") }); break;
    case "git.commit": await invoke("git_commit", { projectPath: rootPath, message: requiredString(payload, "message", 16 * 1024) }); break;
    case "git.pull": {
      const strategy = optionalString(payload, "strategy", 32) ?? "ff-only";
      if (!new Set(["merge", "rebase", "ff-only"]).has(strategy)) managementError("invalid_operation_payload", "invalid pull strategy");
      await invoke("git_pull", { projectPath: rootPath, strategy });
      break;
    }
    case "git.push": {
      const branch = await invoke<{ branch: string; hasUpstream: boolean }>("git_branch_status", { projectPath: rootPath });
      await invoke("git_push", { projectPath: rootPath, setUpstream: !branch.hasUpstream, branch: branch.hasUpstream ? null : branch.branch });
      break;
    }
    case "git.discard": {
      const items = payload.items;
      if (!Array.isArray(items) || items.length === 0 || items.length > 500) managementError("invalid_operation_payload", "items is invalid");
      for (const item of items) {
        if (!item || typeof item !== "object" || Array.isArray(item)) managementError("invalid_operation_payload", "discard item is invalid");
        const record = item as Payload;
        await invoke("git_discard_file", { projectPath: rootPath, filePath: requiredString(record, "path"), status: requiredString(record, "status", 8) });
      }
      break;
    }
    case "git.delete_untracked": await invoke("git_delete_untracked_paths", { projectPath: rootPath, paths: stringArray(payload, "paths") }); break;
  }
  return { ok: true };
}

function requireWorktree(payload: Payload, project: Project): WorktreeRecord {
  const id = requiredString(payload, "worktreeId", 128);
  const worktree = useProjectStore.getState().worktrees.find((item) => item.id === id && item.project_id === project.id);
  if (!worktree) managementError("worktree_not_found", "Worktree was not found");
  return worktree;
}

function publicWorktree(worktree: WorktreeRecord) {
  return {
    id: worktree.id,
    name: worktree.name,
    branch: worktree.branch,
    baseBranch: worktree.base_branch,
    status: worktree.status,
    createdAt: worktree.created_at,
    updatedAt: worktree.updated_at,
  };
}

function publicHookStatus(value: unknown): unknown {
  if (!value || typeof value !== "object" || Array.isArray(value)) return value;
  const status = value as Payload;
  const tool = (key: "claude" | "codex") => {
    const item = status[key];
    if (!item || typeof item !== "object" || Array.isArray(item)) return null;
    const source = item as Payload;
    return {
      status: source.status,
      attentionScriptInstalled: source.attentionScriptInstalled,
      finishedScriptInstalled: source.finishedScriptInstalled,
      sessionStartHookInstalled: source.sessionStartHookInstalled,
      runningHookInstalled: source.runningHookInstalled,
      attentionHookInstalled: source.attentionHookInstalled,
      stopHookInstalled: source.stopHookInstalled,
      failureHookInstalled: source.failureHookInstalled,
      subagentStartHookInstalled: source.subagentStartHookInstalled,
      hooksFeatureInstalled: source.hooksFeatureInstalled,
    };
  };
  const ccSwitch = status.ccSwitch;
  const ccSwitchSource = ccSwitch && typeof ccSwitch === "object" && !Array.isArray(ccSwitch) ? ccSwitch as Payload : null;
  return {
    claude: tool("claude"),
    codex: tool("codex"),
    ccSwitch: ccSwitchSource ? { state: ccSwitchSource.state, wslMismatch: ccSwitchSource.wslMismatch } : null,
    claudeAutoRepaired: status.claudeAutoRepaired,
  };
}

async function executeWorktree(operation: WebDeviceOperation, payload: Payload): Promise<unknown> {
  const { project } = await resolveLocalContext(payload);
  if (operation.kind === "worktree.list") {
    return useProjectStore.getState().worktrees.filter((item) => item.project_id === project.id).map(publicWorktree);
  }
  const store = useWorktreeStore.getState();
  if (!store.loaded) await store.loadWorktrees();
  if (operation.kind === "worktree.create") return publicWorktree(await store.createWorktreeForProject(project, requiredString(payload, "taskName", 64)));
  const worktree = requireWorktree(payload, project);
  if (operation.kind === "worktree.check_deps") return store.checkDeps(worktree);
  if (operation.kind === "worktree.merge") {
    const result = await store.mergeWorktree(worktree);
    return {
      merged: result.merged,
      conflictFiles: result.conflictFiles,
      skipped: result.skipped,
      skipReason: result.skipReason,
    };
  }
  await store.removeWorktree(worktree, booleanValue(payload, "deleteBranch"));
  return { removed: true, worktreeId: worktree.id };
}

async function executeHook(operation: WebDeviceOperation, payload: Payload): Promise<unknown> {
  const settings = useSettingsStore.getState();
  const target = optionalString(payload, "target", 16) ?? "all";
  if (!new Set(["claude", "codex", "all"]).has(target)) managementError("invalid_operation_payload", "invalid Hook target");
  const args = {
    selectedDir: settings.claudeHookConfigDir?.trim() || undefined,
    codexSelectedDir: settings.codexHookConfigDir?.trim() || undefined,
    ccSwitchDbPath: settings.ccSwitchDbPath ?? undefined,
  };
  if (operation.kind === "hook.status" || operation.kind === "hook.test") {
    const status = await invoke<Record<string, unknown>>("hook_settings_get_status", { ...args, autoRepair: false });
    if (operation.kind === "hook.test") {
      const installed = (tool: "claude" | "codex") => {
        const value = status[tool];
        return Boolean(value && typeof value === "object" && !Array.isArray(value) && (value as Payload).status === "installed");
      };
      const success = target === "all" ? installed("claude") && installed("codex") : installed(target as "claude" | "codex");
      if (!success) managementError("hook_test_failed", "the selected Hook is not fully installed");
      return { success, testedAt: Date.now(), status: publicHookStatus(status) };
    }
    return publicHookStatus(status);
  }
  const install = operation.kind === "hook.install" || operation.kind === "hook.repair";
  const results: Record<string, unknown> = {};
  if (target === "claude" || target === "all") {
    results.claude = publicHookStatus(await invoke(install ? "hook_settings_install" : "hook_settings_uninstall", args));
  }
  if (target === "codex" || target === "all") {
    results.codex = publicHookStatus(await invoke(install ? "hook_settings_install_codex" : "hook_settings_uninstall_codex", args));
  }
  return results;
}

export async function validateWebManagementOperation(operation: WebDeviceOperation): Promise<void> {
  if (!isWebManagementOperation(operation.kind)) managementError("unsupported_operation_kind", `unsupported operation kind: ${operation.kind}`);
  const payload = payloadObject(operation);
  requireConfirmation(operation, payload);

  if (
    operation.kind === "terminal.transcript"
    || operation.kind === "terminal.skills"
    || operation.kind === "terminal.models"
  ) {
    await transcriptContext(payload);
    return;
  }

  if (operation.kind === "project.tree.reorder") {
    await projectTreeOrder(payload);
    return;
  }
  if (operation.kind === "project.start") {
    await validateProjectStart(payload);
    return;
  }
  if (operation.kind === "project.action") {
    await validateProjectAction(payload);
    return;
  }
  if (operation.kind.startsWith("project.")) {
    managementError("unsupported_operation_kind", `unsupported operation kind: ${operation.kind}`);
  }

  if (operation.kind.startsWith("ssh.")) {
    if (operation.kind === "ssh.client_status") return;
    await ensureSshHostsLoaded();
    if (operation.kind === "ssh.hosts.list") return;
    if (operation.kind === "ssh.host.create") {
      sshHostInput(payload);
      return;
    }
    const hostId = requiredString(payload, "hostId", 128);
    const host = useSshHostStore.getState().hosts.find((item) => item.id === hostId);
    if (!host) managementError("ssh_host_not_found", "SSH host was not found");
    if (operation.kind === "ssh.host.update") {
      if (payload.name !== undefined) requiredString(payload, "name", 255);
      if (payload.host !== undefined) requiredString(payload, "host", 255);
      if (payload.port !== undefined) numberValue(payload, "port", host.port, 1, 65535);
      if (payload.username !== undefined) requiredString(payload, "username", 255);
      if (payload.configAlias !== undefined) requiredString(payload, "configAlias", 255);
      if (payload.authMode !== undefined && !SAFE_SSH_AUTH_MODES.has(requiredString(payload, "authMode", 32) as SshAuthMode)) {
        managementError("ssh_sensitive_auth_mode_forbidden", "Web cannot configure identity files or saved credentials");
      }
      return;
    }
    if (operation.kind === "ssh.check_path" || operation.kind === "ssh.list_directories") requiredString(payload, "path");
    return;
  }

  if (operation.kind === "terminal.attach_image") {
    requiredString(payload, "sessionId", 128);
    requiredString(payload, "dataBase64", 240_000);
    requiredString(payload, "fileName", 255);
    return;
  }
  if (operation.kind === "terminal.attach_file") {
    requiredString(payload, "sessionId", 128);
    requiredUploadId(payload);
    requiredGeneralAttachmentFileName(payload);
    return;
  }
  if (operation.kind === "terminal.read_attachment") {
    requiredAttachmentFileName(payload);
    return;
  }

  if (operation.kind.startsWith("file.")) {
    await resolveLocalContext(payload);
    switch (operation.kind) {
      case "file.search":
      case "file.search_content": requiredString(payload, "query", 512); break;
      case "file.read_text":
      case "file.read_image": requiredString(payload, "path"); break;
      case "file.create":
      case "file.create_directory": requiredString(payload, "name", 255); break;
      case "file.rename": requiredString(payload, "path"); requiredString(payload, "name", 255); break;
      case "file.copy":
      case "file.move": requiredString(payload, "sourcePath"); requiredString(payload, "name", 255); break;
      case "file.delete": requiredString(payload, "path"); break;
    }
    return;
  }

  if (operation.kind.startsWith("git.")) {
    await resolveLocalContext(payload);
    if (WEB_GIT_READ_KINDS.has(operation.kind)) {
      validateWebGitRead(operation.kind, payload);
      return;
    }
    switch (operation.kind) {
      case "git.checkout":
      case "git.create_branch": requiredString(payload, "branch", 255); break;
      case "git.stage":
      case "git.unstage":
      case "git.delete_untracked": stringArray(payload, "paths"); break;
      case "git.commit": requiredString(payload, "message", 16 * 1024); break;
      case "git.pull": {
        const strategy = optionalString(payload, "strategy", 32) ?? "ff-only";
        if (!new Set(["merge", "rebase", "ff-only"]).has(strategy)) managementError("invalid_operation_payload", "invalid pull strategy");
        break;
      }
      case "git.discard": {
        const items = payload.items;
        if (!Array.isArray(items) || items.length === 0 || items.length > 500) managementError("invalid_operation_payload", "items is invalid");
        for (const item of items) {
          if (!item || typeof item !== "object" || Array.isArray(item)) managementError("invalid_operation_payload", "discard item is invalid");
          requiredString(item as Payload, "path");
          requiredString(item as Payload, "status", 8);
        }
        break;
      }
    }
    return;
  }

  if (operation.kind.startsWith("worktree.")) {
    const { project } = await resolveLocalContext(payload);
    if (operation.kind === "worktree.list") return;
    const store = useWorktreeStore.getState();
    if (!store.loaded) await store.loadWorktrees();
    if (operation.kind === "worktree.create") requiredString(payload, "taskName", 64);
    else requireWorktree(payload, project);
    return;
  }

  const target = optionalString(payload, "target", 16) ?? "all";
  if (!new Set(["claude", "codex", "all"]).has(target)) managementError("invalid_operation_payload", "invalid Hook target");
}

export function isWebManagementOperation(kind: string): boolean {
  return MANAGEMENT_KINDS.has(kind);
}

export function webManagementOperationNeedsConfirmation(operation: WebDeviceOperation): boolean {
  if (CONFIRMED_KINDS.has(operation.kind)) return true;
  if (operation.kind === "project.action") return false;
  const payload = operation.payload;
  return operation.kind === "ssh.test_connection"
    && Boolean(payload && typeof payload === "object" && !Array.isArray(payload) && (payload as Payload).acceptNewHostKey === true);
}

export async function executeWebManagementOperation(operation: WebDeviceOperation, validated = false): Promise<unknown> {
  if (!validated) await validateWebManagementOperation(operation);
  const payload = payloadObject(operation);
  if (operation.kind === "terminal.transcript") return executeTerminalTranscript(payload);
  if (operation.kind === "terminal.read_attachment") {
    return boundedResult(
      await invoke("file_read_attachment_image", { fileName: requiredAttachmentFileName(payload) }),
      "file_result_too_large",
      "the image is too large to transfer to the browser",
    );
  }
  if (operation.kind === "terminal.skills") return boundedResult(await executeTerminalSkills(() => transcriptContext(payload)),
    "skills_too_large", "skills_too_large");
  if (operation.kind === "terminal.models") return boundedResult(await executeTerminalModels(() => transcriptContext(payload)),
    "models_too_large", "models_too_large");
  if (operation.kind === "project.tree.reorder") return executeProjectTree(payload);
  if (operation.kind === "project.start") return executeProjectStart(payload);
  if (operation.kind === "project.action") return executeProjectAction(payload);
  if (operation.kind.startsWith("ssh.")) return executeSsh(operation, payload);
  if (operation.kind.startsWith("file.")) return executeFile(operation, payload);
  if (operation.kind.startsWith("git.")) return executeGit(operation, payload);
  if (operation.kind.startsWith("worktree.")) return executeWorktree(operation, payload);
  return executeHook(operation, payload);
}
