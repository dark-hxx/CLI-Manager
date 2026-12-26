use crate::model::{Folder, Project, Settings};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
pub(crate) enum Node<'a> {
    Folder(&'a Folder),
    Project(&'a Project),
}

pub(crate) struct Item<'a> {
    pub node: Node<'a>,
    pub depth: usize,
    pub count: usize,
}

// 分组排在项目前，同类沿用工作区顺序。排除目录时其后代也不可选。
pub(crate) fn ordered(prefs: &Settings, exclude: Option<u64>, projects: bool) -> Vec<Item<'_>> {
    let mut nodes = HashMap::new();
    for folder in &prefs.folders {
        if Some(folder.id) != exclude {
            nodes.insert(folder.id, (folder.parent, Node::Folder(folder)));
        }
    }
    if projects {
        for project in &prefs.projects {
            nodes.insert(project.id, (project.parent, Node::Project(project)));
        }
    }
    let mut children = HashMap::<_, Vec<_>>::new();
    for id in &prefs.order {
        if let Some((parent, node)) = nodes.remove(id) {
            children.entry(parent).or_default().push(node);
        }
    }
    for siblings in children.values_mut() {
        siblings.sort_by_key(|node| matches!(node, Node::Project(_)));
    }
    let mut stack: Vec<_> = children
        .remove(&None)
        .unwrap_or_default()
        .into_iter()
        .rev()
        .map(|node| (node, 0))
        .collect();
    let mut items = Vec::new();
    while let Some((node, depth)) = stack.pop() {
        if let Node::Folder(folder) = node
            && let Some(list) = children.remove(&Some(folder.id))
        {
            stack.extend(list.into_iter().rev().map(|child| (child, depth + 1)));
        }
        items.push(Item {
            node,
            depth,
            count: 0,
        });
    }
    items
}

pub(crate) fn history<'a>(
    prefs: &'a Settings,
    query: &str,
    expanded: &HashSet<u64>,
) -> Vec<Item<'a>> {
    let q = query.trim().to_lowercase();
    let mut items = ordered(prefs, None, true);
    // 正向传播分组命中，逆向汇总子树项目数和命中路径。
    let mut matched = Vec::new();
    let mut visible = vec![false; items.len()];
    for (item, show) in items.iter().zip(&mut visible) {
        matched.truncate(item.depth);
        let inherited = q.is_empty() || matched.last() == Some(&true);
        match item.node {
            Node::Folder(f) => {
                *show = inherited || f.name.to_lowercase().contains(&q);
                matched.push(*show);
            }
            Node::Project(pr) => {
                let tool = pr.default_app().map_or("", |t| t.label());
                *show = inherited
                    || format!("{}\n{}\n{tool}", pr.name, pr.path.display())
                        .to_lowercase()
                        .contains(&q);
            }
        }
    }
    let mut totals = HashMap::<u64, (bool, usize)>::new();
    for (item, show) in items.iter_mut().zip(&mut visible).rev() {
        let parent = match item.node {
            Node::Folder(f) => {
                let (child, count) = totals.remove(&f.id).unwrap_or_default();
                *show |= child;
                item.count = count;
                f.parent
            }
            Node::Project(pr) => {
                item.count = usize::from(*show);
                pr.parent
            }
        };
        if let Some(id) = parent {
            let total = totals.entry(id).or_default();
            total.0 |= *show;
            total.1 += item.count;
        }
    }
    let mut hidden = None;
    items
        .into_iter()
        .zip(visible)
        .filter_map(|(item, show)| {
            if hidden.is_some_and(|depth| item.depth > depth) {
                return None;
            }
            hidden = None;
            if let Node::Folder(f) = item.node
                && q.is_empty()
                && !expanded.contains(&f.id)
            {
                hidden = Some(item.depth);
            }
            show.then_some(item)
        })
        .collect()
}

#[test]
fn picker_respects_order_scope_and_search() -> anyhow::Result<()> {
    let mut prefs = Settings::default();
    let pr = prefs.select(std::env::current_dir()?);
    let a = prefs.create_folder("Zed".into(), None)?;
    let b = prefs.create_folder("Alpha".into(), None)?;
    let c = prefs.create_folder("团队".into(), Some(a))?;
    prefs.move_node(pr, Some(c), None)?;
    let groups = ordered(&prefs, Some(a), false);
    assert!(matches!(groups.as_slice(), [Item {node:Node::Folder(f),..}] if f.id == b));
    let closed = HashSet::new();
    let roots = history(&prefs, "", &closed);
    assert_eq!(roots.len(), 2);
    assert!(matches!(roots[0].node,Node::Folder(f) if f.id==a));
    assert_eq!(roots[0].count, 1);
    assert_eq!(history(&prefs, "", &HashSet::from([a, c])).len(), 4);
    for query in ["zed", "团队", prefs.project(pr).unwrap().name.as_str()] {
        let hits = history(&prefs, query, &closed);
        assert_eq!(hits.len(), 3);
        assert!(matches!(hits[2].node,Node::Project(p) if p.id==pr));
        assert_eq!(hits[2].depth, 2);
    }
    assert!(history(&prefs, "missing-项目-123", &closed).is_empty());
    Ok(())
}

#[test]
fn project_search_keeps_only_matching_paths_and_counts_each_project_once() -> anyhow::Result<()> {
    use crate::model::Tool;
    let mut prefs = Settings::default();
    let a = prefs.select("fixtures/backend-only".into());
    let b = prefs.select("fixtures/frontend-only".into());
    let parent = prefs.create_folder("同名项目".into(), None)?;
    let child = prefs.create_folder("子组".into(), Some(parent))?;
    for (id, group, tool) in [(a, parent, Tool::Codex), (b, child, Tool::Claude)] {
        prefs.move_node(id, Some(group), None)?;
        let project = prefs.project_mut(id).unwrap();
        project.name = "demo".into();
        project.tool = Some(tool);
    }
    let closed = HashSet::new();
    for query in [" Frontend-Only ", "CLAUDE"] {
        let hits = history(&prefs, query, &closed);
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].count, 1);
        assert!(matches!(hits[2].node,Node::Project(p) if p.id==b));
    }
    let hits = history(&prefs, "demo", &closed);
    assert_eq!(hits[0].count, 2);
    assert!(matches!(hits[1].node,Node::Folder(f) if f.id==child));
    assert!(matches!(hits[3].node,Node::Project(p) if p.id==a));
    assert_eq!(history(&prefs, "", &closed).len(), 1);
    Ok(())
}
