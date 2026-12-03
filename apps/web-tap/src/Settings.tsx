import { useMemo, useState, type ReactNode } from "react";
import {
  ArrowUpRight, ChevronRight, Folder, GitBranch, LogOut, Minus, Monitor, Moon, Plus, Search, Sun,
} from "lucide-react";
import { AgentIcon } from "./AgentIcon";
import { getCliAdapter } from "./cliAdapters/index.ts";
import { useSheetClose } from "./Sheet";
import {
  CHAT_SIZES, MONO_FONT_PRESETS, resolved, TERMINAL_SIZES, UI_FONT_PRESETS,
  type MonoFontPreset, type Preferences, type UiFontPreset,
} from "./preferences";
import type { Translate } from "./i18n";
import type { WorkspaceModel } from "./useWorkspace";
import type { WorkspaceProject } from "./protocol";
import { buildProjectTree, filterProjectTree, flattenProjectNodes, type ProjectTreeNode } from "./projectTree";

type CliFilter = "all" | "claude" | "codex" | "cli";

const UI_FONT_LABELS: Record<UiFontPreset, "fontSystem" | "fontSans" | "fontSerif" | "fontMono"> = {
  system: "fontSystem",
  sans: "fontSans",
  serif: "fontSerif",
  mono: "fontMono",
};

function monoFontLabel(preset: MonoFontPreset, t: Translate): string {
  switch (preset) {
    case "tap": return "Tap Mono";
    case "cascadia": return "Cascadia";
    case "jetbrains": return "JetBrains";
    case "fira": return "Fira";
    default: return t("fontSystem");
  }
}

function cliBadgeLabel(source: WorkspaceProject["source"], t: Translate): string {
  return getCliAdapter(source).shortLabel ?? t("cliTerminal");
}

function Stepper({ value, range, label, onChange, t }: {
  value: number; range: { min: number; max: number }; label: string; onChange: (value: number) => void; t: Translate;
}) {
  return <span className="tap-stepper" role="group" aria-label={label}>
    <button type="button" className="tap-icon is-small" aria-label={t("smaller")} disabled={value <= range.min} onClick={() => onChange(value - 1)}>
      <Minus size={15} />
    </button>
    <output>{value}</output>
    <button type="button" className="tap-icon is-small" aria-label={t("larger")} disabled={value >= range.max} onClick={() => onChange(value + 1)}>
      <Plus size={15} />
    </button>
  </span>;
}

