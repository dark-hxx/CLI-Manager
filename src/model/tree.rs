//! 虚拟目录只操作工作区元数据；项目的磁盘路径和会话身份不随拖放改变。

use std::collections::{HashMap, HashSet};

use anyhow::{Result, anyhow, ensure};
use serde::Deserialize;

use super::{Folder, Project, Settings};

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name == name.trim()
        && !name.contains('/')
        && !name.chars().any(char::is_control)
}

impl Settings {
    pub fn folder(&self, id: u64) -> Option<&Folder> {
        self.folders.iter().find(|folder| folder.id == id)
    }

    pub fn folder_mut(&mut self, id: u64) -> Option<&mut Folder> {
        self.folders.iter_mut().find(|folder| folder.id == id)
    }

    fn nodes(&self) -> impl Iterator<Item = (u64, Option<u64>)> + '_ {
        self.folders
            .iter()
            .map(|f| (f.id, f.parent))
            .chain(self.projects.iter().map(|p| (p.id, p.parent)))
    }

    // order 只规定兄弟顺序，移动一个目录无需重写后代的排序或父级。
    pub fn child_ids(&self, parent: Option<u64>) -> Vec<u64> {
        let children: HashSet<_> = self
            .nodes()
            .filter_map(|(id, owner)| (owner == parent).then_some(id))
            .collect();
        self.order
            .iter()
            .copied()
            .filter(|id| children.contains(id))
            .collect()
    }

    pub fn project_ids_in(&self, folder: u64) -> Vec<u64> {
        let parents: HashMap<_, _> = self.nodes().collect();
        let mut children: HashMap<_, _> = self.folders.iter().map(|f| (f.id, Vec::new())).collect();
        for id in &self.order {
            if let Some(Some(parent)) = parents.get(id)
                && let Some(items) = children.get_mut(parent)
            {
                items.push(*id);
            }
        }
        let mut stack = Vec::new();
        let mut projects = Vec::new();
        if let Some(root) = children.get_mut(&folder) {
            stack.extend(root.drain(..).rev());
        }
        while let Some(id) = stack.pop() {
            if let Some(items) = children.get_mut(&id) {
                stack.extend(items.drain(..).rev());
            } else {
                projects.push(id);
            }
        }
        projects
    }

    pub fn expand_ancestors(&mut self, mut parent: Option<u64>) {
        for _ in 0..self.folders.len() {
            let Some(folder) = parent.and_then(|id| self.folder_mut(id)) else {
                break;
            };
            folder.collapsed = false;
            parent = folder.parent;
        }
    }

    fn check_name(&self, id: Option<u64>, name: &str, parent: Option<u64>) -> Result<()> {
        ensure!(
            valid_name(name),
            self.lang.t(
                "请输入有效的目录名，不能包含 / 或控制字符",
                "Enter a name without / or control characters"
            )
        );
        ensure!(
            !self
                .folders
                .iter()
                .any(|f| Some(f.id) != id && f.parent == parent && f.name == name),
            self.lang.t(
                "同级目录名称已存在",
                "A folder with this name already exists here"
            )
        );
        Ok(())
    }

    pub fn create_folder(&mut self, name: String, parent: Option<u64>) -> Result<u64> {
        let name = name.trim();
        self.check_name(None, name, parent)?;
        ensure!(
            parent.is_none_or(|id| self.folder(id).is_some()),
            self.lang.t("父目录不存在", "Parent folder not found")
        );
        let id = self.allocate();
        self.folders.push(Folder {
            id,
            name: name.into(),
            parent,
            collapsed: false,
            icon: None,
            color: None,
        });
        self.order.push(id);
        Ok(id)
    }

    pub fn edit_folder(
        &mut self,
        id: u64,
        name: String,
        parent: Option<u64>,
        color: Option<u32>,
    ) -> Result<()> {
        let name = name.trim();
        self.check_name(Some(id), name, parent)?;
        ensure!(
            color.is_none_or(|rgb| rgb <= 0xffffff),
            self.lang.t("颜色无效", "Invalid color")
        );
        let missing = self.lang.t("目录不存在", "Folder not found");
        let folder = self.folder(id).ok_or_else(|| anyhow!(missing))?;
        // 同级编辑不改变位置。跨目录时只检查最终名称，允许同时改名和移动。
        if folder.parent != parent {
            self.relocate(id, parent, None)?;
        }
        let folder = self.folder_mut(id).ok_or_else(|| anyhow!(missing))?;
        folder.name = name.into();
        folder.color = color;
        Ok(())
    }

    pub fn move_node(&mut self, id: u64, parent: Option<u64>, before: Option<u64>) -> Result<()> {
        if let Some(folder) = self.folder(id) {
            self.check_name(Some(id), &folder.name, parent)?;
        }
        self.relocate(id, parent, before)
    }

    fn relocate(&mut self, id: u64, parent: Option<u64>, before: Option<u64>) -> Result<()> {
        let missing = self
            .lang
            .t("项目或目录不存在", "Project or folder not found");
        let mut ancestor = parent;
        let mut remaining = self.folders.len();
        while let Some(owner) = ancestor {
            ensure!(
                owner != id && remaining > 0,
                self.lang.t(
                    "目录不能移入自身或子目录",
                    "Cannot move a folder into itself or a descendant"
                )
            );
            remaining -= 1;
            ancestor = self.folder(owner).ok_or_else(|| anyhow!(missing))?.parent;
        }
        let source = self
            .order
            .iter()
            .position(|&item| item == id)
            .ok_or_else(|| anyhow!(missing))?;
        let target = if let Some(anchor) = before {
            ensure!(
                self.nodes().any(|node| node == (anchor, parent)),
                self.lang
                    .t("目标位置已失效", "Destination no longer exists")
            );
            self.order
                .iter()
                .position(|&item| item == anchor)
                .ok_or_else(|| anyhow!(missing))?
        } else {
            self.order.len()
        };
        if let Some(folder) = self.folder_mut(id) {
            folder.parent = parent;
        } else {
            self.project_mut(id).ok_or_else(|| anyhow!(missing))?.parent = parent;
        }
        self.order.remove(source);
        self.order.insert(target - usize::from(source < target), id);
        Ok(())
    }

    // 解散时把直接子项整体放回原目录的位置；不移除任何项目、记录或磁盘文件。
    pub fn remove_folder(&mut self, id: u64) {
        let Some(index) = self.folders.iter().position(|f| f.id == id) else {
            return;
        };
        let children = self.child_ids(Some(id));
        let promoted: HashSet<_> = children.iter().copied().collect();
        self.order.retain(|item| !promoted.contains(item));
        if let Some(index) = self.order.iter().position(|&item| item == id) {
            self.order.splice(index..=index, children);
        }
        let parent = self.folders.remove(index).parent;
        for project in self.projects.iter_mut().filter(|p| p.parent == Some(id)) {
            project.parent = parent;
        }
        let mut names: HashSet<_> = self
            .folders
            .iter()
            .filter(|f| f.parent == parent)
            .map(|f| f.name.clone())
            .collect();
        let mut conflicts = Vec::new();
        for folder in self.folders.iter_mut().filter(|f| f.parent == Some(id)) {
            folder.parent = parent;
            if !names.insert(folder.name.clone()) {
                conflicts.push(folder);
            }
        }
        // 保留所有无冲突的原名，再为冲突项分配尚未使用的序号。
        for folder in conflicts {
            let mut suffix = 2;
            while !names.insert(format!("{} ({suffix})", folder.name)) {
                suffix += 1;
            }
            folder.name.push_str(&format!(" ({suffix})"));
        }
    }

    pub(super) fn validate_tree(&self, ids: &mut HashSet<u64>) -> Result<()> {
        let mut names = HashSet::new();
        let mut parents = HashMap::new();
        for folder in &self.folders {
            ensure!(
                folder.id > 0
                    && ids.insert(folder.id)
                    && valid_name(&folder.name)
                    && names.insert((folder.parent, &folder.name))
                    && folder.color.is_none_or(|rgb| rgb <= 0xffffff),
                "invalid folder"
            );
            parents.insert(folder.id, folder.parent);
        }
        let mut order: HashSet<_> = self.order.iter().copied().collect();
        ensure!(
            order.len() == self.order.len()
                && self.nodes().all(|(id, _)| order.remove(&id))
                && order.is_empty(),
            "invalid tree order"
        );

        // 扁平化持久化 + 迭代校验，不递归反序列化、不限制有效层数。
        let mut checked = HashSet::new();
        let mut trail = Vec::new();
        for (_, parent) in self.nodes() {
            let mut cursor = parent;
            while let Some(id) = cursor {
                if checked.contains(&id) {
                    break;
                }
                ensure!(trail.len() < parents.len(), "invalid folder cycle");
                trail.push(id);
                cursor = *parents
                    .get(&id)
                    .ok_or_else(|| anyhow!("missing parent folder"))?;
            }
            checked.extend(trail.drain(..));
        }
        Ok(())
    }

    pub(super) fn from_grouped(raw: serde_json::Value) -> Result<Self> {
        #[derive(Deserialize)]
        struct GroupedProject {
            #[serde(default)]
            group: String,
            #[serde(flatten)]
            project: Project,
        }
        #[derive(Deserialize)]
        struct GroupedWorkspace {
            #[serde(default)]
            projects: Vec<GroupedProject>,
            #[serde(default)]
            collapsed: HashSet<String>,
            #[serde(flatten)]
            settings: Settings,
        }

        let old: GroupedWorkspace = serde_json::from_value(raw)?;
        let mut state = old.settings;
        ensure!(
            state.folders.is_empty() && state.order.is_empty(),
            "invalid v2 tree"
        );
        // 历史 sequence 可能缺失或已落后，分配新目录编号前先保护所有现有 ID。
        state.sequence = old
            .projects
            .iter()
            .map(|p| p.project.id)
            .chain(state.providers.iter().map(|p| p.id))
            .fold(state.sequence, u64::max);
        let mut by_name = HashMap::new();
        for entry in old.projects {
            let mut project = entry.project;
            project.parent = None;
            let mut path = String::new();
            for name in entry
                .group
                .split('/')
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if !old.collapsed.is_empty() {
                    if !path.is_empty() {
                        path.push('/');
                    }
                    path.push_str(name);
                }
                let key = (project.parent, name.to_owned());
                let id = if let Some(&existing) = by_name.get(&key) {
                    existing
                } else {
                    ensure!(state.sequence < u64::MAX - 1_000_000, "invalid id");
                    let id = state.allocate();
                    state.folders.push(Folder {
                        id,
                        name: name.into(),
                        parent: project.parent,
                        collapsed: old.collapsed.contains(&path),
                        icon: None,
                        color: None,
                    });
                    by_name.insert(key, id);
                    id
                };
                project.parent = Some(id);
            }
            state.order.push(project.id);
            state.projects.push(project);
        }
        // v2 先列原项目、再按字典序列子目录。失效的旧折叠路径不应凭空创建目录。
        state.folders.sort_by(|a, b| a.name.cmp(&b.name));
        state.order.extend(state.folders.iter().map(|f| f.id));
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Language, Panel, Tool, VERSION};
    use serde_json::json;
    use std::fs;

    #[test]
    fn v2_migration_preserves_profiles_history_and_nested_groups() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("workspace.json");
        let backup = file.with_extension("v2.json");
        let path = dir.path();
        let raw = serde_json::to_vec_pretty(&json!({
            "version": 2, "sequence": 1, "lang": "English", "panel": "Git",
            "projects": [
                {"id": 5, "name":"one", "path":path, "group":"Work/Team", "codex":42, "pinned":true, "tool":"Codex"},
                {"id": 6, "name":"two", "path":path, "group":"Home/Team"},
                {"id": 7, "name":"three", "path":path, "group":"Work/Team"},
                {"id": 8, "name":"four", "path":path, "group":""}
            ],
            "last": 7,
            "history":[{"project":5,"tool":"Codex","when":"2026-12-10 13:46"}],
            "providers":[{"id":42, "name":"demo", "tool":"Codex","target":"test"}],
            "collapsed":["Work/Team","Deleted"]
        }))?;
        fs::write(&file, &raw)?;
        let state = Settings::load(&file)?;
        assert_eq!(fs::read(&file)?, raw);
        assert!(!backup.try_exists()?);
        assert_eq!(state.folders.len(), 4);
        assert!(state.folders.iter().all(|f| f.id > 42));
        assert_eq!(state.sequence, 46);
        let home = state.folders.iter().find(|f| f.name == "Home").unwrap().id;
        let work = state.folders.iter().find(|f| f.name == "Work").unwrap().id;
        assert_eq!(state.child_ids(None), [8, home, work]);
        assert_eq!(state.project_ids_in(home), [6]);
        assert_eq!(state.project_ids_in(work), [5, 7]);
        let team = state.project(5).unwrap().parent.unwrap();
        assert!(state.folder(team).unwrap().collapsed);
        assert_eq!(state.folders.iter().filter(|f| f.collapsed).count(), 1);

        fs::write(&backup, b"previous")?;
        assert!(state.save(&file).is_err());
        assert_eq!(fs::read(&file)?, raw);
        assert_eq!(fs::read(&backup)?, b"previous");
        fs::rename(&backup, path.join("previous.json"))?;
        state.save(&file)?;
        let mut reopened = Settings::load(&file)?;
        assert_eq!(reopened.version, VERSION);
        assert_eq!(reopened.lang, Language::English);
        assert_eq!(reopened.panel, Some(Panel::Git));
        assert_eq!(reopened.last, Some(7));
        assert_eq!(reopened.history[0].project, 5);
        assert_eq!(reopened.order, state.order);
        let pinned = reopened.project(5).unwrap();
        assert!(pinned.pinned);
        assert_eq!(pinned.parent, Some(team));
        assert_eq!(pinned.tool, Some(Tool::Codex));
        assert_eq!(reopened.provider(pinned, Tool::Codex).unwrap().id, 42);
        assert_eq!(reopened.create_folder("new".into(), None)?, 47);
        reopened.save(&file)?;
        assert_eq!(fs::read(&backup)?, raw);
        Ok(())
    }

    #[test]
    fn node_icons_roundtrip_without_changing_the_launch_tool() -> Result<()> {
        let mut state = Settings::default();
        let folder = state.create_folder("团队".into(), None)?;
        let project = state.select(std::env::current_dir()?);
        let previous = serde_json::to_vec(&state)?;
        let mut state = Settings::from_bytes(&previous)?;
        assert!(state.project(project).unwrap().icon.is_none());
        assert!(state.folder(folder).unwrap().icon.is_none());
        state.folder_mut(folder).unwrap().icon = Some("brand-feishu".into());
        let item = state.project_mut(project).unwrap();
        item.tool = Some(Tool::Codex);
        item.icon = Some("crush".into());
        let mut restored = Settings::from_bytes(&serde_json::to_vec(&state)?)?;
        let group = restored.folder(folder).unwrap();
        assert_eq!(group.icon.as_deref(), Some("brand-feishu"));
        let item = restored.project(project).unwrap();
        assert_eq!(item.icon.as_deref(), Some("crush"));
        assert_eq!(item.default_app(), Some(Tool::Codex));
        restored.project_mut(project).unwrap().icon = None;
        let reset = Settings::from_bytes(&serde_json::to_vec(&restored)?)?;
        assert!(reset.project(project).unwrap().icon.is_none());
        assert_eq!(
            reset.project(project).unwrap().default_app(),
            Some(Tool::Codex)
        );
        Ok(())
    }

    #[test]
    fn empty_folders_and_deep_nesting_roundtrip_without_depth_limit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("workspace.json");
        let mut state = Settings::default();
        let root = state.create_folder("  根目录 ".into(), None)?;
        let empty = state.create_folder("空".into(), Some(root))?;
        let mut folder = root;
        for _ in 0..150 {
            folder = state.create_folder("child".into(), Some(folder))?;
            state.folder_mut(folder).unwrap().collapsed = true;
        }
        let project = state.select(dir.path().into());
        state.move_node(project, Some(folder), None)?;
        state.project_mut(project).unwrap().color = Some(0x123456);
        state.save(&file)?;
        let mut reopened = Settings::load(&file)?;
        assert_eq!(reopened.folder(root).unwrap().name, "根目录");
        assert!(reopened.folder(empty).is_some());
        assert!(reopened.project_ids_in(empty).is_empty());
        assert_eq!(reopened.project_ids_in(root), [project]);
        assert_eq!(reopened.project(project).unwrap().color, Some(0x123456));
        assert!(reopened.folder(folder).unwrap().collapsed);
        reopened.expand_ancestors(Some(folder));
        assert!(reopened.folders.iter().all(|f| !f.collapsed));
        Ok(())
    }

    #[test]
    fn move_and_rename_keep_sibling_order_and_reject_invalid_destinations() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut state = Settings::default();
        let a = state.create_folder("A".into(), None)?;
        let b = state.create_folder("B".into(), None)?;
        let child = state.create_folder("A".into(), Some(b))?;
        let p = state.select(dir.path().join("first"));
        let q = state.select(dir.path().join("second"));
        state.move_node(p, Some(b), Some(child))?;
        state.move_node(q, Some(child), None)?;
        assert_eq!(state.project_ids_in(b), [p, q]);
        state.move_node(p, Some(b), None)?;
        assert_eq!(state.child_ids(Some(b)), [child, p]);
        assert_eq!(state.project_ids_in(b), [q, p]);
        state.move_node(p, None, Some(a))?;
        state.move_node(a, None, Some(p))?;
        assert_eq!(state.child_ids(None), [a, p, b]);

        let before = serde_json::to_vec(&state)?;
        assert!(state.move_node(b, Some(child), None).is_err());
        assert!(state.move_node(b, Some(b), None).is_err());
        assert!(state.move_node(child, None, None).is_err());
        assert!(state.move_node(child, Some(p), None).is_err());
        assert!(state.move_node(q, None, Some(child)).is_err());
        assert!(state.move_node(99, None, None).is_err());
        assert!(state.edit_folder(a, "B".into(), None, None).is_err());
        assert!(
            state
                .edit_folder(a, "C".into(), Some(b), Some(0x1000000))
                .is_err()
        );
        assert!(state.create_folder("A".into(), None).is_err());
        assert!(state.create_folder("ok".into(), Some(99)).is_err());
        for invalid in [" ", "a/b", "a\nb"] {
            assert!(state.create_folder(invalid.into(), None).is_err());
        }
        assert_eq!(serde_json::to_vec(&state)?, before);

        state.edit_folder(child, "C".into(), None, Some(0xffffff))?;
        assert_eq!(state.project_ids_in(child), [q]);
        state.move_node(child, None, Some(p))?;
        state.edit_folder(child, "D".into(), None, Some(0))?;
        assert_eq!(state.child_ids(None), [a, child, p, b]);
        assert_eq!(state.folder(child).unwrap().color, Some(0));
        state.validate()?;
        Ok(())
    }

    #[test]
    fn dissolve_promotes_children_in_place_without_deleting_projects_or_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let marker = dir.path().join("keep.txt");
        fs::write(&marker, b"keep")?;
        let mut state = Settings::default();
        let first = state.create_folder("Team".into(), None)?;
        let group = state.create_folder("Group".into(), None)?;
        let last = state.create_folder("Last".into(), None)?;
        let child = state.create_folder("Team".into(), Some(group))?;
        let sibling = state.create_folder("Team (2)".into(), Some(group))?;
        let project = state.select(dir.path().into());
        state.move_node(project, Some(group), Some(sibling))?;
        let nested = state.select(dir.path().join("nested"));
        state.move_node(nested, Some(child), None)?;
        state.record(nested, Tool::PowerShell);
        state.remove_folder(group);
        assert!(state.folder(group).is_none());
        assert_eq!(
            state.child_ids(None),
            [first, child, project, sibling, last]
        );
        assert_eq!(state.folder(child).unwrap().name, "Team (3)");
        assert_eq!(state.folder(sibling).unwrap().name, "Team (2)");
        assert_eq!(state.project_ids_in(child), [nested]);
        assert_eq!(state.history[0].project, nested);
        assert_eq!(state.last, Some(nested));
        assert_eq!(state.project(project).unwrap().path, dir.path());
        assert_eq!(fs::read(marker)?, b"keep");
        state.validate()?;
        Ok(())
    }

    #[test]
    fn corrupt_trees_are_rejected_on_load_and_before_replace() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("workspace.json");
        let mut state = Settings::default();
        let root = state.create_folder("root".into(), None)?;
        let child = state.create_folder("child".into(), Some(root))?;
        let project = state.select(dir.path().into());
        let valid = serde_json::to_vec(&state)?;
        let mut invalid = Vec::new();
        for order in [
            vec![root, child],
            vec![root, child, project, project],
            vec![root, project, 99],
        ] {
            invalid.push(Settings {
                order,
                ..state.clone()
            });
        }
        for change in [
            |s: &mut Settings| s.folders[0].id = s.projects[0].id,
            |s: &mut Settings| s.folders[0].parent = Some(s.folders[1].id),
            |s: &mut Settings| s.folders[1].parent = Some(s.projects[0].id),
            |s: &mut Settings| s.projects[0].parent = Some(99),
            |s: &mut Settings| s.folders[0].color = Some(0x1000000),
            |s: &mut Settings| s.projects[0].color = Some(0x1000000),
        ] {
            let mut broken = state.clone();
            change(&mut broken);
            invalid.push(broken);
        }
        for broken in invalid {
            fs::write(&file, &valid)?;
            assert!(broken.save(&file).is_err());
            assert_eq!(fs::read(&file)?, valid);
            let bytes = serde_json::to_vec(&broken)?;
            fs::write(&file, &bytes)?;
            assert!(Settings::load(&file).is_err());
            assert_eq!(fs::read(&file)?, bytes);
        }
        Ok(())
    }
}
