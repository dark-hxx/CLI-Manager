import { useEffect, useState, type ReactNode } from "react";
import {
  AlertCircle,
  AlertTriangle,
  BookOpen,
  Check,
  Download,
  ExternalLink,
  Github,
  Info,
  RefreshCw,
  RotateCw,
  UserRound,
} from "lucide-react";
import { SettingsGlyph } from "./SettingsIcons";
import { SettingsSection } from "./SettingsPrimitives";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useTerminalStore } from "../../terminal/state";
import { useUpdateStore } from "../api/updateStore";
import { MarkdownContent } from "../../../shared/ui/MarkdownContent";
import { pickByLanguage, useI18n } from "../../../shared/i18n/index";
import { debugConsoleError } from "../../../shared/platform/debugConsole";

const REPOSITORY_URL = "https://github.com/dark-hxx/CLI-Manager";
const MANUAL_URL = `${REPOSITORY_URL}/blob/master/docs/%E5%8A%9F%E8%83%BD%E6%B8%85%E5%8D%95.md`;
const AUTHOR_URL = "https://github.com/dark-hxx";
const AUR_PACKAGE_URL = "https://aur.archlinux.org/packages/cli-manager-bin";

const PROJECT_HIGHLIGHTS = [
  { zh: "多项目 PTY 终端管理", en: "Multi-project PTY terminal management" },
  { zh: "Claude Code / Codex CLI 集成", en: "Claude Code / Codex CLI integration" },
  { zh: "历史会话 Diff 与用量分析", en: "History Diff and usage analysis" },
  { zh: "供应商切换与 WebDAV 同步", en: "Provider switching and WebDAV sync" },
];

interface ExternalLinkItemProps {
  icon: ReactNode;
  title: string;
  description: string;
  url: string;
}

async function openExternalUrl(url: string): Promise<void> {
  try {
    await openUrl(url);
  } catch (e) {
    debugConsoleError("Failed to open URL:", e);
  }
}

function ExternalLinkItem({ icon, title, description, url }: ExternalLinkItemProps) {
  return (
    <button
      type="button"
      onClick={() => void openExternalUrl(url)}
      className="settings-about-link ui-focus-ring"
    >
      <span className="settings-row-icon">
        {icon}
      </span>
      <span className="min-w-0 flex-1">
        <span className="flex items-center gap-1.5 text-[13px] font-semibold text-on-surface">
          {title}
          <ExternalLink className="h-3.5 w-3.5 text-on-surface-variant" />
        </span>
        <span className="mt-0.5 block text-xs leading-5 text-on-surface-variant">{description}</span>
      </span>
    </button>
  );
}

