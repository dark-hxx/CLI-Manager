import { isAntigravityPty } from "../lib/antigravityPty";
import { antigravityDistro, agyPanelNotice } from "../../history/api/antigravityDiskIdentity";
import { useHistorySourceSettingsStore } from "../../history/api/historySourceSettingsStore";
import { StatsScreenshotButton } from "./StatsScreenshotButton";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { CSSProperties } from "react";
import { Copy, FolderGit2, GitBranch, RefreshCw, FolderOpen, Save } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { toast } from "sonner";
import { createPatch } from "diff";
import type { HistoryFileChangeSummary, HistorySessionDetail, HistorySource, WorktreeRecord } from "../../../shared/types/index";
import {
  fetchLatestProjectSessionDetail,
  fetchRemoteLatestProjectSessionDetail,
  fetchTodayProjectStatsMerged,
  type LatestProjectSessionDetail,
  type TodayProjectStats,
} from "../../history/index";
import { buildSshAgentHistoryContext, type SshAgentHistoryContext } from "../../remote/api/sshAgentHistory";
import { useProjectStore } from "../../projects/api/projectStore";
import { useTerminalStore } from "../state";
import { useSettingsStore, type TerminalStatsCardKey } from "../../../shared/preferences/settingsStore";
import { useWorktreeStore } from "../../projects/api/worktreeStore";
import { debugConsoleError } from "../../../shared/platform/debugConsole";
import {
  TERM,
  StatCard,
  SourcePill,
  Row,
  StatChip,
  SegmentedBar,
  LiveDot,
  EmptyHint,
  calculateTokenStats,
  formatDuration,
  formatRelativeTime,
  truncatePath,
} from "../../stats/api/termStatsUi";
import {
  TokenUsageCard,
  ModelContextCard,
  TrendCard,
  ToolsCard,
  TodayUsageCard,
  LatestChangesCard,
  type LatestChangesCardData,
} from "../../stats/api/termStatsCards";
import { useI18n } from "../../../shared/i18n/index";
import { useSaveSessionToSidebar } from "../../projects/api/useSaveSessionToSidebar";
import { DiffViewerModal } from "../../git/api/DiffViewerModal";
import { parseDiffBlocksFromMessages } from "../../history/api/diffParser";
import { resolveTerminalProjectPath } from "../lib/terminalOscPath";
import {
  resolveTodayProjectStatsScope,
  resolveTodayUsageProjectPaths,
} from "../../history/api/historyProjectPaths";
import { TerminalSquare } from "../../../shared/ui/icons";
import { TerminalPanelHeader } from "../api/TerminalPanelHeader";
import { AgentCapabilitiesCard } from "./AgentCapabilitiesCard";
import { useAgentCapabilities } from "../../agents/api/useAgentCapabilities";
import { ContextCompositionCard, type ContextCompositionNotice } from "./ContextCompositionCard";
import { useContextComposition } from "../hooks/useContextComposition";
import { supportsContextComposition } from "../../history/api/contextComposition";

interface TerminalStatsPanelProps {
  activeSessionId: string | null;
  open: boolean;
  visible?: boolean;
  embedded?: boolean;
}

const POLL_INTERVAL_MS = 5_000;
/** 已绑定 cliSessionId 但用量尚未出来时加快轮询，避免 Pi 等新会话空等 5s 再闪出。 */
const WAITING_USAGE_POLL_INTERVAL_MS = 2_000;
const TICK_INTERVAL_MS = 30_000;
const TERMINAL_PANEL_SCROLLBAR_STYLE = {
  "--ui-scrollbar-thumb": TERM.border,
  "--ui-scrollbar-track": TERM.bg,
} as CSSProperties;

// 按作用域（含 tabId）缓存已解析的会话详情：切回已看过的 Tab 先显缓存再后台刷新，
// 避免重复解析 jsonl 时的「加载中」闪烁。stats 视图轮询后单条记录仅数十 KB，上限覆盖常见多 Tab 场景，
// 同时防止长时间切换大量 Tab 后把 detail 对象无限常驻内存。
const SESSION_DETAIL_CACHE_MAX = 12;
const sessionDetailCache = new Map<string, LatestProjectSessionDetail>();

/** 读取并刷新 LRU 顺序：Map 保序，删除后重插即把该 key 推到末尾。 */
function touchSessionDetail(key: string): LatestProjectSessionDetail | undefined {
  const cached = sessionDetailCache.get(key);
  if (cached === undefined) return undefined;
  sessionDetailCache.delete(key);
  sessionDetailCache.set(key, cached);
  return cached;
}

function storeSessionDetail(key: string, value: LatestProjectSessionDetail): void {
  sessionDetailCache.delete(key);
  sessionDetailCache.set(key, value);
  while (sessionDetailCache.size > SESSION_DETAIL_CACHE_MAX) {
    const oldest = sessionDetailCache.keys().next().value;
    if (oldest === undefined) break;
    sessionDetailCache.delete(oldest);
  }
}

// 按完整项目统计作用域缓存今日用量：切换回已查询过的项目时先显示缓存，后台再刷新。
// 请求和缓存都使用 todayUsageScopeKey，避免把其它项目的统计结果串到当前面板。
const todayProjectStatsCache = new Map<string, TodayProjectStats>();
const todayProjectStatsInFlight = new Map<string, Promise<TodayProjectStats | null>>();

const ROLE_COLORS: Record<string, string> = {
  user: TERM.green,
  assistant: TERM.blue,
  tool: TERM.yellow,
};

