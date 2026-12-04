import type { WorkspaceProject, WorkspaceSnapshot, WorkspaceWorktree } from "./protocol";

type WorkspaceGroup = WorkspaceSnapshot["groups"][number];
export type WorkspaceSession = NonNullable<WorkspaceSnapshot["terminals"]>[number];
export type ProjectDisambiguator = "none" | "cli" | "path" | "cli-path";
export type ProjectTreeNode =
  | { kind: "group"; key: string; group: WorkspaceGroup; children: ProjectTreeNode[] }
  | {
    kind: "project"; key: string; project: WorkspaceProject; sessions: WorkspaceSession[];
    worktrees: WorkspaceWorktree[]; duplicateName: boolean; disambiguator: ProjectDisambiguator;
  };
export type ActiveSessionItem = {
  session: WorkspaceSession;
  project: WorkspaceProject;
  worktree?: WorkspaceWorktree;
};

const normalizePath = (value?: string | null) => (value ?? "").trim().replace(/[\\/]+$/, "").toLowerCase();

/** Restore desktop hierarchy and mixed sibling order; names/paths never determine identity. */
export function buildProjectTree(workspace: WorkspaceSnapshot): ProjectTreeNode[] {
  const groups = new Map(workspace.groups.map((group) => [group.id, group]));
  const parents = new Map([...groups.values()].map((group) => [
    group.id, group.parentId && groups.has(group.parentId) ? group.parentId : null,
  ]));
  // Old/incomplete snapshots may contain orphan parents or cycles. Break only the cycle edge,
  // keeping each registered group/project reachable once instead of hiding its entire subtree.
  const checked = new Set<string>();
  for (const id of groups.keys()) {
    const path = new Set<string>();
    let current: string | null = id;
    while (current !== null && !checked.has(current)) {
      if (path.has(current)) { parents.set(current, null); break; }
      path.add(current);
      current = parents.get(current) ?? null;
    }
    for (const item of path) checked.add(item);
  }
  const groupNodes = new Map([...groups.values()].map((group) => [group.id, {
    kind: "group" as const, key: `group:${group.id}`, group, children: [] as ProjectTreeNode[],
  }]));
  const root: ProjectTreeNode[] = [];
  for (const node of groupNodes.values()) {
    const parent = groupNodes.get(parents.get(node.group.id) ?? "");
    (parent?.children ?? root).push(node);
  }
  const sessions = new Map<string, WorkspaceSession[]>();
  for (const session of workspace.terminals ?? []) {
    const items = sessions.get(session.projectId) ?? [];
    items.push(session);
    sessions.set(session.projectId, items);
  }
  const worktreesByProject = new Map<string, WorkspaceWorktree[]>();
  for (const worktree of workspace.worktrees ?? []) {
    const items = worktreesByProject.get(worktree.projectId) ?? [];
    items.push(worktree);
    worktreesByProject.set(worktree.projectId, items);
  }
  const byName = new Map<string, WorkspaceProject[]>();
  for (const project of workspace.projects) {
    const items = byName.get(project.name) ?? [];
    items.push(project);
    byName.set(project.name, items);
  }
  for (const project of workspace.projects) {
    const peers = byName.get(project.name) ?? [];
    const distinctPaths = new Set(peers.map((item) => normalizePath(item.cwd)));
    const samePathCount = peers.filter((item) => normalizePath(item.cwd) === normalizePath(project.cwd)).length;
    const disambiguator: ProjectDisambiguator = peers.length <= 1
      ? "none"
      : distinctPaths.size <= 1
        ? "cli"
        : samePathCount > 1
          ? "cli-path"
          : "path";
    const parent = groupNodes.get(project.groupId ?? "");
    (parent?.children ?? root).push({
      kind: "project", key: `project:${project.id}`, project,
      sessions: sessions.get(project.id) ?? [],
      worktrees: worktreesByProject.get(project.id) ?? [],
      duplicateName: peers.length > 1,
      disambiguator,
    });
  }
  const sort = (nodes: ProjectTreeNode[]) => {
    nodes.sort((left, right) => {
      const a = left.kind === "group" ? left.group : left.project;
      const b = right.kind === "group" ? right.group : right.project;
      return a.sortOrder - b.sortOrder || a.name.localeCompare(b.name) || left.key.localeCompare(right.key);
    });
    for (const node of nodes) if (node.kind === "group") sort(node.children);
  };
  sort(root);
  return root;
}