export function AboutSection() {
  const { language, t } = useI18n();
  const text = (zh: string, en: string) => pickByLanguage(language, zh, en);
  const {
    currentVersion,
    distribution,
    checking,
    updateAvailable,
    updateInfo,
    downloading,
    downloadProgress,
    downloadTotalBytes,
    downloadedBytes,
    readyToInstall,
    installing,
    lastCheckedAt,
    error,
    releaseFallbackUrl,
    fetchVersion,
    checkUpdate,
    downloadUpdate,
    installAndRelaunch,
    reset,
  } = useUpdateStore();
  const activeTerminalCount = useTerminalStore((state) =>
    state.sessions.filter((session) => {
      const status = state.sessionStatuses[session.id];
      return status !== "exited" && status !== "error";
    }).length
  );
  const [installConfirmVisible, setInstallConfirmVisible] = useState(false);

  useEffect(() => {
    if (!currentVersion) {
      fetchVersion();
    }
  }, [currentVersion, fetchVersion]);

  useEffect(() => {
    if (!readyToInstall) {
      setInstallConfirmVisible(false);
    }
  }, [readyToInstall, updateInfo?.version]);

  const handleCheckUpdate = () => {
    if (!currentVersion || distribution === "aur" || checking || downloading || installing) return;
    setInstallConfirmVisible(false);
    checkUpdate();
  };

  const handleDownloadUpdate = async () => {
    if (downloading || installing) return;
    const downloaded = await downloadUpdate();
    if (downloaded) {
      setInstallConfirmVisible(true);
    }
  };

  const handleOpenReleaseFallback = () => {
    void openExternalUrl(distribution === "aur" ? AUR_PACKAGE_URL : updateInfo?.downloadUrl ?? releaseFallbackUrl);
  };

  const handleConfirmInstall = () => {
    if (installing) return;
    installAndRelaunch();
  };

  const formatDate = (dateStr: string) => {
    if (!dateStr) return "";
    try {
      return new Date(dateStr).toLocaleDateString(language, {
        year: "numeric",
        month: "long",
        day: "numeric",
      });
    } catch {
      return dateStr;
    }
  };

  const formatBytes = (value: number | null) => {
    if (!value || value <= 0) return "";
    const units = ["B", "KB", "MB", "GB"];
    let size = value;
    let unitIndex = 0;
    while (size >= 1024 && unitIndex < units.length - 1) {
      size /= 1024;
      unitIndex += 1;
    }
    return `${size.toFixed(unitIndex === 0 ? 0 : 1)} ${units[unitIndex]}`;
  };

  const canDownload = distribution === "standalone" && updateAvailable && updateInfo && !downloading && !readyToInstall && !installing;
  const showLatest = distribution !== "aur" && Boolean(lastCheckedAt && !checking && !error && !updateAvailable);
  const progressLabel = downloadTotalBytes
    ? `${downloadProgress}%（${formatBytes(downloadedBytes)} / ${formatBytes(downloadTotalBytes)}）`
    : downloadProgress > 0
      ? `${downloadProgress}%`
      : text("正在下载...", "Downloading...");

  return (
    <div className="space-y-5">
      <section className="ui-surface-card p-4">
        <div className="flex items-start gap-3.5">
          <span className="settings-about-hero-icon">
            <Info className="h-4.5 w-4.5" />
          </span>
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="text-sm font-semibold text-on-surface">CLI-Manager</div>
              <span className="settings-about-chip font-mono text-[11px] font-medium text-on-surface">
                V{currentVersion || "---"}
              </span>
            </div>
            <p className="mt-1.5 max-w-3xl text-xs leading-6 text-on-surface-variant">
              {text(
                "CLI-Manager 是面向 Claude Code / Codex CLI 的跨平台 AI CLI 增强工作台，用于集中管理多项目终端、会话历史、Diff 回看、用量分析、供应商切换和配置同步。",
                "CLI-Manager is a cross-platform AI CLI workspace for Claude Code and Codex CLI, covering multi-project terminals, session history, Diff review, usage analysis, provider switching, and configuration sync."
              )}
            </p>
            <div className="mt-3 flex flex-wrap gap-1.5">
              {PROJECT_HIGHLIGHTS.map((item) => (
                <span key={item.zh} className="settings-about-chip">
                  {pickByLanguage(language, item.zh, item.en)}
                </span>
              ))}
            </div>
          </div>
        </div>
      </section>

      <SettingsSection
        title={text("应用更新", "App Updates")}
        actions={
          <span className="settings-about-chip font-mono text-[11px] font-medium text-on-surface">
            V{currentVersion || "---"}
          </span>
        }
      >
        <div className="space-y-3 py-3">
          {distribution === "portable" && (
            <div className="settings-subpanel flex items-start gap-2 text-xs text-on-surface-variant">
              <Info className="mt-0.5 h-3.5 w-3.5 shrink-0 text-primary" />
              <span>{t("app.update.portableManaged")}</span>
            </div>
          )}

          {distribution === "aur" ? (
            <div className="settings-subpanel flex flex-wrap items-center gap-3">
              <div className="flex min-w-0 flex-1 items-start gap-2 text-xs text-on-surface-variant">
                <Info className="mt-0.5 h-3.5 w-3.5 shrink-0 text-primary" />
                <span>{t("app.update.aurManaged")}</span>
              </div>
              <button
                type="button"
                onClick={handleOpenReleaseFallback}
                className="ui-interactive ui-focus-ring inline-flex h-8 items-center gap-1.5 rounded-[7px] border border-[var(--settings-line)] bg-[var(--settings-control-bg)] px-3 text-xs font-medium text-on-surface transition-colors hover:bg-[var(--settings-hover)]"
              >
                <ExternalLink className="h-3.5 w-3.5" />
                {t("app.update.viewAurPackage")}
              </button>
            </div>
          ) : (
            <div className="flex flex-wrap items-center gap-3">
              <button
                type="button"
                onClick={handleCheckUpdate}
                disabled={!currentVersion || checking || downloading || installing}
                className="ui-interactive ui-focus-ring inline-flex h-8 items-center gap-1.5 rounded-[7px] border border-[var(--settings-line)] bg-[var(--settings-control-bg)] px-3 text-xs font-medium text-on-surface transition-colors hover:bg-[var(--settings-hover)] disabled:cursor-not-allowed disabled:opacity-60"
                aria-label={checking ? text("检查中", "Checking") : text("检查更新", "Check for Updates")}
              >
                {checking ? (
                  <>
                    <RefreshCw className="h-3.5 w-3.5 animate-spin" />
                    <span>{text("检查中...", "Checking...")}</span>
                  </>
                ) : (
                  <>
                    <RefreshCw className="h-3.5 w-3.5" />
                    <span>{text("检查更新", "Check for Updates")}</span>
                  </>
                )}
              </button>

              {error && (
                <div className="flex flex-wrap items-center gap-1 text-xs text-danger">
                  <AlertCircle className="h-3.5 w-3.5" />
                  <span>{error}</span>
                  <button type="button" onClick={handleCheckUpdate} className="ml-1 underline hover:no-underline">
                    {text("重试", "Retry")}
                  </button>
                  <button type="button" onClick={handleOpenReleaseFallback} className="ml-1 underline hover:no-underline">
                    {text("查看 Release", "View Release")}
                  </button>
                </div>
              )}

              {showLatest && (
                <div className="flex items-center gap-1 text-xs text-success">
                  <Check className="h-3.5 w-3.5" />
                  <span>{text("已是最新版本", "Already up to date")}</span>
                </div>
              )}
            </div>
          )}

          {distribution !== "aur" && updateAvailable && updateInfo && (
            <div className="settings-subpanel border-accent/30">
              <div className="flex items-start justify-between gap-3">
                <div className="flex-1">
                  <div className="flex items-center gap-2">
                    <span className="text-sm font-semibold text-on-surface">V{updateInfo.version}</span>
                    <span className="rounded-full bg-success/15 px-2 py-0.5 text-[11px] font-medium text-success">
                      {text("新版本可用", "New Version Available")}
                    </span>
                  </div>
                  {updateInfo.releaseDate && (
                    <div className="mt-1 text-xs text-on-surface-variant">
                      {text("发布日期：", "Release date: ")}{formatDate(updateInfo.releaseDate)}
                    </div>
                  )}
                </div>
                <div className="flex flex-col items-end gap-2">
                  {canDownload && (
                    <button
                      type="button"
                      onClick={handleDownloadUpdate}
                      className="flex h-8 items-center gap-1.5 rounded-[7px] px-3 text-xs font-medium transition-opacity hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-60"
                      style={{ backgroundColor: "var(--primary)", color: "var(--on-primary)" }}
                    >
                      <Download className="h-3.5 w-3.5" />
                      <span>{text("下载更新", "Download Update")}</span>
                    </button>
                  )}
                  {distribution === "portable" && (
                    <button
                      type="button"
                      onClick={handleOpenReleaseFallback}
                      className="flex h-8 items-center gap-1.5 rounded-[7px] px-3 text-xs font-medium transition-opacity hover:opacity-90"
                      style={{ backgroundColor: "var(--primary)", color: "var(--on-primary)" }}
                    >
                      <Download className="h-3.5 w-3.5" />
                      <span>{t("app.update.downloadPortable")}</span>
                    </button>
                  )}
                  {readyToInstall && !installConfirmVisible && (
                    <button
                      type="button"
                      onClick={() => setInstallConfirmVisible(true)}
                      className="flex h-8 items-center gap-1.5 rounded-[7px] bg-success px-3 text-xs font-medium text-white transition-opacity hover:opacity-90"
                    >
                      <RotateCw className="h-3.5 w-3.5" />
                      <span>{text("安装并重启", "Install and Relaunch")}</span>
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={handleOpenReleaseFallback}
                    className="flex items-center gap-1 text-xs text-on-surface-variant underline hover:no-underline"
                  >
                    <ExternalLink className="h-3 w-3" />
                    <span>{text("查看 Release 页面", "View Release Page")}</span>
                  </button>
                </div>
              </div>

              {downloading && (
                <div className="mt-3 rounded-lg border border-[var(--settings-divider)] bg-[var(--settings-group-bg)] p-3">
                  <div className="mb-2 flex items-center justify-between text-xs text-on-surface-variant">
                    <span>{text("正在下载更新", "Downloading update")}</span>
                    <span>{progressLabel}</span>
                  </div>
                  <div className="h-2 overflow-hidden rounded-full bg-surface-container-highest">
                    <div
                      className="h-full rounded-full bg-accent transition-all"
                      style={{ width: `${downloadProgress}%` }}
                    />
                  </div>
                </div>
              )}

              {readyToInstall && installConfirmVisible && (
                <div className="mt-3 rounded-lg border border-danger/40 bg-danger/10 p-3">
                  <div className="flex items-start gap-2">
                    <AlertTriangle className="mt-0.5 h-4 w-4 flex-none text-danger" />
                    <div className="min-w-0 flex-1">
                      <div className="text-xs font-semibold text-on-surface">{text("确认安装并重启", "Confirm Install and Relaunch")}</div>
                      <div className="mt-1 text-xs text-on-surface-variant">
                        {text("安装更新会关闭并重启 CLI-Manager。", "Installing the update will close and relaunch CLI-Manager.")}
                        {activeTerminalCount > 0
                          ? text(` 当前仍有 ${activeTerminalCount} 个运行中的终端会话，继续操作会中断其中的任务。`, ` ${activeTerminalCount} terminal sessions are still running and will be interrupted.`)
                          : text(" 请确认当前工作已保存。", " Make sure current work is saved.")}
                      </div>
                      <div className="mt-3 flex flex-wrap gap-2">
                        <button
                          type="button"
                          onClick={handleConfirmInstall}
                          disabled={installing}
                          className="h-8 rounded-[7px] bg-danger px-3 text-xs font-medium text-white transition-opacity hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-60"
                        >
                          {installing ? text("正在安装...", "Installing...") : text("确认安装并重启", "Install and Relaunch")}
                        </button>
                        <button
                          type="button"
                          onClick={() => setInstallConfirmVisible(false)}
                          disabled={installing}
                          className="h-8 rounded-[7px] border border-[var(--settings-line)] bg-[var(--settings-control-bg)] px-3 text-xs font-medium text-on-surface transition-colors hover:bg-[var(--settings-hover)] disabled:cursor-not-allowed disabled:opacity-60"
                        >
                          {text("稍后", "Later")}
                        </button>
                      </div>
                    </div>
                  </div>
                </div>
              )}

              {updateInfo.releaseNotes && (
                <div className="mt-3 border-t border-[var(--settings-divider)] pt-3">
                  <div className="mb-1 text-xs font-medium text-on-surface-variant">{text("更新说明", "Release Notes")}</div>
                  <MarkdownContent content={updateInfo.releaseNotes} linkBehavior="open" />
                </div>
              )}

              <button
                type="button"
                onClick={reset}
                disabled={checking || downloading || installing}
                className="mt-3 text-xs text-on-surface-variant underline hover:no-underline disabled:cursor-not-allowed disabled:opacity-60"
              >
                {text("稍后提醒", "Remind Me Later")}
              </button>
            </div>
          )}
        </div>
      </SettingsSection>

      <section className="settings-section">
        <div className="settings-section-heading">
          <h3 className="settings-section-title">{text("项目资源", "Project Resources")}</h3>
        </div>
        <div className="settings-choice-grid">
          <ExternalLinkItem
            icon={<Github className="h-4 w-4" />}
            title={text("Git 开源地址", "Git Repository")}
            description={text("查看源码、提交 Issue 或参与 Pull Request。", "View source code, submit issues, or contribute pull requests.")}
            url={REPOSITORY_URL}
          />
          <ExternalLinkItem
            icon={<SettingsGlyph name="bookOpen" classic={BookOpen} className="h-4 w-4" />}
            title={text("操作手册", "User Manual")}
            description={text("查看功能清单、使用说明和能力边界。", "View feature list, usage notes, and capability boundaries.")}
            url={MANUAL_URL}
          />
        </div>
      </section>

      <SettingsSection title={text("作者信息", "Author")}>
        <div className="flex items-start gap-3 py-3">
          <span className="settings-row-icon">
            <UserRound className="h-4 w-4" />
          </span>
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="text-[13px] font-medium text-on-surface">hxx / dark-hxx</div>
              <button
                type="button"
                onClick={() => void openExternalUrl(AUTHOR_URL)}
                className="ui-interactive ui-focus-ring inline-flex h-7 items-center gap-1.5 rounded-[7px] border border-[var(--settings-line)] bg-[var(--settings-control-bg)] px-2.5 text-xs font-medium text-on-surface transition-colors hover:bg-[var(--settings-hover)]"
              >
                <Github className="h-3.5 w-3.5" />
                <span>{text("查看作者主页", "View Author Profile")}</span>
                <ExternalLink className="h-3 w-3 text-on-surface-variant" />
              </button>
            </div>
            <div className="mt-1 text-xs leading-5 text-on-surface-variant">
              {text("项目长期围绕 AI CLI 工作流、终端体验、历史会话分析和多项目管理持续演进。", "The project continues to evolve around AI CLI workflows, terminal experience, history analytics, and multi-project management.")}
            </div>
          </div>
        </div>
      </SettingsSection>
    </div>
  );
}