// 未绑定 hook 会话时喂给 4 张会话级卡片的空数据（全 0 Token、无模型），复用同一引用
const EMPTY_TOKEN_STATS = calculateTokenStats(null);

// 来源徽章配色：claude 黄 / codex 青，与终端 Tab 的 CLI 区分一致
// 从终端会话的启动命令/标题推断该终端运行的 CLI（项目设置中配置的 cli_tool 会进入两者）
function inferHistorySource(haystack: string): HistorySource | null {
  const lower = haystack.toLowerCase();
  if (/\bcodex\b/.test(lower)) return "codex";
  if (/\bclaude\b/.test(lower)) return "claude";
  if (/\bopencode\b/.test(lower)) return "opencode";
  if (/\bgrok\b/.test(lower)) return "grok";
  if (/\bkimi\b/.test(lower)) return "kimi";
  if (/(?:^|\s)pi(?:\s|$)/.test(lower) || /\bpi[-_ ]?agent\b/.test(lower)) return "pi";
  return null;
}

function formatStatsShellLabel(value: string | null | undefined): string {
  const trimmed = value?.trim();
  if (!trimmed) return "默认 Shell";
  const normalized = trimmed.toLowerCase();
  if (normalized === "powershell" || normalized === "powershell.exe") return "PowerShell";
  if (normalized === "pwsh" || normalized === "pwsh.exe") return "PowerShell 7";
  if (normalized === "cmd") return "CMD";
  if (normalized === "wsl") return "WSL";
  if (normalized === "gitbash" || normalized === "git-bash" || normalized === "git bash") return "Git Bash";
  if (normalized === "bash") return "Bash";
  if (normalized === "zsh") return "Zsh";
  if (normalized === "fish") return "Fish";
  if (normalized === "sh") return "sh";
  return trimmed;
}

function countPatchLines(patch: string): { additions: number; deletions: number } {
  let additions = 0;
  let deletions = 0;
  for (const line of patch.split("\n")) {
    if (line.startsWith("+") && !line.startsWith("+++")) additions += 1;
    if (line.startsWith("-") && !line.startsWith("---")) deletions += 1;
  }
  return { additions, deletions };
}

function buildFallbackFileChanges(session: HistorySessionDetail | null): HistoryFileChangeSummary[] {
  if (!session) return [];
  const groups = new Map<string, HistoryFileChangeSummary>();
  for (const block of parseDiffBlocksFromMessages(session.messages)) {
    const changes = countPatchLines(block.patch);
    const operation = {
      source: "patch",
      tool_name: null,
      file_path: block.filePath,
      old_text: null,
      new_text: null,
      patch: block.patch,
      additions: changes.additions,
      deletions: changes.deletions,
      message_index: block.messageIndex,
      operation_group_index: block.messageIndex,
      timestamp: block.timestamp,
    };
    const current = groups.get(block.filePath) ?? {
      file_path: block.filePath,
      status: "M",
      additions: 0,
      deletions: 0,
      latest_message_index: block.messageIndex,
      latest_operation_group_index: block.messageIndex,
      latest_timestamp: block.timestamp,
      operations: [],
    };
    current.additions += changes.additions;
    current.deletions += changes.deletions;
    if ((block.messageIndex ?? -1) >= (current.latest_message_index ?? -1)) {
      current.latest_message_index = block.messageIndex;
      current.latest_operation_group_index = block.messageIndex;
      current.latest_timestamp = block.timestamp;
    }
    current.operations.push(operation);
    groups.set(block.filePath, current);
  }
  return Array.from(groups.values());
}

function selectLatestFileChanges(fileChanges: HistoryFileChangeSummary[]): HistoryFileChangeSummary[] {
  return fileChanges.flatMap((item) => {
    if (item.file_path.trim().toLowerCase() === "unknown-file") return [];

    const latestGroupIndex = item.latest_operation_group_index ?? -1;
    const latestMessageIndex = item.latest_message_index ?? -1;
    const operations = item.operations.filter((operation) => {
      if (latestGroupIndex >= 0) {
        return (operation.operation_group_index ?? -1) === latestGroupIndex;
      }
      if (latestMessageIndex >= 0) {
        return (operation.message_index ?? -1) === latestMessageIndex;
      }
      return true;
    });
    if (operations.length === 0) return [];

    const latestOperation = operations[operations.length - 1];
    return [{
      ...item,
      additions: operations.reduce((sum, operation) => sum + operation.additions, 0),
      deletions: operations.reduce((sum, operation) => sum + operation.deletions, 0),
      latest_message_index: latestOperation.message_index ?? item.latest_message_index ?? null,
      latest_operation_group_index: latestOperation.operation_group_index ?? item.latest_operation_group_index ?? null,
      latest_timestamp: latestOperation.timestamp ?? item.latest_timestamp ?? null,
      operations,
    }];
  }).sort((left, right) => {
    const groupDiff = (right.latest_operation_group_index ?? -1) - (left.latest_operation_group_index ?? -1);
    if (groupDiff !== 0) return groupDiff;
    const messageDiff = (right.latest_message_index ?? -1) - (left.latest_message_index ?? -1);
    if (messageDiff !== 0) return messageDiff;
    return (right.latest_timestamp ?? "").localeCompare(left.latest_timestamp ?? "");
  }).slice(0, 3);
}

