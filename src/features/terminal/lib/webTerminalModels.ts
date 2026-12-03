import { invoke } from "@tauri-apps/api/core";
import { inferWslDistroName, resolveWslCapabilityLocation } from "../../agents/api/agentCapabilities";
import { getProviderSwitchAppType } from "../../providers/api/providerSwitching";
import type { Project, TerminalSession } from "../../../shared/types/index";

type SkillContext = { project: Project; rootPath: string; session: TerminalSession };

export interface ModelOption {
  id: string;
  label: string;
  description?: string;
  efforts?: string[];
}

export interface AgentModelCatalog {
  available: boolean;
  source: string;
  currentModel?: string;
  currentEffort?: string;
  models: ModelOption[];
  defaultEfforts: string[];
  reason?: "unsupported" | "unbound" | "unavailable";
}

const MAX_MODELS = 100;
const MAX_EFFORTS = 16;

function cleanOptionalText(value: string | null | undefined, maxLen: number): string | undefined {
  const trimmed = value?.trim();
  if (!trimmed || trimmed.length > maxLen || /[\0\r\n]/.test(trimmed)) return undefined;
  return trimmed;
}

function requestFor({ project, rootPath, session }: SkillContext) {
  const source = session.cliTool ?? getProviderSwitchAppType(project) ?? "";
  const configKey = source === "codex" ? "CODEX_HOME" : "CLAUDE_CONFIG_DIR";
  const configRoot = session.envVars?.[configKey]?.trim() || project.cli_config_root?.trim() || null;
  const environment = session.environmentType === "wsl" || project.environment_type === "wsl"
    || session.shell === "wsl" || inferWslDistroName(session.cwd, rootPath, configRoot) ? "wsl" : "local";
  const wsl = environment === "wsl" ? resolveWslCapabilityLocation({
    hookDistroName: session.wslDistroName,
    sessionCwd: session.cwd,
    projectPath: rootPath,
    configRoot,
  }) : null;
  return {
    terminalSessionId: session.id,
    cliSessionId: session.cliSessionId ?? "",
    agent: source,
    environment,
    cwd: wsl?.cwd ?? rootPath,
    configRoot,
    launchArgs: project.cli_args ?? "",
    runtimeEvidence: [],
    wslDistroName: wsl?.distroName ?? null,
  };
}

function sanitizeModels(models: ModelOption[] | undefined): ModelOption[] {
  if (!Array.isArray(models)) return [];
  const list: ModelOption[] = [];
  for (const item of models) {
    const id = cleanOptionalText(item?.id, 256);
    if (!id) continue;
    const label = cleanOptionalText(item?.label, 256) ?? id;
    const description = cleanOptionalText(item?.description, 1024);
    const efforts = Array.isArray(item?.efforts)
      ? item.efforts.map((effort) => cleanOptionalText(effort, 32)).filter((effort): effort is string => Boolean(effort)).slice(0, MAX_EFFORTS)
      : undefined;
    list.push({
      id,
      label,
      ...(description ? { description } : {}),
      ...(efforts ? { efforts } : {}),
    });
    if (list.length >= MAX_MODELS) break;
  }
  return list;
}

/** Read bounded, allowlisted model & effort catalog with host-owned PTY identity and context. */
export async function executeTerminalModels(resolveContext: () => Promise<SkillContext>): Promise<AgentModelCatalog> {
  const context = await resolveContext();
  const request = requestFor(context);
  if (!["claude", "codex"].includes(request.agent)) {
    return { available: false, source: request.agent, models: [], defaultEfforts: [], reason: "unsupported" };
  }
  if (request.environment === "wsl" && !request.wslDistroName) {
    return { available: false, source: request.agent, models: [], defaultEfforts: [], reason: "unavailable" };
  }
  const catalog = await invoke<AgentModelCatalog>("agent_model_catalog_read", { request });
  const currentContext = await resolveContext();
  const current = requestFor(currentContext);
  if (
    current.terminalSessionId !== request.terminalSessionId
    || current.agent !== request.agent
    || current.environment !== request.environment
    || current.cwd !== request.cwd
    || current.configRoot !== request.configRoot
    || current.wslDistroName !== request.wslDistroName
  ) {
    throw new Error("model_context_changed");
  }
  if (!catalog.available) {
    return {
      available: false,
      source: catalog.source || request.agent,
      models: [],
      defaultEfforts: [],
      reason: catalog.reason ?? "unavailable",
    };
  }
  const catalogEffort = cleanOptionalText(catalog.currentEffort, 32);
  const runtimeEffort = cleanOptionalText(currentContext.session.cliReasoningEffort, 32);
  const currentEffort = runtimeEffort && (!catalogEffort || runtimeEffort !== catalogEffort)
    ? runtimeEffort
    : catalogEffort;
  const currentModel = cleanOptionalText(catalog.currentModel, 256);
  const defaultEfforts = Array.isArray(catalog.defaultEfforts)
    ? catalog.defaultEfforts.map((effort) => cleanOptionalText(effort, 32)).filter((effort): effort is string => Boolean(effort)).slice(0, MAX_EFFORTS)
    : [];
  return {
    available: true,
    source: catalog.source || request.agent,
    ...(currentModel ? { currentModel } : {}),
    ...(currentEffort ? { currentEffort } : {}),
    models: sanitizeModels(catalog.models),
    defaultEfforts,
  };
}