/** Display preferences stay on this browser; no native select menus. */
export function Settings({ prefs, setPrefs, onLogout, t }: {
  prefs: Preferences; setPrefs: (prefs: Preferences) => void; onLogout: () => void; t: Translate;
}) {
  const values = resolved(prefs);
  const themes = [["light", Sun], ["dark", Moon], ["system", Monitor]] as const;
  return <div className="tap-settings">
    <section>
      <h3>{t("theme")}</h3>
      <div className="tap-theme-tiles" role="radiogroup" aria-label={t("theme")}>
        {themes.map(([theme, Icon]) => <button type="button" role="radio" aria-checked={prefs.theme === theme} key={theme}
          onClick={() => setPrefs({ ...prefs, theme })}><Icon size={17} />{t(theme)}</button>)}
      </div>
    </section>
    <section>
      <h3>{t("display")}</h3>
      <div className="tap-card">
        <div className="tap-card-row"><span>{t("language")}</span>
          <span className="tap-segmented" role="radiogroup" aria-label={t("language")}>
            {(["zh-CN", "en-US"] as const).map((language) => <button type="button" role="radio" key={language}
              aria-checked={prefs.language === language} onClick={() => setPrefs({ ...prefs, language })}>
              {language === "zh-CN" ? "简体中文" : "English"}
            </button>)}
          </span>
        </div>
        <div className="tap-card-row"><span>{t("chatSize")}</span>
          <Stepper value={values.chatSize} range={CHAT_SIZES} label={t("chatSize")} t={t} onChange={(chatSize) => setPrefs({ ...prefs, chatSize })} />
        </div>
        <div className="tap-card-row"><span>{t("fontSize")}</span>
          <Stepper value={values.fontSize} range={TERMINAL_SIZES} label={t("fontSize")} t={t} onChange={(fontSize) => setPrefs({ ...prefs, fontSize })} />
        </div>
        <div className="tap-card-row is-stacked"><span>{t("uiFont")}</span>
          <span className="tap-segmented is-wrap" role="radiogroup" aria-label={t("uiFont")}>
            {UI_FONT_PRESETS.map((preset) => <button type="button" role="radio" key={preset}
              data-ui-preview={preset}
              aria-checked={values.uiFont === preset}
              onClick={() => setPrefs({ ...prefs, uiFont: preset })}>
              {t(UI_FONT_LABELS[preset])}
            </button>)}
          </span>
        </div>
        <div className="tap-card-row is-stacked"><span>{t("monoFont")}</span>
          <span className="tap-segmented is-wrap" role="radiogroup" aria-label={t("monoFont")}>
            {MONO_FONT_PRESETS.map((preset) => <button type="button" role="radio" key={preset}
              data-mono-preview={preset}
              aria-checked={values.monoFont === preset}
              onClick={() => setPrefs({ ...prefs, monoFont: preset })}>
              {monoFontLabel(preset, t)}
            </button>)}
          </span>
        </div>
        <div className="tap-card-row"><span>{t("terminalSizeSetting")}</span>
          <span className="tap-segmented" role="radiogroup" aria-label={t("terminalSizeSetting")}>
            {([["auto", "terminalSizeAuto"], ["web", "fitWeb"], ["desktop", "followDesktop"]] as const).map(([mode, label]) => (
              <button type="button" role="radio" key={mode}
                aria-checked={values.terminalSize === mode} onClick={() => setPrefs({ ...prefs, terminalSize: mode })}>
                {t(label)}
              </button>
            ))}
          </span>
        </div>
        <label className="tap-card-row"><span>{t("showKeys")}<small>{t("showKeysHint")}</small></span>
          <input type="checkbox" role="switch" className="tap-switch" checked={values.keys}
            onChange={(event) => setPrefs({ ...prefs, keys: event.target.checked })} />
        </label>
        <label className="tap-card-row"><span>{t("showMascot")}<small>{t("showMascotHint")}</small></span>
          <input type="checkbox" role="switch" className="tap-switch" checked={values.mascot}
            onChange={(event) => setPrefs({ ...prefs, mascot: event.target.checked })} />
        </label>
      </div>
    </section>
    <section>
      <h3>{t("account")}</h3>
      <div className="tap-card">
        <a className="tap-card-row is-link" href="/"><span>{t("classic")}</span><ArrowUpRight size={15} /></a>
        <button type="button" className="tap-card-row is-danger" onClick={onLogout}><span>{t("logout")}</span><LogOut size={15} /></button>
      </div>
    </section>
  </div>;
}

function filterTreeByCli(nodes: ProjectTreeNode[], cli: CliFilter): ProjectTreeNode[] {
  if (cli === "all") return nodes;
  return nodes.flatMap((node): ProjectTreeNode[] => {
    if (node.kind === "group") {
      const children = filterTreeByCli(node.children, cli);
      return children.length ? [{ ...node, children }] : [];
    }
    return getCliAdapter(node.project.source).id === cli ? [node] : [];
  });
}