/** Flatten projects in visual tree order for quick-start grids and keyboard launchers. */
export function flattenProjectNodes(nodes: readonly ProjectTreeNode[]): WorkspaceProject[] {
  const result: WorkspaceProject[] = [];
  for (const node of nodes) {
    if (node.kind === "project") result.push(node.project);
    else result.push(...flattenProjectNodes(node.children));
  }
  return result;
}

/** Disambiguate child/active sessions sharing the same display title (#1, #2, ...). */
export function sessionDisplayLabels(
  items: ReadonlyArray<{ id: string; title: string }>,
): Map<string, string> {
  const totals = new Map<string, number>();
  for (const item of items) totals.set(item.title, (totals.get(item.title) ?? 0) + 1);
  const seen = new Map<string, number>();
  const labels = new Map<string, string>();
  for (const item of items) {
    const total = totals.get(item.title) ?? 0;
    if (total <= 1) {
      labels.set(item.id, item.title);
    } else {
      const index = (seen.get(item.title) ?? 0) + 1;
      seen.set(item.title, index);
      labels.set(item.id, `${item.title} #${index}`);
    }
  }
  return labels;
}

/** Collect live/active sessions for the pinned sidebar quick-switch section. */
export function collectActiveSessions(
  workspace: WorkspaceSnapshot,
  states: Record<string, { status: string } | undefined>,
  query = "",
): ActiveSessionItem[] {
  const projects = new Map(workspace.projects.map((project) => [project.id, project]));
  const worktrees = new Map(workspace.worktrees.map((worktree) => [worktree.id, worktree]));
  const needle = query.trim().toLowerCase();
  const items: ActiveSessionItem[] = [];
  for (const session of workspace.terminals ?? []) {
    const ended = ["exited", "closed"].includes(states[session.sessionId]?.status ?? "");
    if (ended) continue;
    const project = projects.get(session.projectId);
    if (!project) continue;
    const worktree = session.worktreeId ? worktrees.get(session.worktreeId) : undefined;
    if (needle) {
      const haystack = `${session.title} ${project.name} ${project.cwd ?? ""} ${worktree?.name ?? ""} ${worktree?.branch ?? ""}`.toLowerCase();
      if (!haystack.includes(needle)) continue;
    }
    items.push({ session, project, worktree });
  }
  return items;
}

/** Expand active project IDs and their ancestors only; use the already normalized tree for orphan/cycle handling. */
export function expandedProjectPathKeys(nodes: ProjectTreeNode[], activeProjectIds: ReadonlySet<string>): Set<string> {
  const expanded = new Set<string>();
  const visit = (node: ProjectTreeNode): boolean => {
    const active = node.kind === "project"
      ? activeProjectIds.has(node.project.id)
      : node.children.map(visit).some(Boolean);
    if (active) expanded.add(node.key);
    return active;
  };
  nodes.forEach(visit);
  return expanded;
}

/** Matching a group/project shows its contents; session or worktree matches keep their ancestor path. */
export function filterProjectTree(nodes: ProjectTreeNode[], query: string, workspace: WorkspaceSnapshot): ProjectTreeNode[] {
  const needle = query.trim().toLowerCase();
  if (!needle) return nodes;
  const worktrees = new Map(workspace.worktrees.map((worktree) => [worktree.id, worktree]));
  const filter = (items: ProjectTreeNode[], ancestorMatches: boolean): ProjectTreeNode[] => items.flatMap((node): ProjectTreeNode[] => {
    if (node.kind === "group") {
      const matches = ancestorMatches || node.group.name.toLowerCase().includes(needle);
      const children = filter(node.children, matches);
      return matches || children.length ? [{ ...node, children }] : [];
    }
    const { project } = node;
    const matches = ancestorMatches || `${project.name} ${project.cwd ?? ""}`.toLowerCase().includes(needle);
    const sessions = matches ? node.sessions : node.sessions.filter((session) => {
      const worktree = worktrees.get(session.worktreeId ?? "");
      return `${session.title} ${worktree?.name ?? ""} ${worktree?.branch ?? ""}`.toLowerCase().includes(needle);
    });
    const matchedWorktrees = matches ? node.worktrees : node.worktrees.filter((worktree) =>
      `${worktree.name} ${worktree.branch}`.toLowerCase().includes(needle));
    return matches || sessions.length || matchedWorktrees.length
      ? [{ ...node, sessions, worktrees: matchedWorktrees }]
      : [];
  });
  return filter(nodes, false);
}
