use super::*;

pub(super) fn profile_name(info: &Value, tool: &str, id: Option<&str>) -> String {
    let Ok(a) = agent(info, tool) else {
        return "—".into();
    };
    let id = id.or_else(|| a["defaultProfile"].as_str());
    let name = a["profiles"]
        .as_array()
        .and_then(|items| items.iter().find(|v| v["id"].as_str() == id))
        .and_then(|p| p["name"].as_str());
    clean(name.or(id).unwrap_or("Core default"), 45)
}

const PAGE: usize = 21;

#[derive(Clone, PartialEq)]
pub(super) struct Project {
    id: String,
    name: String,
    path: String,
}

fn available(c: &Client) -> Result<Vec<Project>> {
    list(&c.get("/projects")?)?
        .iter()
        .map(|r| {
            Ok(Project {
                id: key(&r["id"])?.to_owned(),
                name: text(&r["name"]).to_owned(),
                path: text(&r["path"]).to_owned(),
            })
        })
        .collect()
}

impl Choices {
    pub(crate) fn project_card(&mut self, c: &Client, local: u64, mut v: View) -> View {
        let active = c.bindings.get(&local).map(|b| b.project.clone());
        if active != self.displayed_project {
            self.edit_binding = false;
            self.pending = None;
            self.project_page = 0;
            self.project_query.clear();
            self.displayed_project = active;
            self.invalidate_history();
            self.query.clear();
            self.agent_filter = None;
            self.clear_details();
            self.session_page = 0;
        }
        match available(c) {
            Ok(projects) => {
                if self.displayed_project.is_some()
                    && !projects
                        .iter()
                        .any(|p| Some(&p.id) == self.displayed_project.as_ref())
                {
                    self.edit_binding = true;
                }
                v = self.project_options(projects, v);
            }
            Err(_) => {
                self.edit_binding = true;
                self.pending = None;
                self.projects.clear();
                v.0.body.push_str(self.t(
                    "\n项目列表暂不可用，请刷新。",
                    "\nProject list unavailable. Refresh to retry.",
                ));
            }
        }
        if self.displayed_project.is_some() && self.pending.is_none() && self.edit_binding {
            v = v.action(
                "bind.edit",
                self.t("收起绑定设置", "Close binding settings"),
            );
            v = v.confirm(
                "unbind",
                self.t("解除绑定 · 不停止会话", "Unbind · keep sessions"),
            );
        }
        v
    }