function buildLatestChangesSummary(session: HistorySessionDetail | null): LatestChangesCardData | null {
  if (!session) return null;
  const fileChanges = session.file_changes?.length ? session.file_changes : buildFallbackFileChanges(session);
  const latestFiles = selectLatestFileChanges(fileChanges);
  if (latestFiles.length === 0) return null;
  return {
    fileCount: latestFiles.length,
    additions: latestFiles.reduce((sum, item) => sum + item.additions, 0),
    deletions: latestFiles.reduce((sum, item) => sum + item.deletions, 0),
    files: latestFiles,
  };
}

function buildLatestChangeDiffText(fileChange: HistoryFileChangeSummary): string {
  return fileChange.operations
    .map((operation) =>
      operation.patch ||
      createPatch(fileChange.file_path, operation.old_text ?? "", operation.new_text ?? "", "", "")
    )
    .filter(Boolean)
    .join("\n");
}

/**
 * A6+A7: 统一定时器调度 - 实时查询项目当前 git 分支
 * 初始值为会话静态分支，避免首屏闪烁；轮询由外部统一调度
 */
function useCurrentGitBranch(
  projectPath: string | null,
  enabled: boolean,
  initialBranch: string | null,
  pollTrigger: number
): string | null {
  const [branch, setBranch] = useState<string | null>(initialBranch);
  const lastPathRef = useRef<string | null>(null);

  useEffect(() => {
    if (!enabled || !projectPath) {
      setBranch(initialBranch);
      lastPathRef.current = null;
      return;
    }

    // 路径变化时立即重置为初始分支，避免显示上一个项目的分支
    if (lastPathRef.current !== projectPath) {
      lastPathRef.current = projectPath;
      setBranch(initialBranch);
    }

    let cancelled = false;

    const fetchBranch = async () => {
      try {
        const result = await invoke<string | null>("get_current_git_branch", { path: projectPath });
        if (!cancelled) {
          setBranch(result);
        }
      } catch (error) {
        if (!cancelled) {
          setBranch(initialBranch);
        }
      }
    };

    void fetchBranch();

    return () => {
      cancelled = true;
    };
  }, [projectPath, enabled, initialBranch, pollTrigger]);

  return branch;
}

function SessionInfoCard({ session, statsSession, projectName, projectPath, currentBranch, shell, sessionId, worktree, onSaveToSidebar, canSaveToSidebar, canOpenFolder = true }: {
  session: HistorySessionDetail;
  statsSession: HistorySessionDetail | null;
  projectName: string;
  projectPath: string;
  currentBranch: string | null;
  shell: string;
  sessionId: string | null;
  worktree: WorktreeRecord | null;
  onSaveToSidebar?: () => void;
  canSaveToSidebar?: boolean;
  canOpenFolder?: boolean;
}) {
  const { t } = useI18n();
  // 统计数据（消息/时长/角色分布）只认 hook 绑定的会话，未绑定时置空；
  // 元信息（项目/路径/分支/来源）来自当前终端，始终用 session 展示
  const roleCounts = useMemo(() => {
    // stats 视图轮询的消息已被裁剪，优先用后端预计算的角色分布。
    const precomputed = statsSession?.message_role_counts;
    if (precomputed) return { ...precomputed };
    const counts: Record<string, number> = { user: 0, assistant: 0, tool: 0 };
    for (const msg of statsSession?.messages ?? []) {
      const key = msg.role in counts ? msg.role : "tool";
      counts[key] += 1;
    }
    return counts;
  }, [statsSession]);

  const duration = statsSession
    ? formatDuration(statsSession.updated_at - statsSession.created_at)
    : "—";
  const messageCount = statsSession?.message_role_counts
    ? roleCounts.user + roleCounts.assistant + roleCounts.tool
    : statsSession?.messages.length ?? 0;
  // 实时统计面板优先显示当前实时分支，回退到会话记录的静态分支
  const branch = currentBranch ?? session.branch ?? "—";
  const sessionIdTitle = sessionId ? `${sessionId}\n\n${t("termStats.copySessionIdHint")}` : undefined;

  // 双击打开项目文件夹
  const handleOpenFolder = useCallback(() => {
    if (!canOpenFolder) return;
    void invoke("open_folder_in_explorer", { path: projectPath }).catch((err) => {
      debugConsoleError("Failed to open folder:", err);
    });
  }, [canOpenFolder, projectPath]);

  const handleCopySessionId = useCallback(() => {
    if (!sessionId) return;
    void navigator.clipboard
      .writeText(sessionId)
      .then(() => toast.success(t("termStats.copySessionIdSuccess")))
      .catch((err) => toast.error(t("termStats.copySessionIdFailed"), { description: String(err) }));
  }, [sessionId, t]);

  return (
    <StatCard
      icon={<FolderGit2 size={13} />}
      iconColor={TERM.cyan}
      title={t("termStats.session")}
      headerRight={
        <SourcePill source={session.source} />
      }
    >
      <Row icon={<FolderGit2 size={10} />} label={t("termStats.project")} value={projectName} title={projectName} />
      <Row
        icon={<FolderOpen size={10} />}
        label={t("termStats.path")}
        value={truncatePath(projectPath, 3)}
        color={TERM.dim}
        title={canOpenFolder ? `${projectPath}\n\n${t("termStats.openFolderHint")}` : projectPath}
        onDoubleClick={canOpenFolder ? handleOpenFolder : undefined}
      />
      {worktree && (
        <Row
          icon={<GitBranch size={10} />}
          label={t("worktree.settings.title")}
          value={worktree.name}
          color={TERM.magenta}
          title={`${worktree.branch}\n${worktree.path}`}
        />
      )}
      <Row icon={<TerminalSquare size={10} strokeWidth={1.7} />} label={t("termStats.shell")} value={shell} color={TERM.cyan} title={shell} />
      <div className="flex items-baseline justify-between gap-2 text-[11px] leading-5">
        <span className="flex shrink-0 items-center gap-1" style={{ color: TERM.dim }}>
          <Copy size={10} />
          {t("termStats.sessionId")}
        </span>
        <span className="flex min-w-0 items-center gap-1">
          <span
            className="truncate text-right cursor-pointer hover:underline"
            style={{ color: TERM.fg }}
            title={sessionIdTitle}
            onDoubleClick={handleCopySessionId}
          >
            {sessionId ?? "—"}
          </span>
          {onSaveToSidebar && (
            <button
              type="button"
              onClick={onSaveToSidebar}
              disabled={!canSaveToSidebar}
              className="ui-focus-ring shrink-0 rounded p-0.5 disabled:cursor-not-allowed disabled:opacity-40"
              style={{ color: TERM.cyan }}
              title={t("terminal.tab.saveToSidebar")}
              aria-label={t("terminal.tab.saveToSidebar")}
            >
              <Save size={11} />
            </button>
          )}
        </span>
      </div>
      <div className="flex items-baseline justify-between gap-2 text-[11px] leading-5">
        <span className="flex shrink-0 items-center gap-1" style={{ color: TERM.dim }}>
          <GitBranch size={10} />
          {t("termStats.branch")}
        </span>
        <span className="truncate text-right" style={{ color: TERM.magenta }} title={branch}>
          {branch}
        </span>
      </div>

      <div className="mt-2 grid grid-cols-2 gap-1.5">
        <StatChip dotColor={TERM.cyan} label={t("termStats.messageCount")} value={!statsSession && session.source === "antigravity" ? "—" : String(messageCount)} />
        <StatChip dotColor={TERM.green} label={t("termStats.duration")} value={duration} />
      </div>

      {(statsSession || session.source !== "antigravity") && <div className="mt-2">
        <SegmentedBar
          parts={[
            { value: roleCounts.user, color: ROLE_COLORS.user, label: t("termStats.user") },
            { value: roleCounts.assistant, color: ROLE_COLORS.assistant, label: t("termStats.assistant") },
            { value: roleCounts.tool, color: ROLE_COLORS.tool, label: t("termStats.tool") },
          ]}
        />
        <div className="mt-1 flex gap-3 text-[10px]" style={{ color: TERM.dim }}>
          <span className="flex items-center gap-1">
            <span className="h-1.5 w-1.5 rounded-full" style={{ backgroundColor: ROLE_COLORS.user }} />
            {t("termStats.user")} {roleCounts.user}
          </span>
          <span className="flex items-center gap-1">
            <span className="h-1.5 w-1.5 rounded-full" style={{ backgroundColor: ROLE_COLORS.assistant }} />
            {t("termStats.assistant")} {roleCounts.assistant}
          </span>
          <span className="flex items-center gap-1">
            <span className="h-1.5 w-1.5 rounded-full" style={{ backgroundColor: ROLE_COLORS.tool }} />
            {t("termStats.tool")} {roleCounts.tool}
          </span>
        </div>
      </div>}
    </StatCard>
  );
}

