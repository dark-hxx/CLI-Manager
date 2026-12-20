use super::*;

impl Desktop {
    // 从旧双槽快照迁移。同一跨项目布局在 v1 中可能按项目保存了两遍。
    pub fn from_legacy(
        layouts: &HashMap<u64, crate::model::Layout>,
        selected: Option<u64>,
        tabs: &[(u64, u64)],
    ) -> Self {
        let mut out = Self::default();
        let mut order: Vec<_> = layouts.keys().copied().collect();
        order.sort_by_key(|k| (Some(*k) != selected, *k));
        let mut focus = None;
        for owner in order {
            let layout = &layouts[&owner];
            let mut ids = [layout.left, layout.right]
                .into_iter()
                .flatten()
                .filter(|&id| tabs.iter().any(|t| t.0 == id) && out.leaf(id).is_none())
                .collect::<Vec<_>>();
            ids.dedup();
            let Some(&first) = ids.first() else { continue };
            out.add(first, true);
            if let Some(&second) = ids.get(1) {
                let pane = out.leaf(first).unwrap().id;
                out.add(second, true);
                out.place(second, pane, Some(Edge::toward(layout.vertical)), None);
                let split = out.current().unwrap().root.id();
                out.percent(split, layout.split_percent.unwrap_or(50));
            }
            let active = layout.focus.filter(|id| ids.contains(id)).unwrap_or(first);
            out.activate(active);
            if Some(owner) == selected {
                focus = Some(active);
            }
        }
        for &(tab, _) in tabs {
            if out.leaf(tab).is_none() {
                out.add(tab, true);
            }
        }
        if let Some(id) = focus.or_else(|| tabs.iter().find(|t| Some(t.1) == selected).map(|t| t.0))
        {
            out.activate(id);
        }
        out
    }

    // 重新分配所有内部节点 ID，避免无效或重复的旧 ID 影响命中和拖动。
    pub fn remap(&self, ids: &HashMap<u64, u64>) -> Self {
        fn copy(
            node: &PaneNode,
            out: &mut Desktop,
            ids: &HashMap<u64, u64>,
            seen: &mut HashSet<u64>,
        ) -> Option<PaneNode> {
            match node {
                PaneNode::Leaf(l) => {
                    let tabs: Vec<_> = l
                        .tabs
                        .iter()
                        .filter_map(|t| ids.get(t).copied())
                        .filter(|t| seen.insert(*t))
                        .collect();
                    let active = ids
                        .get(&l.active)
                        .copied()
                        .filter(|t| tabs.contains(t))
                        .or_else(|| tabs.first().copied())?;
                    Some(PaneNode::Leaf(PaneLeaf {
                        id: out.alloc(),
                        tabs,
                        active,
                    }))
                }
                PaneNode::Split(s) => {
                    let first = copy(&s.first, out, ids, seen);
                    let second = copy(&s.second, out, ids, seen);
                    match (first, second) {
                        (Some(first), Some(second)) => Some(PaneNode::Split(Box::new(PaneSplit {
                            id: out.alloc(),
                            vertical: s.vertical,
                            percent: s.percent.clamp(20, 80),
                            first,
                            second,
                        }))),
                        (a, b) => a.or(b),
                    }
                }
            }
        }
        let mut seen = HashSet::new();
        let mut out = Self::default();
        for w in &self.groups {
            let Some(root) = copy(&w.root, &mut out, ids, &mut seen) else {
                continue;
            };
            let id = out.alloc();
            let focus = w
                .focus
                .and_then(|t| ids.get(&t).copied())
                .filter(|&t| root.leaf(t).is_some_and(|l| l.active == t))
                .unwrap_or_else(|| root.first().active);
            out.groups.push(Workspan {
                id,
                name: w.name.chars().take(128).collect(),
                root,
                focus: Some(focus),
            });
            if self.selected == Some(w.id) {
                out.selected = Some(id);
            }
        }
        out.selected = out.selected.or_else(|| out.groups.first().map(|w| w.id));
        out
    }
}