    fn project_options(&mut self, mut projects: Vec<Project>, mut v: View) -> View {
        // Keep the active project visible on the first page, even when its Core
        // sort order changes. A filtered-out binding remains in the summary.
        if let Some(active) = &self.displayed_project {
            if let Some(at) = projects.iter().position(|p| &p.id == active) {
                projects[..=at].rotate_right(1);
                let bound = &projects[0];
                v.0.body = format!(
                    "{} · {}\n{}",
                    self.t("已绑定", "Bound"),
                    clean(&bound.name, 54),
                    clean(&bound.path, 136)
                );
                if !self.edit_binding {
                    return v.action("bind.edit", self.t("更改绑定", "Change binding"));
                }
            } else {
                v.0.body.push_str(self.t(
                    "\n绑定的项目已不在内核中，请改选项目，或解除绑定后重新同步。",
                    "\nCore project missing. Choose another project or unbind and sync again.",
                ));
            }
        }
        if projects.is_empty() {
            self.projects.clear();
            self.pending = None;
            self.project_query.clear();
            if self.displayed_project.is_none() {
                v.0.body.push_str(self.t(
                    "\n内核暂无项目，请先同步或添加目录。",
                    "\nNo Core projects yet. Sync or add a directory.",
                ));
            }
            return v;
        }
        let total = projects.len();
        if total > PAGE || !self.project_query.is_empty() {
            let hint = clean(&self.project_query, 96);
            v = v.input(
                "bind.search",
                self.t("查找内核项目", "Find Core projects"),
                if hint.is_empty() {
                    self.t("项目名称或目录", "Project name or path")
                } else {
                    &hint
                },
            );
            if !self.project_query.is_empty() {
                let query = self.project_query.to_lowercase();
                projects.retain(|p| {
                    p.name.to_lowercase().contains(&query) || p.path.to_lowercase().contains(&query)
                });
                v = v.action("bind.clear", self.t("清空项目筛选", "Clear project filter"));
                v.0.body.push_str(&format!(
                    "\n{} {}/{}",
                    self.t("匹配项目", "Matches"),
                    projects.len(),
                    total
                ));
                if projects.is_empty() {
                    self.projects.clear();
                    self.pending = None;
                    return v;
                }
            }
        }
        let count = projects.len();
        let pages = count.div_ceil(PAGE);
        self.project_page = self.project_page.min(pages - 1);
        self.projects = projects
            .into_iter()
            .skip(self.project_page * PAGE)
            .take(PAGE)
            .collect();
        if self
            .pending
            .as_ref()
            .is_some_and(|p| !self.projects.contains(p))
        {
            self.pending = None;
            v.0.body.push_str(self.t(
                "\n目录已变化，请重新选择。",
                "\nProjects changed. Select again.",
            ));
        }
        let mut current = "unset".to_string();
        let selected = self
            .pending
            .as_ref()
            .map(|p| &p.id)
            .or(self.displayed_project.as_ref());
        let mut options = vec![(
            "unset".into(),
            self.t("选择已有项目", "Select a project").into(),
        )];
        for (i, p) in self.projects.iter().enumerate() {
            let value = format!("p.{i}");
            if Some(&p.id) == selected {
                current = value.clone();
            }
            options.push((
                value,
                format!("{} · {}", clean(&p.name, 42), clean(&p.path, 70)),
            ));
        }
        v = v.choice(
            "bind.project",
            self.t("内核项目", "Core project"),
            &current,
            options,
        );
        if let Some(p) = &self.pending {
            v.0.body.push_str(&format!(
                "\n{}: {}\n{}",
                self.t("待绑定", "Pending"),
                clean(&p.name, 60),
                clean(&p.path, 220)
            ));
            let label = if self.displayed_project.is_some() {
                self.t("切换项目绑定", "Change project binding")
            } else {
                self.t("绑定此项目", "Bind project")
            };
            v = v
                .confirm("bind.apply", label)
                .action("bind.cancel", self.t("取消", "Cancel"));
        }
        self.paging(
            v,
            "bind.page",
            self.t("项目", "Projects"),
            self.project_page,
            pages,
        )
    }

    pub(super) fn bind(
        &mut self,
        c: &mut Client,
        local: u64,
        id: &str,
        value: Option<&str>,
    ) -> Result<Option<String>> {
        if let Some(n) = id.strip_prefix("bind.page.") {
            self.project_page = n.parse()?;
            self.pending = None;
            return Ok(None);
        }
        match id {
            "bind.edit" => {
                self.edit_binding = !self.edit_binding;
                self.project_page = 0;
                self.project_query.clear();
                self.pending = None;
                Ok(None)
            }
            "bind.search" | "bind.clear" => {
                let query = if id == "bind.clear" {
                    ""
                } else {
                    value.context("Missing search")?.trim()
                };
                ensure!(
                    query.len() <= 96 && !query.chars().any(char::is_control),
                    "搜索词不能超过 96 字节或包含控制符 / Invalid search (96 bytes max)"
                );
                self.project_query = query.to_owned();
                self.project_page = 0;
                self.pending = None;
                Ok(None)
            }
            "bind.project" | "bind.cancel" => {
                self.pending = match value {
                    None | Some("unset") => None,
                    Some(value) => {
                        let index = value
                            .strip_prefix("p.")
                            .context("Invalid project")?
                            .parse::<usize>()?;
                        let project = self
                            .projects
                            .get(index)
                            .context("项目已变化，请重新选择 / Project changed; select again")?;
                        (Some(&project.id) != self.displayed_project.as_ref())
                            .then(|| project.clone())
                    }
                };
                Ok(None)
            }
            "unbind" => {
                c.bindings.remove(&local);
                c.save()?;
                Ok(Some(
                    self.t("已解除绑定，未停止或删除会话。", "Unbound. Sessions kept.")
                        .into(),
                ))
            }
            "bind.apply" => {
                let p = self.pending.take().context("请重新选择 / Select again")?;
                ensure!(
                    available(c)?.contains(&p),
                    "目录已变化，请重新选择 / Project changed"
                );
                self.edit_binding = false;
                c.bindings.insert(
                    local,
                    Binding {
                        project: p.id,
                        name: clean(&p.name, 100),
                        ..Default::default()
                    },
                );
                c.save()?;
                Ok(Some(
                    self.t(
                        "项目已绑定，可查看会话历史。手机端请刷新项目列表。",
                        "Project bound. History is available. Refresh projects on your phone.",
                    )
                    .into(),
                ))
            }
            _ => bail!("Unknown project action"),
        }
    }
}

