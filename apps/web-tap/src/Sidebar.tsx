import { useMemo, useState, type ReactNode } from "react";
import {
  Check, ChevronRight, Folder, GitBranch, PanelLeftClose, Plus, Search, Settings, SquarePen, X,
} from "lucide-react";
import { AgentIcon } from "./AgentIcon";
import { Menu } from "./Menu";
import { getCliAdapter } from "./cliAdapters/index.ts";
import type { WorkspaceModel } from "./useWorkspace";
import { fill, type Translate } from "./i18n";
import {
  buildProjectTree, collectActiveSessions, expandedProjectPathKeys, filterProjectTree, sessionDisplayLabels,
  type ProjectTreeNode,
} from "./projectTree";
import type { WorkspaceProject } from "./protocol";

function sessionSource(
  cliTool: string | null | undefined,
  projectSource: WorkspaceProject["source"],
): WorkspaceProject["source"] {
  const id = getCliAdapter(cliTool ?? projectSource).id;
  return id === "claude" || id === "codex" ? id : null;
}

function cliBadgeLabel(source: WorkspaceProject["source"], t: Translate): string {
  return getCliAdapter(source).shortLabel ?? t("cliTerminal");
}

/** Project identity remains opaque; display paths never become request authority. */
export function Sidebar({ model, t, onPick, onSettings, onClose, onCollapse, phone }: {
  model: WorkspaceModel; t: Translate; onPick: () => void; onSettings: () => void;
  onClose?: () => void; onCollapse?: () => void; phone: boolean;
}) {
  const scope = JSON.stringify([model.user?.id, model.deviceId]);
  const [expansion, setExpansion] = useState<{ scope: string; overrides: Record<string, boolean> }>({ scope, overrides: {} });
  const [query, setQuery] = useState("");
  const [devices, setDevices] = useState(false);
  const [confirmEndKey, setConfirmEndKey] = useState<string | null>(null);
  const online = model.device?.status === "online";
  const channel = model.device?.clientKind;
  const deviceLabel = `${model.device?.name ?? ""}${channel ? ` · ${t(channel)}` : ""}`;
  const canStart = online && model.workspace.projects.length > 0;
  const needle = query.trim().toLowerCase();
  const linkLabel = !online ? t("statusOffline") : model.link === "open" ? t("linkOnline") : t("linkConnecting");
  const linkClass = !online ? " is-lost" : model.link === "open" ? "" : " is-waiting";
  const tree = useMemo(() => buildProjectTree(model.workspace), [model.workspace]);
  const visible = useMemo(() => filterProjectTree(tree, query, model.workspace), [tree, query, model.workspace]);
  const activeSessions = useMemo(
    () => collectActiveSessions(model.workspace, model.states, query),
    [model.workspace, model.states, query],
  );
  const activeLabels = useMemo(
    () => sessionDisplayLabels(activeSessions.map(({ session, project, worktree }) => {
      const title = session.title.trim();
      const base = title && title !== project.name.trim() ? `${title} · ${project.name}` : project.name;
      return { id: session.sessionId, title: worktree ? `${base} (${worktree.name})` : base };
    })),
    [activeSessions],
  );
  // Inventory terminals are live until an ended status arrives; keep the viewed session reachable as well.
  const defaultExpanded = useMemo(() => expandedProjectPathKeys(tree, new Set(
    (model.workspace.terminals ?? []).filter((session) => session.sessionId === model.activeId
      || !["exited", "closed"].includes(model.states[session.sessionId]?.status)).map((session) => session.projectId),
  )), [tree, model.workspace.terminals, model.activeId, model.states]);
  const isExpanded = (key: string) => Boolean(needle)
    || ((expansion.scope === scope ? expansion.overrides[key] : undefined) ?? defaultExpanded.has(key));
  // Manual choices survive refresh/search, while a different account/device receives its own active defaults.
  const toggle = (key: string) => setExpansion((old) => {
    const overrides = old.scope === scope ? old.overrides : {};
    const expanded = Boolean(needle) || (overrides[key] ?? defaultExpanded.has(key));
    return { scope, overrides: { ...overrides, [key]: !expanded } };
  });

  const armEndConfirm = (confirmKey: string) => {
    setConfirmEndKey(confirmKey);
    if (typeof setTimeout === "function") {
      setTimeout(() => {
        setConfirmEndKey((current) => (current === confirmKey ? null : current));
      }, 4000);
    }
  };

  const renderEndAction = (confirmKey: string, sessionId: string) => {
    const armed = confirmEndKey === confirmKey;
    return <button
      type="button"
      className={`tap-row-end${armed ? " is-confirm" : ""}`}
      aria-label={armed ? t("endConfirm") : t("endSession")}
      title={armed ? t("endConfirm") : t("endSession")}
      onClick={(event) => {
        event.stopPropagation();
        if (armed) {
          setConfirmEndKey(null);
          model.end(sessionId);
        } else {
          armEndConfirm(confirmKey);
        }
      }}
      onBlur={() => setConfirmEndKey((current) => (current === confirmKey ? null : current))}>
      {armed ? <span>{t("confirmEndShort")}</span> : <X size={12} aria-hidden />}
    </button>;
  };

  const renderNodes = (nodes: ProjectTreeNode[]): ReactNode => nodes.map((node) => {
    const expanded = isExpanded(node.key);
    if (node.kind === "group") return <section key={node.key} className="tap-folder tap-project-group">
      <div className="tap-folder-row">
        <button type="button" className="tap-folder-toggle" aria-expanded={expanded} onClick={() => toggle(node.key)}>
          <ChevronRight size={13} className={expanded ? "is-open" : undefined} aria-hidden /><Folder size={14} className="tap-group-icon" aria-hidden />
          <span className="tap-folder-name">{node.group.name}</span>
        </button>
      </div>
      {expanded && <div className="tap-folder-items">
        {node.children.length ? renderNodes(node.children) : <p className="tap-folder-empty">{t("emptyGroup")}</p>}
      </div>}
    </section>;

    const { project, sessions, worktrees: projectWorktrees, disambiguator } = node;
    const expandable = sessions.length > 0 || projectWorktrees.length > 0;
    const activeProjectSessions = sessions.filter((session) => !["exited", "closed"].includes(model.states[session.sessionId]?.status));
    const running = activeProjectSessions.length;
    const attachTarget = activeProjectSessions[0] ?? sessions[0];
    const startable = !model.starting && project.environmentType !== "ssh" && online;
    const showCliBadge = disambiguator === "cli" || disambiguator === "cli-path";
    const showPath = disambiguator === "path" || disambiguator === "cli-path";
    const currentRow = Boolean(attachTarget && model.activeId === attachTarget.sessionId && !expanded);
    const childLabels = sessionDisplayLabels(sessions.map((session) => {
      const worktree = model.workspace.worktrees.find((item) => item.id === session.worktreeId);
      const base = (session.title || project.name).trim();
      return { id: session.sessionId, title: worktree ? `${base} (${worktree.name})` : base };
    }));
    const activeWorktreeIds = new Set(activeProjectSessions.map((session) => session.worktreeId).filter(Boolean));
    const startableWorktrees = projectWorktrees.filter((worktree) => !activeWorktreeIds.has(worktree.id));

    return <section key={node.key} className="tap-folder">
      <div className={`tap-folder-row${currentRow ? " is-current" : ""}${!expandable ? " is-idle" : ""}`}>
        {expandable
          ? <button
            type="button"
            className="tap-folder-caret"
            aria-expanded={expanded}
            aria-label={fill(t("toggleProject"), { name: project.name })}
            onClick={() => { setConfirmEndKey(null); toggle(node.key); }}>
            <ChevronRight size={13} className={expanded ? "is-open" : undefined} aria-hidden />
          </button>
          : <span className="tap-folder-indent" aria-hidden />}
        <button
          type="button"
          className={`tap-folder-toggle${!expandable ? " is-idle" : ""}`}
          disabled={!expandable && !startable}
          title={project.environmentType === "ssh" ? t("unsupportedProject") : project.cwd ?? project.name}
          onClick={() => {
            setConfirmEndKey(null);
            if (!expandable) {
              if (startable) { void model.start(project); onClose?.(); }
              return;
            }
            if (attachTarget) {
              model.attach(attachTarget.sessionId);
              onClose?.();
            } else {
              toggle(node.key);
            }
          }}>
          <AgentIcon source={project.source} size={15} />
          <span className="tap-folder-label"><b>{project.name}</b>
            {showPath && <small>{project.cwd || project.id}</small>}
          </span>
          {showCliBadge && <small className="tap-cli-tag">{cliBadgeLabel(project.source, t)}</small>}
          {running > 0 && <small className="tap-count">{running}</small>}
        </button>
        <button type="button" className="tap-icon is-small" aria-label={`${t("newSession")} · ${project.name}`}
          title={project.environmentType === "ssh" ? t("unsupportedProject") : `${t("newSession")} · ${project.name}`}
          disabled={!startable} onClick={() => { setConfirmEndKey(null); void model.start(project); onClose?.(); }}><Plus size={14} /></button>
      </div>
      {expandable && expanded && <div className="tap-folder-items">
        {sessions.map((session) => {
          const current = model.activeId === session.sessionId;
          const status = model.states[session.sessionId]?.status;
          const ended = ["exited", "closed"].includes(status ?? "");
          const live = !ended && model.states[session.sessionId]?.activity === "running";
          const worktree = model.workspace.worktrees.find((item) => item.id === session.worktreeId);
          const numberedTitle = childLabels.get(session.sessionId) ?? (session.title || project.name);
          const displayTitle = worktree ? numberedTitle.replace(` (${worktree.name})`, "") : numberedTitle;
          return <div key={session.sessionId} className={`tap-nav-row-wrap${current ? " is-current" : ""}${ended ? " is-ended" : ""}`}>
            <button type="button"
              className={`tap-nav-row${current ? " is-current" : ""}${ended ? " is-ended" : ""}`}
              aria-current={current ? "page" : undefined}
              onClick={() => { setConfirmEndKey(null); model.attach(session.sessionId); onClose?.(); }}>
              {model.mounted.includes(session.sessionId) && <i className="tap-open-mark" aria-hidden />}
              <span className="tap-row-icon">
                <AgentIcon source={sessionSource(session.cliTool, project.source)} size={15} />
                <i className={`tap-status is-${ended ? "ended" : "running"}${live ? " is-live" : ""}`} />
              </span>
              <span className="tap-row-title">{displayTitle}</span>
              {worktree && <small className="tap-row-badge">{worktree.name}</small>}
            </button>
            {!ended && renderEndAction(`tree:${session.sessionId}`, session.sessionId)}
          </div>;
        })}
        {startableWorktrees.map((worktree) => <button type="button" key={`wt:${worktree.id}`}
          className="tap-nav-row is-worktree-start"
          disabled={!startable || worktree.status === "missing"}
          title={`${t("newSession")} · ${worktree.name} (${worktree.branch})`}
          onClick={() => { setConfirmEndKey(null); void model.start(project, worktree.id); onClose?.(); }}>
          <span className="tap-row-icon"><GitBranch size={14} aria-hidden /></span>
          <span className="tap-row-title">{worktree.name}</span>
          <small className="tap-row-badge">{t("startWorktreeShort")}</small>
        </button>)}
      </div>}
    </section>;
  });

  return <aside className="tap-sidebar">
    <header className="tap-sidebar-head">
      <span className="tap-mark" aria-hidden>t<b>_</b></span><strong>Tap</strong>
      <span className="tap-sidebar-tools">
        <button type="button" className="tap-icon" aria-label={t("newSession")} title={t("newSession")} disabled={!canStart} onClick={onPick}>
          <SquarePen size={16} />
        </button>
        {!phone && onCollapse && <button type="button" className="tap-icon" aria-label={t("collapseSidebar")} title={t("collapseSidebar")} onClick={onCollapse}>
          <PanelLeftClose size={16} />
        </button>}
        {phone && <button type="button" className="tap-icon" aria-label={t("closeSessions")} onClick={onClose}><X size={17} /></button>}
      </span>
    </header>
    <label className="tap-search">
      <Search size={14} aria-hidden />
      <input type="search" value={query} placeholder={t("searchSessions")} aria-label={t("searchSessions")}
        onChange={(event) => setQuery(event.target.value)} />
    </label>
    <nav aria-label={t("sessions")} className="tap-session-nav">
      {activeSessions.length > 0 && <section className="tap-active-section" key="active-sessions">
        <div className="tap-nav-section-head">
          <span>{t("activeSessions")}</span>
          <small className="tap-count">{activeSessions.length}</small>
        </div>
        <div className="tap-active-list">
          {activeSessions.map(({ session, project, worktree }) => {
            const current = model.activeId === session.sessionId;
            const title = session.title.trim();
            const showDistinctTitle = Boolean(title && title !== project.name.trim());
            const numbered = activeLabels.get(session.sessionId);
            const rawPrimary = showDistinctTitle ? title : project.name;
            const suffixMatch = numbered ? /(#\d+)$/.exec(numbered) : null;
            const primaryTitle = suffixMatch ? `${rawPrimary} ${suffixMatch[1]}` : rawPrimary;
            const live = model.states[session.sessionId]?.activity === "running";
            const startable = !model.starting && project.environmentType !== "ssh" && online;
            const effectiveSource = sessionSource(session.cliTool, project.source);
            return <div key={`active:${session.sessionId}`} className={`tap-nav-row-wrap${current ? " is-current" : ""}`}>
              <button type="button"
                className={`tap-nav-row${current ? " is-current" : ""}`}
                aria-current={current ? "page" : undefined}
                onClick={() => { setConfirmEndKey(null); model.attach(session.sessionId); onClose?.(); }}>
                {model.mounted.includes(session.sessionId) && <i className="tap-open-mark" aria-hidden />}
                <span className="tap-row-icon">
                  <AgentIcon source={effectiveSource} size={15} />
                  <i className={`tap-status is-running${live ? " is-live" : ""}`} />
                </span>
                <span className="tap-row-title">
                  {primaryTitle}
                  {showDistinctTitle && <small className="tap-row-project">{project.name}</small>}
                </span>
                {worktree && <small className="tap-row-badge">{worktree.name}</small>}
                <small className="tap-cli-tag">{cliBadgeLabel(effectiveSource, t)}</small>
              </button>
              <div className="tap-row-actions">
                <button type="button" className="tap-row-action" aria-label={`${t("newSession")} · ${project.name}`}
                  title={`${t("newSession")} · ${project.name}`} disabled={!startable}
                  onClick={(event) => {
                    event.stopPropagation();
                    setConfirmEndKey(null);
                    void model.start(project, session.worktreeId ?? undefined);
                    onClose?.();
                  }}>
                  <Plus size={12} aria-hidden />
                </button>
                {renderEndAction(`active:${session.sessionId}`, session.sessionId)}
              </div>
            </div>;
          })}
        </div>
      </section>}
      {tree.length > 0 && activeSessions.length > 0 && <div className="tap-nav-section-head"><span>{t("projectsSection")}</span></div>}
      {!tree.length && !needle && <p className="tap-nav-empty">{t("noProjects")}</p>}
      {renderNodes(visible)}
      {needle && !visible.length && !activeSessions.length && <p className="tap-nav-empty">{t("noMatches")}</p>}
    </nav>
    <footer className="tap-sidebar-foot">
      <span className="tap-menu-anchor tap-link-state">
        <button type="button" className="tap-device" aria-label={`${t("device")}: ${deviceLabel}`} aria-haspopup="menu"
          aria-expanded={devices} disabled={model.devices.length < 2} title={`${t("chooseDevice")}: ${deviceLabel}`}
          onClick={() => setDevices(!devices)}>
          <i className={`tap-link${linkClass}`} aria-hidden /><b>{deviceLabel}</b><span aria-hidden>·</span><span>{linkLabel}</span>
        </button>
        <Menu open={devices} onClose={() => setDevices(false)} label={t("chooseDevice")} placement="up-start">
          {model.devices.map((device) => <button type="button" role="menuitemradio" aria-checked={device.id === model.deviceId} key={device.id}
            onClick={() => { setDevices(false); model.setDeviceId(device.id); }}>
            <i className={`tap-link${device.status === "online" ? "" : " is-lost"}`} aria-hidden />
            <span className="tap-device-option"><span>{device.name}</span><small>
              {device.clientKind ? t(device.clientKind) : device.platform} · {t(device.capabilities.includes("terminal.transcript") ? "chatSupported" : "terminalOnly")}
            </small></span>
            {device.id === model.deviceId && <Check size={15} className="tap-menu-check" />}
          </button>)}
        </Menu>
      </span>
      <button type="button" className="tap-icon" aria-label={t("settings")} title={t("settings")} onClick={onSettings}><Settings size={16} /></button>
    </footer>
  </aside>;
}