/** Searchable Quick Session Launcher preserving host group order and worktree targets. */
export function NewSession({ model, onStart, t }: {
  model: WorkspaceModel; onStart: (project: WorkspaceProject, worktreeId?: string) => void; t: Translate;
}) {
  const online = model.device?.status === "online";
  const close = useSheetClose();
  const start = (project: WorkspaceProject, worktreeId?: string) => { onStart(project, worktreeId); close(); };
  const [query, setQuery] = useState("");
  const [cliFilter, setCliFilter] = useState<CliFilter>("all");
  const [highlightIndex, setHighlightIndex] = useState(0);

  const tree = useMemo(() => buildProjectTree(model.workspace), [model.workspace]);
  const visibleTree = useMemo(() => {
    const byQuery = filterProjectTree(tree, query, model.workspace);
    return filterTreeByCli(byQuery, cliFilter);
  }, [tree, query, model.workspace, cliFilter]);

  const orderedProjects = useMemo(() => flattenProjectNodes(visibleTree), [visibleTree]);
  const activeCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const session of model.workspace.terminals ?? []) {
      if (["exited", "closed"].includes(model.states[session.sessionId]?.status ?? "")) continue;
      counts.set(session.projectId, (counts.get(session.projectId) ?? 0) + 1);
    }
    return counts;
  }, [model.workspace.terminals, model.states]);

  const launchableIds = orderedProjects
    .filter((project) => !model.starting && project.environmentType !== "ssh" && online)
    .map((project) => project.id);
  const clampedIndex = orderedProjects.length > 0
    ? Math.max(0, Math.min(highlightIndex, orderedProjects.length - 1))
    : -1;
  const highlightedId = clampedIndex >= 0 ? orderedProjects[clampedIndex]?.id : undefined;

  const filters: Array<{ id: CliFilter; label: string }> = [
    { id: "all", label: t("filterAll") },
    { id: "claude", label: "Claude" },
    { id: "codex", label: "Codex" },
    { id: "cli", label: t("cliTerminal") },
  ];

  // The picker and sidebar share desktop group identity/order, including projects without sessions.
  const renderNodes = (nodes: ProjectTreeNode[]): ReactNode => nodes.map((node) => {
    if (node.kind === "group") return <section className="tap-picker-group" key={node.key}>
      <h3><Folder size={14} />{node.group.name}</h3>
      <div className="tap-picker-children">{node.children.length
        ? renderNodes(node.children) : <p className="tap-panel-empty">{t("emptyGroup")}</p>}</div>
    </section>;

    const { project, worktrees: projectWorktrees } = node;
    const unsupported = project.environmentType === "ssh";
    const activeCount = activeCounts.get(project.id) ?? 0;
    const highlighted = project.id === highlightedId;
    const startDisabled = model.starting || unsupported || !online;

    return <div className="tap-card" key={node.key}>
      <button type="button" className={`tap-project-row${highlighted ? " is-highlighted" : ""}`}
        disabled={startDisabled} onClick={() => start(project)}>
        <span className="tap-project-icon"><AgentIcon source={project.source} size={18} /></span>
        <span className="tap-project-text">
          <span className="tap-project-head">
            <b>{project.name}</b>
            <small className="tap-cli-tag">{cliBadgeLabel(project.source, t)}</small>
            {activeCount > 0 && <small className="tap-count">{activeCount}</small>}
          </span>
          <small className={unsupported ? undefined : "is-mono"}>{unsupported ? t("unsupportedProject") : project.cwd}</small>
        </span>
        <span className="tap-launcher-action">
          <span>{t("launchSession")}</span>
          <ChevronRight size={15} className="tap-row-chevron" />
        </span>
      </button>
      {projectWorktrees.length > 0 && <div className="tap-launcher-worktrees">
        {projectWorktrees.map((worktree) => <button type="button"
          className="tap-worktree-pill" key={worktree.id}
          disabled={startDisabled || worktree.status === "missing"}
          title={`${worktree.name} · ${worktree.branch}`}
          onClick={() => start(project, worktree.id)}>
          <GitBranch size={12} aria-hidden />
          <span>{worktree.name}</span>
          {worktree.branch && worktree.branch !== worktree.name && <small>{worktree.branch}</small>}
        </button>)}
      </div>}
    </div>;
  });

  const filtering = Boolean(query.trim()) || cliFilter !== "all";
  return <div className="tap-new-session">
    <div className="tap-launcher-sticky">
      <label className="tap-search tap-launcher-search">
        <Search size={14} aria-hidden />
        <input
          type="search"
          autoFocus
          value={query}
          placeholder={t("searchLauncher")}
          aria-label={t("searchLauncher")}
          onChange={(event) => {
            setQuery(event.target.value);
            setHighlightIndex(0);
          }}
          onKeyDown={(event) => {
            if (!orderedProjects.length) return;
            if (event.key === "ArrowDown") {
              event.preventDefault();
              setHighlightIndex((index) => (index + 1) % orderedProjects.length);
            } else if (event.key === "ArrowUp") {
              event.preventDefault();
              setHighlightIndex((index) => (index <= 0 ? orderedProjects.length : index) - 1);
            } else if (event.key === "Enter") {
              const target = orderedProjects[clampedIndex];
              if (target && launchableIds.includes(target.id)) {
                event.preventDefault();
                start(target);
              }
            }
          }}
        />
      </label>
      <div className="tap-launcher-filters" role="tablist" aria-label={t("filterCli")}>
        {filters.map((item) => <button
          key={item.id}
          type="button"
          role="tab"
          aria-selected={cliFilter === item.id}
          className={`tap-launcher-filter${cliFilter === item.id ? " is-active" : ""}`}
          onClick={() => {
            setCliFilter(item.id);
            setHighlightIndex(0);
          }}>
          {item.label}
        </button>)}
      </div>
    </div>
    {!tree.length && <p className="tap-panel-empty">{t("noProjects")}</p>}
    {tree.length > 0 && filtering && !visibleTree.length && <p className="tap-panel-empty">{t("noMatches")}</p>}
    {renderNodes(visibleTree)}
  </div>;
}