export function TerminalStatsPanel({ activeSessionId, open, visible = true, embedded = false }: TerminalStatsPanelProps) {
  const { t } = useI18n();
  const screenshotRef = useRef<HTMLElement>(null);
  const { canSave, saveSession, saveSessionDialog } = useSaveSessionToSidebar();
  const terminalStatsCardVisibility = useSettingsStore((state) => state.terminalStatsCardVisibility);
  const terminalStatsCardOrder = useSettingsStore((state) => state.terminalStatsCardOrder);
  const terminalSessions = useTerminalStore((state) => state.sessions);
  const statsPanelRefreshSeq = useTerminalStore((state) => state.statsPanelRefreshSeq);
  const projects = useProjectStore((state) => state.projects);
  const worktrees = useWorktreeStore((state) => state.worktrees);

  const [loadedSession, setLatestSession] = useState<HistorySessionDetail | null>(null);
  const [todayStatsState, setTodayStatsState] = useState<{
    scopeKey: string;
    value: TodayProjectStats | null;
  } | null>(null);
  const [updatedAt, setUpdatedAt] = useState<number | null>(null);
  const [, setNowTick] = useState(0);
  const [refreshSeq, setRefreshSeq] = useState(0);
  const [pollTrigger, setPollTrigger] = useState(0); // A6: 统一轮询触发器
  const [diffFileChange, setDiffFileChange] = useState<HistoryFileChangeSummary | null>(null);
  const latestRef = useRef<LatestProjectSessionDetail | null>(null);
  const lastPathRef = useRef<string | null>(null);
  const sessionLoadInFlightRef = useRef(new Set<string>());
  const remoteHistoryContextRef = useRef<SshAgentHistoryContext | null>(null);
  const wasPanelActiveRef = useRef(false);
  const freshDetailRef = useRef(false);

  const terminalSession = useMemo(
    () => terminalSessions.find((session) => session.id === activeSessionId) ?? null,
    [terminalSessions, activeSessionId]
  );

  const project = useMemo(
    () => projects.find((item) => item.id === terminalSession?.projectId) ?? null,
    [projects, terminalSession?.projectId]
  );

  // Worktree tabs must query history/Git by the isolated checkout path.
  const activeWorktree = terminalSession?.worktreeId
    ? worktrees.find((worktree) => worktree.id === terminalSession.worktreeId) ?? null
    : null;
  const isSshProject = project?.environment_type === "ssh";
  const terminalProjectPath = resolveTerminalProjectPath(
    terminalSession?.cwd,
    isSshProject ? project?.remote_path : project?.path,
    "unknown"
  );
  const lookupProjectPath = activeWorktree?.path || terminalProjectPath;
  const displayProjectPath = activeWorktree?.path || terminalProjectPath;
  // Issue #137：今日项目用量按「主项目路径 + 该项目下全部 worktree」聚合，避免 worktree 被当成独立目录。
  const todayUsageProjectPaths = useMemo(() => {
    const worktreePaths: string[] = [];
    if (project?.id) {
      for (const worktree of worktrees) {
        if (worktree.project_id !== project.id) continue;
        if (worktree.status === "missing") continue;
        if (worktree.path?.trim()) worktreePaths.push(worktree.path.trim());
      }
    }
    return resolveTodayUsageProjectPaths(project?.path, lookupProjectPath, worktreePaths);
  }, [lookupProjectPath, project?.id, project?.path, worktrees]);

  // 终端运行的 CLI 工具（claude/codex），来自项目设置；推断不出则不过滤
  const isAgy = isAntigravityPty(terminalSession, project);
  const agyRoot = useHistorySourceSettingsStore((state) => state.settings.antigravity?.activeInstance?.locations.configRoot);
  const distro = terminalSession?.wslDistroName?.trim().toLowerCase() || antigravityDistro(lookupProjectPath) || antigravityDistro(project?.path);
  const expectedDistro = terminalSession?.environmentType === "wsl" || terminalSession?.shell === "wsl" || project?.environment_type === "wsl" || distro ? distro : "";
  const sourceFilter = useMemo(
    () => isAgy ? "antigravity" as const :
      inferHistorySource(
        `${terminalSession?.startupCmd ?? ""} ${terminalSession?.title ?? ""} ${project?.cli_tool ?? ""}`
      ),
    [isAgy, terminalSession?.startupCmd, terminalSession?.title, project?.cli_tool]
  );
  const sessionScope = JSON.stringify([activeSessionId, lookupProjectPath, sourceFilter, terminalSession?.cliSessionId, terminalSession?.remoteTranscriptRef, isAgy ? [expectedDistro, agyRoot] : null]);
  const latestSession = lastPathRef.current === sessionScope ? loadedSession : null;
  const todayUsageScope = useMemo(
    () => resolveTodayProjectStatsScope(
      todayUsageProjectPaths,
      [latestSession?.project_key]
    ),
    [latestSession?.project_key, todayUsageProjectPaths]
  );
  const todayUsageScopeKey = useMemo(
    () => todayUsageScope && (!isAgy || (expectedDistro != null && todayUsageScope.projectPaths.length > 0))
      ? JSON.stringify([
          project?.id ?? "",
          sourceFilter ?? "",
          isAgy ? [expectedDistro, agyRoot] : null,
          todayUsageScope.projectKey,
          todayUsageScope.projectPaths,
        ])
      : null,
    [project?.id, sourceFilter, todayUsageScope, isAgy, expectedDistro, agyRoot]
  );
  // 统计结果必须与当前项目作用域一致；切换项目后只读取对应作用域的缓存，避免串显。
  const todayStats = todayStatsState?.scopeKey === todayUsageScopeKey
    ? todayStatsState.value ?? (todayUsageScopeKey ? todayProjectStatsCache.get(todayUsageScopeKey) ?? null : null)
    : (todayUsageScopeKey ? todayProjectStatsCache.get(todayUsageScopeKey) ?? null : null);

  // 「会话级」卡片只认 hook 绑定的当前 CLI 会话；未绑定时保持空态。
  // 「今日项目用量」仍按项目聚合，不受此门控影响。
  const boundCliSessionId = terminalSession?.cliSessionId?.trim() || "";
  const tokensBound = Boolean(boundCliSessionId) && latestSession?.session_id === boundCliSessionId;
  const boundUsageTotal = tokensBound
    ? (latestSession?.usage?.input_tokens ?? 0) +
      (latestSession?.usage?.output_tokens ?? 0) +
      (latestSession?.usage?.cache_read_tokens ?? 0) +
      (latestSession?.usage?.cache_creation_tokens ?? 0)
    : 0;
  // 已识别为 Token 缺失的旧版 agy 记录（已有 assistant 回复但仍为 0 Token），停止快速轮询。
  // stats 视图轮询不带消息正文，优先用后端下发的 has_assistant_message。
  const agyHasUnmeasuredAssistantReply =
    isAgy &&
    tokensBound &&
    boundUsageTotal === 0 &&
    (latestSession?.has_assistant_message ??
      Boolean(latestSession?.messages.some((msg) => msg.role === "assistant")));
  // 已绑定 session 但用量仍为 0：可能 catalog 尚未索引到新文件，进入快速轮询 + 强制刷新。
  const waitingForUsage =
    Boolean(boundCliSessionId) &&
    (!tokensBound || (boundUsageTotal === 0 && !agyHasUnmeasuredAssistantReply));
  // 已识别 CLI 来源但 Hook 尚未绑定 sessionId 时，不查询项目最近会话。
  const waitingForBoundSessionId = Boolean(sourceFilter) && (!boundCliSessionId || (isAgy && expectedDistro === null));
  const waitingForRemoteSessionId = isSshProject && !terminalSession?.cliSessionId?.trim();
  const panelActive = open && visible;
  const boundSession = tokensBound ? latestSession : null;
  const agentCapabilities = useAgentCapabilities({
    terminalSession,
    project,
    boundSession,
    projectPath: lookupProjectPath,
    active: panelActive,
    enabled: terminalStatsCardVisibility.agentCapabilities,
    refreshSeq: `${refreshSeq}:${statsPanelRefreshSeq}`,
  });
  // 只解析本机与 WSL 的部分 CLI；其余情况给出原因且不发请求。
  const compositionSource = boundSession?.source ?? sourceFilter;
  const compositionNotice: ContextCompositionNotice | null = isSshProject
    ? "ssh"
    : compositionSource && !supportsContextComposition(compositionSource) ? "agent" : boundSession ? null : "waiting";
  const contextComposition = useContextComposition(
    boundSession,
    panelActive && terminalStatsCardVisibility.contextComposition && compositionNotice === null,
    refreshSeq,
  );

  // 首次打开侧栏时再触发一次刷新，避开面板激活与历史源初始化同帧完成导致的空态停留。
  useEffect(() => {
    if (!panelActive) {
      wasPanelActiveRef.current = false;
      return;
    }
    if (wasPanelActiveRef.current) return;
    wasPanelActiveRef.current = true;
    latestRef.current = null;
    setRefreshSeq((prev) => prev + 1);
  }, [panelActive]);

  // A6: 统一定时器调度 - 稳定后 5s；等待用量时 2s，尽快追上落盘的 CLI 会话。
  useEffect(() => {
    if (!panelActive || waitingForBoundSessionId || waitingForRemoteSessionId) return;
    const intervalMs = waitingForUsage ? WAITING_USAGE_POLL_INTERVAL_MS : POLL_INTERVAL_MS;
    const timer = window.setInterval(() => {
      setPollTrigger((prev) => prev + 1);
    }, intervalMs);
    return () => window.clearInterval(timer);
  }, [panelActive, waitingForBoundSessionId, waitingForRemoteSessionId, waitingForUsage]);

  // 会话数据轮询：updated_at 未变化时跳过 jsonl 重解析
  // 多窗口隔离：scopeKey 含 activeSessionId(tabId)，不同终端窗口的数据各自独立缓存与查询
  useEffect(() => {
    if (!panelActive || !lookupProjectPath || waitingForBoundSessionId || waitingForRemoteSessionId) {
      lastPathRef.current = null;
      latestRef.current = null;
      setLatestSession(null);
      return;
    }
    // 切换 Tab（项目路径、CLI 来源、Tab ID 或 cliSessionId 变化）时按作用域换数据：
    // 命中内存缓存则先秒显缓存，无缓存才清空；随后后台刷新校正。
    const scopeKey = sessionScope;
    if (lastPathRef.current !== scopeKey) {
      lastPathRef.current = scopeKey;
      const cached = isAgy ? null : touchSessionDetail(scopeKey) ?? null;
      latestRef.current = cached;
      setLatestSession(cached);
      setUpdatedAt(cached ? Date.now() : null);
    }
    const loadSession = async (initial: boolean) => {
      if (sessionLoadInFlightRef.current.has(scopeKey)) return;
      sessionLoadInFlightRef.current.add(scopeKey);
      const freshDetail = !isSshProject && freshDetailRef.current;
      freshDetailRef.current = false;
      const current = latestRef.current;
      let result: LatestProjectSessionDetail | "unchanged" | null;
      try {
        if (isSshProject && project) {
          if (remoteHistoryContextRef.current?.launch.projectId !== project.id) {
            remoteHistoryContextRef.current = await buildSshAgentHistoryContext(project);
          }
          const remote = await fetchRemoteLatestProjectSessionDetail(
            remoteHistoryContextRef.current,
            current ? { filePath: current.file_path, updatedAt: current.updated_at } : undefined,
            terminalSession?.cliSessionId,
            terminalSession?.remoteTranscriptRef,
            "stats",
          );
          remoteHistoryContextRef.current = remote.context;
          result = remote.result;
        } else {
          remoteHistoryContextRef.current = null;
          result = await fetchLatestProjectSessionDetail(
            lookupProjectPath,
            current?.summaryPollKey,
            sourceFilter,
            terminalSession?.cliSessionId,
            {
              boundAntigravityDistro: expectedDistro,
              forceCatalogRefresh: !isAgy && (waitingForUsage || freshDetail),
              freshDetail,
              aggregateSubtasks: !isAgy,
              // 轮询只取统计字段；消息正文由回放面板按需加载，避免每轮 IPC 传输数 MB。
              view: "stats",
            }
          );
        }
      } catch {
        result = !isAgy && current ? "unchanged" : null;
      }
      sessionLoadInFlightRef.current.delete(scopeKey);
      if (lastPathRef.current !== scopeKey) return;
      if (result !== "unchanged") {
        // 查找 miss 时不要清掉已有可用数据，避免侧栏 Token 卡片「闪一下归零再回来」。
        if (!isAgy && result === null && latestRef.current) {
          return;
        }
        latestRef.current = result;
        setLatestSession(result);
        setUpdatedAt(Date.now());
        if (result && !isAgy) storeSessionDetail(scopeKey, result);
      }
      if (initial) {
        if (updatedAt === null) setUpdatedAt(Date.now());
      }
    };

    void loadSession(true);
    // activeSessionId 入依赖：切换 Tab 时立即重新核对当前绑定会话（unchanged 时开销仅一次列表查询）
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [expectedDistro, isAgy, sessionScope, activeSessionId, displayProjectPath, isSshProject, lookupProjectPath, panelActive, pollTrigger, project, project?.path, refreshSeq, sourceFilter, statsPanelRefreshSeq, terminalSession?.cliSessionId, terminalSession?.cwd, terminalSession?.projectId, terminalSession?.remoteTranscriptRef, waitingForBoundSessionId, waitingForRemoteSessionId, waitingForUsage]);

  // 今日项目用量：会话数据变化时同步刷新（与终端 CLI 来源保持一致）
  // Issue #137：聚合主项目 + worktree 路径，主仓库 Tab 与 worktree Tab 看到同一套「今日项目」合计。
  useEffect(() => {
    if (!panelActive || !todayUsageScope || !todayUsageScopeKey) {
      setTodayStatsState(null);
      return;
    }
    if (isSshProject) {
      setTodayStatsState(null);
      return;
    }
    let cancelled = false;
    const cached = todayProjectStatsCache.get(todayUsageScopeKey);
    setTodayStatsState({ scopeKey: todayUsageScopeKey, value: cached ?? null });
    const loadTodayStats = async () => {
      let request = todayProjectStatsInFlight.get(todayUsageScopeKey);
      if (!request) {
        request = fetchTodayProjectStatsMerged(
          todayUsageScope.projectKey,
          sourceFilter,
          todayUsageScope.projectPaths,
          isAgy ? expectedDistro : undefined
        )
          .then((result) => {
            if (result) todayProjectStatsCache.set(todayUsageScopeKey, result);
            return result;
          })
          .catch(() => null)
          .finally(() => {
            if (todayProjectStatsInFlight.get(todayUsageScopeKey) === request) {
              todayProjectStatsInFlight.delete(todayUsageScopeKey);
            }
          });
        todayProjectStatsInFlight.set(todayUsageScopeKey, request);
      }
      const result = await request;
      if (!cancelled) {
        // 刷新失败时保留当前作用域的旧缓存，避免慢查询/瞬时错误造成空白。
        setTodayStatsState({
          scopeKey: todayUsageScopeKey,
          value: result ?? todayProjectStatsCache.get(todayUsageScopeKey) ?? null,
        });
      }
    };
    void loadTodayStats();
    return () => {
      cancelled = true;
    };
  }, [isSshProject, latestSession?.updated_at, latestSession?.file_size, panelActive, project, sourceFilter, todayUsageScope, todayUsageScopeKey]);

  // 空闲时数据轮询返回 unchanged 不会触发重渲染，需独立 tick 让头部相对时间文案随时间走字
  useEffect(() => {
    if (!panelActive || updatedAt === null) return;
    const timer = window.setInterval(() => {
      setNowTick((prev) => prev + 1);
    }, TICK_INTERVAL_MS);
    return () => window.clearInterval(timer);
  }, [panelActive, updatedAt]);

  const stats = useMemo(() => calculateTokenStats(latestSession), [latestSession]);

  const handleRefresh = useCallback(() => {
    freshDetailRef.current = true;
    latestRef.current = null;
    setRefreshSeq((prev) => prev + 1);
    void agentCapabilities.refresh();
  }, [agentCapabilities.refresh]);

  // 只有绑定了 cliSessionId 的 Tab 才显示保存按钮；kind 无法解析（非 claude/codex）时按钮 disabled
  const hasBoundCliSessionId = Boolean(terminalSession?.cliSessionId);
  const canSaveToSidebar = terminalSession ? canSave(terminalSession, project) : false;
  const handleSaveToSidebar = useCallback(() => {
    if (!terminalSession) return;
    void saveSession(terminalSession, project);
  }, [saveSession, terminalSession, project]);

  // A7: 实时查询当前项目的 git 分支，初始值为会话静态分支，避免首屏闪烁
  // A6: 通过 pollTrigger 与会话数据轮询共用 5s 节拍
  const currentBranch = useCurrentGitBranch(
    lookupProjectPath,
    panelActive && !isSshProject,
    latestSession?.branch ?? null,
    pollTrigger
  );

  // 未绑定 hook 会话时，会话级卡片照常渲染但数据置空（保留图形骨架）
  const boundStats = tokensBound ? stats : EMPTY_TOKEN_STATS;
  const latestChangesSummary = useMemo(() => buildLatestChangesSummary(boundSession), [boundSession]);
  const diffText = useMemo(
    () => (diffFileChange ? buildLatestChangeDiffText(diffFileChange) : ""),
    [diffFileChange]
  );
  const hasVisibleCard = terminalStatsCardOrder.some((key) => terminalStatsCardVisibility[key]);

  if (!panelActive) return null;

  const projectName = project?.name || latestSession?.project_key || "—";
  const shellLabel = formatStatsShellLabel(terminalSession?.shell ?? project?.shell);

  const emptyDisplaySession: HistorySessionDetail | null =
    !latestSession && sourceFilter && displayProjectPath
      ? {
          session_id: terminalSession?.cliSessionId ?? "—",
          source: sourceFilter,
          project_key: projectName || displayProjectPath,
          title: projectName || displayProjectPath,
          file_path: "",
          cwd: displayProjectPath,
          created_at: Date.now(),
          updated_at: Date.now(),
          message_count: 0,
          branch: null,
          messages: [],
          tool_events: [],
          file_changes: [],
        }
      : null;
  const displaySession = latestSession ?? emptyDisplaySession;

  const renderStatsCard = (cardKey: TerminalStatsCardKey) => {
    if (!terminalStatsCardVisibility[cardKey]) return null;
    const session = displaySession;
    const resolvedProjectPath = displayProjectPath;
    if (!session || !resolvedProjectPath) return null;

    switch (cardKey) {
      case "session":
        return (
          <SessionInfoCard
            key={cardKey}
            session={session}
            statsSession={boundSession}
            projectName={projectName || "—"}
            projectPath={resolvedProjectPath}
            currentBranch={currentBranch}
            shell={shellLabel || "—"}
            // 只展示本终端 Hook 绑定的会话；未绑定时回退的「项目最近会话」可能属于其他终端，不能冒充本终端 ID。
            sessionId={boundCliSessionId || null}
            worktree={activeWorktree}
            onSaveToSidebar={hasBoundCliSessionId ? handleSaveToSidebar : undefined}
            canSaveToSidebar={canSaveToSidebar}
            canOpenFolder={!isSshProject}
          />
        );
      case "tokenUsage":
        return <TokenUsageCard key={cardKey} stats={boundStats} />;
      case "tokenTrend":
        return <TrendCard key={cardKey} session={boundSession} />;
      case "modelContext":
        return (
          <ModelContextCard
            key={cardKey}
            stats={boundStats}
            session={boundSession}
            displayModel={boundSession?.usage?.current_model ?? boundStats.dominantModel}
            exactContextLimit={boundSession?.usage?.context_window ?? null}
            reasoningEffort={terminalSession?.cliReasoningEffort ?? null}
          />
        );
      case "contextComposition":
        return (
          <ContextCompositionCard
            key={cardKey}
            composition={contextComposition.composition}
            failed={contextComposition.failed}
            notice={compositionNotice}
          />
        );
      case "tools":
        return <ToolsCard key={cardKey} session={boundSession} scrollableDetails />;
      case "agentCapabilities":
        return (
          <AgentCapabilitiesCard
            key={cardKey}
            agent={agentCapabilities.agent}
            environment={agentCapabilities.environment}
            cliSessionId={agentCapabilities.cliSessionId}
            snapshot={agentCapabilities.snapshot}
            loading={agentCapabilities.loading}
            probing={agentCapabilities.probing}
            errorCode={agentCapabilities.errorCode}
            openCodeHookStatus={agentCapabilities.openCodeHookStatus}
            openCodeHookLoading={agentCapabilities.openCodeHookLoading}
            openCodeHookError={agentCapabilities.openCodeHookError}
            onInstallOpenCodeHook={agentCapabilities.installOpenCodeHook}
            onRefresh={agentCapabilities.refresh}
            onProbe={agentCapabilities.probe}
          />
        );
      case "latestChanges":
        return (
          <LatestChangesCard
            key={cardKey}
            summary={latestChangesSummary}
            onOpenDiff={(fileChange) => setDiffFileChange(fileChange)}
          />
        );
      case "todayUsage":
        return <TodayUsageCard key={cardKey} stats={todayStats} loading={false} />;
    }
  };

  const containerClassName = embedded
    ? "flex h-full min-h-0 flex-col overflow-hidden font-mono"
    : "relative z-[1] flex w-[188px] shrink-0 flex-col overflow-hidden border-l border-border font-mono";
  const Container = embedded ? "div" : "aside";
  const containerStyle = {
    backgroundColor: TERM.bg,
    ...TERMINAL_PANEL_SCROLLBAR_STYLE,
  };

  return (
    <Container
      ref={(node: HTMLElement | null) => { screenshotRef.current = node; }}
      className={containerClassName}
      style={containerStyle}
    >
      <TerminalPanelHeader
        icon={<LiveDot />}
        accent={TERM.cyan}
        title={t("termStats.live")}
        titleAccessory={sourceFilter ? <SourcePill source={sourceFilter} /> : undefined}
        actions={(
          <>
            <span className="text-[10px]" style={{ color: TERM.dim }}>
          {updatedAt && <span>{formatRelativeTime(updatedAt)}</span>}
            </span>
          <StatsScreenshotButton targetRef={screenshotRef} />
          <button
            data-stats-screenshot-exclude
            onClick={handleRefresh}
            className="ui-focus-ring rounded p-0.5"
            style={{ color: TERM.cyan }}
            title={t("termStats.refresh")}
            aria-label={t("termStats.refresh")}
          >
            <RefreshCw size={11} />
          </button>
          </>
        )}
      />

      <div data-stats-screenshot-scroll className="ui-thin-scroll ui-autohide-scroll flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto p-2">
        {!displayProjectPath ? (
          <EmptyHint text={t("termStats.noProject")} />
        ) : !displaySession ? (
          <EmptyHint text={t("termStats.noSessionRecord", { source: sourceFilter ?? "CLI" })} />
        ) : !hasVisibleCard ? (
          <EmptyHint text={t("termStats.noVisibleCards")} />
        ) : (
          <>
            {agyHasUnmeasuredAssistantReply && (
              <div className="px-2 py-1 text-[11px] text-text-muted">
                {t(agyPanelNotice(boundCliSessionId, true))}
              </div>
            )}
            {terminalStatsCardOrder.map(renderStatsCard)}
          </>
        )}
      </div>
      {diffFileChange && displayProjectPath && (
        <DiffViewerModal
          open={Boolean(diffFileChange)}
          projectPath={displayProjectPath}
          filePath={diffFileChange.file_path}
          fileName={diffFileChange.file_path.split(/[\\/]/).pop() || diffFileChange.file_path}
          status={diffFileChange.status}
          diffText={diffText}
          onClose={() => setDiffFileChange(null)}
        />
      )}
      {saveSessionDialog}
    </Container>
  );
}
