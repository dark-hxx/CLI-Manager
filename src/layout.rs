//! 布局仅引用会话 ID。终端进程与输入队列始终属于 Workspace 中的 Tab。
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    pub fn toward(down: bool) -> Self {
        if down { Self::Bottom } else { Self::Right }
    }
    fn vertical(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }
    fn first(self) -> bool {
        matches!(self, Self::Top | Self::Left)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaneLeaf {
    pub id: u64,
    pub tabs: Vec<u64>,
    pub active: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaneSplit {
    pub id: u64,
    pub vertical: bool,
    pub percent: u8,
    pub first: PaneNode,
    pub second: PaneNode,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PaneNode {
    Leaf(PaneLeaf),
    Split(Box<PaneSplit>),
}

impl PaneNode {
    fn single(id: u64, tab: u64) -> Self {
        Self::Leaf(PaneLeaf {
            id,
            tabs: vec![tab],
            active: tab,
        })
    }
    pub fn leaf(&self, tab: u64) -> Option<&PaneLeaf> {
        match self {
            Self::Leaf(l) => l.tabs.contains(&tab).then_some(l),
            Self::Split(s) => s.first.leaf(tab).or_else(|| s.second.leaf(tab)),
        }
    }
    fn leaf_mut(&mut self, tab: u64) -> Option<&mut PaneLeaf> {
        match self {
            Self::Leaf(l) => l.tabs.contains(&tab).then_some(l),
            Self::Split(s) => s.first.leaf_mut(tab).or_else(|| s.second.leaf_mut(tab)),
        }
    }
    pub fn leaves<'a>(&'a self, out: &mut Vec<&'a PaneLeaf>) {
        match self {
            Self::Leaf(l) => out.push(l),
            Self::Split(s) => {
                s.first.leaves(out);
                s.second.leaves(out);
            }
        }
    }
    fn first(&self) -> &PaneLeaf {
        match self {
            Self::Leaf(l) => l,
            Self::Split(s) => s.first.first(),
        }
    }
    fn find_mut(&mut self, id: u64) -> Option<&mut Self> {
        if self.id() == id {
            return Some(self);
        }
        match self {
            Self::Leaf(_) => None,
            Self::Split(s) => s.first.find_mut(id).or_else(|| s.second.find_mut(id)),
        }
    }
    pub fn id(&self) -> u64 {
        match self {
            Self::Leaf(l) => l.id,
            Self::Split(s) => s.id,
        }
    }
    fn divide(&mut self, other: Self, edge: Edge, id: u64) {
        let old = self.clone();
        let (first, second) = if edge.first() {
            (other, old)
        } else {
            (old, other)
        };
        *self = Self::Split(Box::new(PaneSplit {
            id,
            vertical: edge.vertical(),
            percent: 50,
            first,
            second,
        }));
    }
    // 只折叠失去最后一个标签的叶子，保留祖先和兄弟子树。
    fn remove(&mut self, tab: u64) -> bool {
        match self {
            Self::Leaf(l) => {
                if let Some(i) = l.tabs.iter().position(|&t| t == tab) {
                    l.tabs.remove(i);
                    if l.tabs.is_empty() {
                        return true;
                    }
                    if l.active == tab {
                        l.active = l.tabs[i.min(l.tabs.len() - 1)];
                    }
                }
            }
            Self::Split(s) => {
                if s.first.remove(tab) {
                    *self = s.second.clone();
                } else if s.second.remove(tab) {
                    *self = s.first.clone();
                }
            }
        }
        false
    }
    fn sibling(&self, tab: u64) -> Option<u64> {
        let Self::Split(s) = self else { return None };
        let (a, b) = if s.first.leaf(tab).is_some() {
            (&s.first, &s.second)
        } else {
            (&s.second, &s.first)
        };
        a.sibling(tab).or_else(|| Some(b.first().active))
    }
    fn swap(&mut self, tab: u64) -> bool {
        let Self::Split(s) = self else { return false };
        if s.first.swap(tab) || s.second.swap(tab) {
            return true;
        }
        if s.first.leaf(tab).is_some() || s.second.leaf(tab).is_some() {
            std::mem::swap(&mut s.first, &mut s.second);
            return true;
        }
        false
    }
    // 沿分隔线方向计算当前窗格中心，再在对侧找该点对应的叶子。
    fn center(&self, tab: u64, edge: Edge) -> f64 {
        let Self::Split(s) = self else { return 0.5 };
        let first = s.first.leaf(tab).is_some();
        let child = if first { &s.first } else { &s.second };
        let at = child.center(tab, edge);
        if s.vertical == edge.vertical() {
            return at;
        }
        let ratio = f64::from(s.percent) / 100.;
        if first {
            at * ratio
        } else {
            ratio + at * (1. - ratio)
        }
    }
    fn across(&self, edge: Edge, at: f64) -> u64 {
        match self {
            Self::Leaf(l) => l.active,
            Self::Split(s) if s.vertical == edge.vertical() => {
                let child = if edge.first() { &s.second } else { &s.first };
                child.across(edge, at)
            }
            Self::Split(s) => {
                let ratio = f64::from(s.percent) / 100.;
                if at < ratio {
                    s.first.across(edge, at / ratio)
                } else {
                    s.second.across(edge, (at - ratio) / (1. - ratio))
                }
            }
        }
    }
    fn neighbor(&self, tab: u64, edge: Edge) -> Option<u64> {
        let Self::Split(s) = self else { return None };
        let first = s.first.leaf(tab).is_some();
        let (a, b) = if first {
            (&s.first, &s.second)
        } else {
            (&s.second, &s.first)
        };
        a.neighbor(tab, edge).or_else(|| {
            (s.vertical == edge.vertical() && first != edge.first())
                .then(|| b.across(edge, a.center(tab, edge)))
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Workspan {
    pub id: u64,
    pub name: String,
    pub root: PaneNode,
    pub focus: Option<u64>,
}

impl Workspan {
    pub fn visible(&self, id: u64) -> bool {
        self.root.leaf(id).is_some_and(|l| l.active == id)
    }
    pub fn split(&self) -> bool {
        matches!(self.root, PaneNode::Split(_))
    }
    pub fn leaves(&self) -> Vec<&PaneLeaf> {
        let mut out = Vec::new();
        self.root.leaves(&mut out);
        out
    }
    pub fn tabs(&self) -> Vec<u64> {
        self.leaves()
            .into_iter()
            .flat_map(|l| l.tabs.iter().copied())
            .collect()
    }
    pub fn neighbor(&self, edge: Edge) -> Option<u64> {
        self.root.neighbor(self.focus?, edge)
    }
    pub fn title(&self) -> String {
        if self.name.is_empty() {
            format!("Workspan · {}", self.tabs().len())
        } else {
            self.name.clone()
        }
    }
    pub fn composite(&self) -> bool {
        self.split() || self.root.first().tabs.len() > 1
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Desktop {
    pub groups: Vec<Workspan>,
    pub selected: Option<u64>,
    #[serde(skip)]
    next: u64,
}

impl Desktop {
    fn alloc(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
    pub fn current(&self) -> Option<&Workspan> {
        self.groups.iter().find(|g| Some(g.id) == self.selected)
    }
    pub fn focus(&self) -> Option<u64> {
        self.current()?.focus
    }
    pub fn group(&self, tab: u64) -> Option<&Workspan> {
        self.groups.iter().find(|w| w.root.leaf(tab).is_some())
    }
    pub fn leaf(&self, tab: u64) -> Option<&PaneLeaf> {
        self.group(tab)?.root.leaf(tab)
    }
    pub fn tabs(&self) -> Vec<u64> {
        self.groups.iter().flat_map(Workspan::tabs).collect()
    }
    fn owner_mut(&mut self, tab: u64) -> Option<&mut Workspan> {
        self.groups.iter_mut().find(|w| w.root.leaf(tab).is_some())
    }
    pub fn activate(&mut self, tab: u64) -> bool {
        let Some(group) = self.owner_mut(tab) else {
            return false;
        };
        group.root.leaf_mut(tab).unwrap().active = tab;
        group.focus = Some(tab);
        self.selected = Some(group.id);
        true
    }
    pub fn add(&mut self, tab: u64, workspans: bool) {
        if self.activate(tab) {
            return;
        }
        if !workspans && !self.groups.is_empty() {
            let target = self
                .focus()
                .unwrap_or_else(|| self.groups[0].root.first().active);
            self.owner_mut(target)
                .unwrap()
                .root
                .leaf_mut(target)
                .unwrap()
                .tabs
                .push(tab);
            self.activate(tab);
            return;
        }
        let id = self.alloc();
        let root = PaneNode::single(self.alloc(), tab);
        self.groups.push(Workspan {
            id,
            name: String::new(),
            focus: Some(tab),
            root,
        });
        self.selected = Some(id);
    }
    pub fn remove(&mut self, tab: u64) {
        let Some(i) = self.groups.iter().position(|g| g.root.leaf(tab).is_some()) else {
            return;
        };
        let group = &mut self.groups[i];
        let leaf = group.root.leaf(tab).unwrap();
        let fallback = leaf
            .tabs
            .iter()
            .copied()
            .find(|&id| id != tab)
            .or_else(|| group.root.sibling(tab));
        if group.root.remove(tab) {
            let removed = self.groups.remove(i);
            if self.selected == Some(removed.id) {
                self.selected = self
                    .groups
                    .get(i)
                    .or_else(|| self.groups.last())
                    .map(|g| g.id);
            }
        } else if group.focus == Some(tab) {
            let candidate = fallback.unwrap_or_else(|| group.root.first().active);
            group.focus = Some(group.root.leaf(candidate).unwrap().active);
        }
    }
    pub fn replace(&mut self, tab: u64, new: u64) {
        if self.leaf(new).is_some() {
            return;
        }
        if let Some(w) = self.owner_mut(tab) {
            let l = w.root.leaf_mut(tab).unwrap();
            l.tabs
                .iter_mut()
                .filter(|v| **v == tab)
                .for_each(|v| *v = new);
            if l.active == tab {
                l.active = new
            }
            if w.focus == Some(tab) {
                w.focus = Some(new)
            }
        }
    }
    pub fn can_split(&self, tab: u64, pane: u64) -> bool {
        self.leaf(tab)
            .is_some_and(|l| l.id != pane || l.tabs.len() > 1)
    }
    fn node_mut(&mut self, id: u64) -> Option<&mut PaneNode> {
        self.groups.iter_mut().find_map(|g| g.root.find_mut(id))
    }
    pub fn percent(&mut self, id: u64, value: u8) {
        if let Some(PaneNode::Split(s)) = self.node_mut(id) {
            s.percent = value.clamp(20, 80);
        }
    }
    // 校验源和目标后再摘下标签。目标用窗格 ID，移动活动标签也不会丢失落点。
    pub fn place(&mut self, tab: u64, pane: u64, edge: Option<Edge>, before: Option<u64>) -> bool {
        let Some(PaneNode::Leaf(dest)) = self.node_mut(pane) else {
            return false;
        };
        if before.is_some_and(|b| b == tab || !dest.tabs.contains(&b)) {
            return false;
        }
        let Some(src) = self.leaf(tab) else {
            return false;
        };
        if (edge.is_some() && !self.can_split(tab, pane))
            || (edge.is_none() && src.id == pane && before.is_none())
        {
            return false;
        }
        self.remove(tab);
        if let Some(edge) = edge {
            let new = PaneNode::single(self.alloc(), tab);
            let split = self.alloc();
            self.node_mut(pane).unwrap().divide(new, edge, split);
        } else {
            let Some(PaneNode::Leaf(dest)) = self.node_mut(pane) else {
                return false;
            };
            let at = before
                .and_then(|b| dest.tabs.iter().position(|&t| t == b))
                .unwrap_or(dest.tabs.len());
            dest.tabs.insert(at, tab);
        }
        self.activate(tab)
    }
    pub fn merge_group(&mut self, id: u64, pane: u64, edge: Edge) -> bool {
        if !matches!(self.node_mut(pane), Some(PaneNode::Leaf(_))) {
            return false;
        }
        let Some(i) = self
            .groups
            .iter_mut()
            .position(|g| g.id == id && g.root.find_mut(pane).is_none())
        else {
            return false;
        };
        let source = self.groups.remove(i);
        let split = self.alloc();
        let tab = source.focus.unwrap_or_else(|| source.root.first().active);
        self.node_mut(pane)
            .unwrap()
            .divide(source.root, edge, split);
        self.activate(tab)
    }
    pub fn swap(&mut self, tab: u64) {
        if let Some(g) = self.owner_mut(tab) {
            g.root.swap(tab);
        }
    }
    pub fn merge_leaf(&mut self, tab: u64) {
        let Some(w) = self.group(tab) else { return };
        let Some(peer) = w.root.sibling(tab) else {
            return;
        };
        let pane = w.root.leaf(peer).unwrap().id;
        let tabs = w.root.leaf(tab).unwrap().tabs.clone();
        for id in tabs {
            self.place(id, pane, None, None);
        }
        self.activate(tab);
    }
    pub fn move_to_end(&mut self, tab: u64) {
        if let Some(w) = self.owner_mut(tab) {
            let l = w.root.leaf_mut(tab).unwrap();
            l.tabs.retain(|&t| t != tab);
            l.tabs.push(tab);
        }
    }
    pub fn reorder(&mut self, source: u64, target: u64, after: bool) {
        if let (Some(a), Some(b)) = (
            self.groups.iter().position(|g| g.id == source),
            self.groups.iter().position(|g| g.id == target),
        ) {
            if a == b {
                return;
            }
            let group = self.groups.remove(a);
            self.groups
                .insert(b + usize::from(after) - usize::from(a < b), group);
        }
    }
    pub fn detach(&mut self, tab: u64, before: Option<u64>) {
        if !self.group(tab).is_some_and(Workspan::composite) {
            return;
        }
        self.remove(tab);
        self.add(tab, true);
        if let Some(i) = self.groups.iter().position(|g| Some(g.id) == before) {
            let g = self.groups.pop().unwrap();
            self.groups.insert(i, g);
        }
    }
    pub fn separate(&mut self, tab: u64) {
        if let Some(g) = self.group(tab) {
            let ids = g.tabs();
            let i = self.groups.iter().position(|w| w.id == g.id).unwrap();
            self.groups.remove(i);
            for (offset, id) in ids.into_iter().enumerate() {
                self.add(id, true);
                let w = self.groups.pop().unwrap();
                self.groups.insert(i + offset, w);
            }
            self.activate(tab);
        }
    }
    pub fn ensure_tabs(&mut self, tabs: &[u64], workspans: bool) {
        let focus = self.focus();
        if !workspans && self.groups.len() > 1 {
            let keep = self.selected.or_else(|| self.groups.first().map(|g| g.id));
            let other: Vec<_> = self
                .groups
                .iter()
                .filter(|g| Some(g.id) != keep)
                .flat_map(Workspan::tabs)
                .collect();
            self.groups.retain(|g| Some(g.id) == keep);
            for id in other {
                self.add(id, false);
            }
        }
        for &id in tabs {
            if self.leaf(id).is_none() {
                self.add(id, workspans);
            }
        }
        if let Some(tab) = focus {
            self.activate(tab);
        }
    }
}

mod restore;
#[cfg(test)]
mod tests;
