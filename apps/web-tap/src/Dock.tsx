import { ChevronDown, Folder, GitBranch, Keyboard, Maximize2, MessageSquarePlus, Monitor, RefreshCw, Square } from "lucide-react";
import { count } from "./format";
import type { GitState } from "./git";
import type { Translate } from "./i18n";

/**
 * One status row under the composer, grouped cleanly. Only facts the host reports appear;
 * there is no model, usage or limit data in CLI-Manager, so those chips are simply absent.
 */
export function DockStatus({ linkOk, size, webOwned, project, title, git, phone, onToggleSize, onCollapseComposer,
  onReconnect, onFiles, onChanges, t }: {
  linkOk: boolean; size?: string; webOwned?: boolean; project: string; title?: string; git: GitState; phone: boolean;
  onToggleSize?: () => void; onCollapseComposer?: () => void;
  onReconnect: () => void; onFiles: () => void; onChanges: () => void; t: Translate;
}) {
  const summary = git.summary;
  const changed = summary && (summary.added > 0 || summary.deleted > 0);
  const projectLabel = !phone && title && project === title ? t("files") : project;
  return <div className="tap-dock-status">
    {!linkOk && <span className="tap-dock-lost"><i aria-hidden />{t("linkLost")}
      <button type="button" className="tap-text-button" onClick={onReconnect}><RefreshCw size={12} />{t("reconnect")}</button>
    </span>}
    {size && (onToggleSize ? (
      <button type="button" className={`tap-dock-chip is-size${webOwned ? " is-web" : ""}`}
        title={t(webOwned ? "fitWebHint" : "followDesktopHint")} onClick={onToggleSize}>
        {webOwned ? <Maximize2 size={11} /> : <Monitor size={11} />}
        <span className="tap-dock-size">{size}</span>
        {!phone && <small>{t(webOwned ? "fitWeb" : "followDesktop")}</small>}
      </button>
    ) : <span className="tap-dock-size">{size}</span>)}
    {(!phone || !summary?.branch) && <button type="button" className="tap-dock-chip" title={project} onClick={onFiles}>
      <Folder size={13} /><span>{projectLabel}</span>
    </button>}
    {summary?.branch && <button type="button" className="tap-dock-chip is-branch" title={summary.branch} onClick={onChanges}>
      <GitBranch size={13} /><span>{summary.branch}</span>
      {summary.ahead > 0 && <small>↑{summary.ahead}</small>}{summary.behind > 0 && <small>↓{summary.behind}</small>}
    </button>}
    {changed && <button type="button" className="tap-dock-chip is-changes" aria-label={t("changes")} onClick={onChanges}>
      <span className="tap-add">+{count(summary.added)}</span><span className="tap-del">−{count(summary.deleted)}</span>
    </button>}
    {onCollapseComposer && <button type="button" className="tap-dock-chip is-collapse" title={t("collapseComposer")}
      aria-label={t("collapseComposer")} onClick={onCollapseComposer}>
      <ChevronDown size={13} /><span>{t("collapseComposer")}</span>
    </button>}
  </div>;
}

/** Single-row desktop terminal footer bar that preserves maximum vertical space for xterm. */
export function TerminalCompactBar({ disabled, blocked, linkOk, size, webOwned, keysOpen, git, project,
  onOpenComposer, onInterrupt, onToggleKeys, onToggleSize, onReconnect, onFiles, onChanges, t }: {
  disabled: boolean; blocked?: string; linkOk: boolean; size: string; webOwned: boolean; keysOpen: boolean;
  git: GitState; project: string;
  onOpenComposer: () => void; onInterrupt: () => void; onToggleKeys: () => void;
  onToggleSize: () => void; onReconnect: () => void; onFiles: () => void; onChanges: () => void; t: Translate;
}) {
  const summary = git.summary;
  const changed = summary && (summary.added > 0 || summary.deleted > 0);
  return <div className="tap-terminal-bar">
    <div className="tap-terminal-bar-left">
      <button type="button" className="tap-terminal-bar-trigger" disabled={disabled} onClick={onOpenComposer}>
        <MessageSquarePlus size={14} />
        <span>{blocked ?? t("openComposer")}</span>
      </button>
      <button type="button" className="tap-terminal-bar-btn" disabled={disabled} onClick={onInterrupt}
        title={t("interrupt")} aria-label={t("interrupt")}>
        <Square size={11} strokeWidth={2.2} /><span>{t("interrupt")}</span>
      </button>
      <button type="button" className={`tap-terminal-bar-btn is-icon${keysOpen ? " is-active" : ""}`}
        aria-pressed={keysOpen} title={t("keys")} aria-label={t("keys")} onClick={onToggleKeys}>
        <Keyboard size={14} />
      </button>
    </div>
    <div className="tap-terminal-bar-right">
      {!linkOk && <span className="tap-dock-lost"><i aria-hidden />{t("linkLost")}
        <button type="button" className="tap-text-button" onClick={onReconnect}><RefreshCw size={12} />{t("reconnect")}</button>
      </span>}
      {size && <button type="button" className={`tap-dock-chip is-size${webOwned ? " is-web" : ""}`}
        title={t(webOwned ? "fitWebHint" : "followDesktopHint")} onClick={onToggleSize}>
        {webOwned ? <Maximize2 size={11} /> : <Monitor size={11} />}
        <span className="tap-dock-size">{size}</span>
        <small>{t(webOwned ? "fitWeb" : "followDesktop")}</small>
      </button>}
      {summary?.branch && <button type="button" className="tap-dock-chip is-branch" title={summary.branch} onClick={onChanges}>
        <GitBranch size={13} /><span>{summary.branch}</span>
        {summary.ahead > 0 && <small>↑{summary.ahead}</small>}{summary.behind > 0 && <small>↓{summary.behind}</small>}
      </button>}
      {changed && <button type="button" className="tap-dock-chip is-changes" aria-label={t("changes")} onClick={onChanges}>
        <span className="tap-add">+{count(summary.added)}</span><span className="tap-del">−{count(summary.deleted)}</span>
      </button>}
      <button type="button" className="tap-dock-chip" title={project} onClick={onFiles}>
        <Folder size={13} /><span>{t("files")}</span>
      </button>
    </div>
  </div>;
}
