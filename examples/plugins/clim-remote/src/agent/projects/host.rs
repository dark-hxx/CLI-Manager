//! 桌面版的项目树归宿主管，这里只保存已共享部分的副本。
use super::{
    EnvVars, ProjectStore, StoredFolder, StoredProject, clean_group, clean_label, replace, rules,
};
use clim_plugin_sdk::{ProjectRef, bridge::RpcError};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct HostFolder {
    id: u64,
    path: Vec<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    color: Option<u32>,
}

/// 宿主给出的已共享部分。旧宿主只发项目。
#[derive(Deserialize)]
pub struct HostTree {
    projects: Vec<ProjectRef>,
    #[serde(default)]
    pinned: Option<Vec<u64>>,
    #[serde(default)]
    folders: Option<Vec<HostFolder>>,
}

impl HostTree {
    pub fn parse(value: &Value) -> Result<Self, RpcError> {
        Self::deserialize(value)
            .map_err(|_| rules::refused("项目清单格式不对", "The project list is malformed"))
    }
}

impl ProjectStore {
    pub fn bound_projects(&self) -> Vec<u64> {
        self.projects
            .iter()
            .filter_map(|p| p.host_project_id)
            .collect()
    }

    pub fn bound_folders(&self) -> Vec<u64> {
        self.folders
            .iter()
            .filter_map(|f| f.host_folder_id)
            .collect()
    }

    /// 让已共享的项目和目录跟上本机项目树，以本机为准。
    ///
    /// 只改本机项目号相同的记录，不新增、不改路径；这批记录按给定顺序占用它们原有的位置。
    /// `asked` 是询问宿主时已知的目录：其中没有返回的就是已删除的，不在其中的是之后新建的，要留着。
    /// 返回是否有变化。
    pub fn follow_tree(&mut self, tree: &HostTree, asked: &[u64]) -> Result<bool, RpcError> {
        let rows = &tree.projects;
        let rank = |p: &StoredProject| {
            let id = p.host_project_id?;
            rows.iter().position(|r| r.id == id)
        };
        let mut projects = self.projects.clone();
        let slots: Vec<usize> = (0..projects.len())
            .filter(|&i| rank(&projects[i]).is_some())
            .collect();
        let mut batch: Vec<_> = slots.iter().map(|&i| projects[i].clone()).collect();
        let mut changed = !batch.is_sorted_by_key(rank);
        batch.sort_by_key(rank);
        for project in &mut batch {
            let Some(row) = rank(project).map(|i| &rows[i]) else {
                continue;
            };
            let clean = |s: &Option<String>, max| s.as_deref().and_then(|s| clean_label(s, max));
            let name =
                clean_label(&row.name, rules::MAX_NAME).unwrap_or_else(|| project.name.clone());
            changed |= replace(&mut project.name, name);
            changed |= replace(&mut project.group, clean_group(&row.group));
            changed |= replace(&mut project.default_tool, clean(&row.tool, 32));
            changed |= replace(&mut project.icon, clean(&row.icon, 64));
            changed |= replace(&mut project.color, row.color);
            if let Some(pinned) = &tree.pinned {
                changed |= replace(&mut project.pinned, pinned.contains(&row.id));
            }
        }
        for (slot, project) in slots.into_iter().zip(batch) {
            projects[slot] = project;
        }
        let mut folders = self.folders.clone();
        if let Some(rows) = &tree.folders {
            let mut next: Vec<_> = rows
                .iter()
                .map(|f| StoredFolder {
                    path: clean_group(&f.path),
                    icon: f.icon.as_deref().and_then(|s| clean_label(s, 64)),
                    color: f.color,
                    host_folder_id: Some(f.id),
                })
                .collect();
            next.extend(
                folders
                    .iter()
                    .filter(|f| {
                        f.host_folder_id.is_none_or(|id| {
                            !asked.contains(&id) && rows.iter().all(|row| row.id != id)
                        })
                    })
                    .cloned(),
            );
            changed |= replace(&mut folders, next);
        }
        if changed {
            self.commit(projects, folders)?;
        }
        Ok(changed)
    }

    pub fn follow_host(&mut self, rows: &[ProjectRef]) -> Result<bool, RpcError> {
        let tree = HostTree {
            projects: rows.to_vec(),
            pinned: None,
            folders: None,
        };
        self.follow_tree(&tree, &[])
    }

    /// 收下宿主刚新建的项目；其余信息随后由 `follow_tree` 补齐。
    pub fn adopt(&mut self, host_id: u64, path: &str) -> Result<String, RpcError> {
        self.add_with_host_id(path.as_ref(), None, Some(host_id), false)
            .map(|p| p.id)
            .map_err(|_| {
                rules::refused(
                    "项目已在对方电脑上新建，但没能共享过来，请在那台电脑上共享它",
                    "The project was created on the remote computer but could not be shared; share it from there",
                )
            })
    }

    pub fn set_path(&mut self, id: &str, path: &str) -> Result<(), RpcError> {
        let path = rules::directory(path)?;
        let mut projects = self.projects.clone();
        if let Some(project) = projects.iter_mut().find(|p| p.id == id)
            && replace(&mut project.path, path)
        {
            self.commit(projects, self.folders.clone())?;
        }
        Ok(())
    }
}

/// 宿主给出的启动配置。只留在内存里，不写进清单，也不发给主控端。
pub fn launch_profile(reply: &Value) -> StoredProject {
    let text = |key: &str| reply[key].as_str().map(str::to_owned);
    StoredProject {
        default_tool: text("tool"),
        shell: text("shell"),
        args: text("args").unwrap_or_default(),
        startup_cmd: text("startupCmd").unwrap_or_default(),
        env: EnvVars::deserialize(&reply["env"]).unwrap_or_default(),
        ..StoredProject::default()
    }
}