#[test]
fn bound_project_is_visible_and_search_does_not_retarget_a_binding() {
    let items = (0..=PAGE)
        .map(|n| Project {
            id: n.to_string(),
            name: format!("Repo {n}"),
            path: format!("F:/Code/项目{n}"),
        })
        .collect::<Vec<_>>();
    let mut state = Choices {
        displayed_project: Some(PAGE.to_string()),
        ..Choices::default()
    };
    let panel = || View::new("Projects", "old name");
    let view = state.project_options(items.clone(), panel());
    let bound = format!("已绑定 · Repo {PAGE}");
    assert!(view.0.body.contains(&bound));
    assert!(view.0.actions.iter().any(|a| a.id == "bind.edit"));
    assert!(view.1.controls.is_empty());
    state.edit_binding = true;
    state.project_options(items.clone(), panel());
    assert_eq!(state.projects[0].id, PAGE.to_string());
    state.project_query = "code/项目7".into();
    let view = state.project_options(items.clone(), panel());
    assert_eq!(state.projects.len(), 1);
    assert_eq!(state.projects[0].name, "Repo 7");
    assert!(view.0.body.contains(&bound));
    assert!(view.0.actions.iter().any(|a| a.id == "bind.clear"));
    state.pending = Some(state.projects[0].clone());
    state.project_query = "nothing-here".into();
    let view = state.project_options(items, panel());
    assert!(state.pending.is_none() && state.projects.is_empty());
    assert!(view.0.actions.iter().any(|a| a.id == "bind.clear"));
    assert!(!view.0.actions.iter().any(|a| a.id == "bind.apply"));
    let expired = state.project_options(vec![], panel());
    assert!(expired.0.body.contains("解除绑定后重新同步"));
    assert!(state.project_query.is_empty());
}

#[test]
fn project_pages_and_stale_binding_stay_inline() {
    let entries = || {
        (0..50)
            .map(|n| Project {
                id: n.to_string(),
                name: "project".into(),
                path: format!("example/{n}"),
            })
            .collect::<Vec<_>>()
    };
    let mut state = Choices::default();
    let v = state.project_options(entries(), View::new("Projects", ""));
    assert!(v.0.actions.iter().any(|a| a.id == "bind.page.1"));
    assert!(!v.0.actions.iter().any(|a| a.id == "bind.apply"));
    state.project_page = 1;
    let mut items = entries();
    state.pending = Some(items[PAGE].clone());
    let v = state.project_options(items.clone(), View::new("Projects", ""));
    assert!(
        v.0.actions
            .iter()
            .any(|a| a.id == "bind.apply" && a.confirm)
    );
    items[PAGE].path = "another path".into();
    let v = state.project_options(items, View::new("Projects", ""));
    assert!(state.pending.is_none());
    assert!(!v.0.actions.iter().any(|a| a.id == "bind.apply"));
}
