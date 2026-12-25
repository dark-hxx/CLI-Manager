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
            self.pending = None;
            self.displayed_project = active;
            self.invalidate_history();
            self.query.clear();
            self.agent_filter = None;
            self.clear_details();
            self.session_page = 0;
        }
        match available(c) {
            Ok(projects) => v = self.project_options(projects, v),
            Err(_) => {
                self.pending = None;
                self.projects.clear();
                v.0.body.push_str(self.t(
                    "\n项目列表暂不可用，请刷新。",
                    "\nProject list unavailable. Refresh to retry.",
                ));
            }
        }
        if self.displayed_project.is_some() && self.pending.is_none() {
            v = v.confirm(
                "unbind",
                self.t("解除绑定 · 不停止会话", "Unbind · keep sessions"),
            );
        }
        v
    }

    fn project_options(&mut self, projects: Vec<Project>, mut v: View) -> View {
        let count = projects.len();
        if count == 0 {
            self.projects.clear();
            self.pending = None;
            v.0.body.push_str(self.t(
                "\n内核暂无项目，请先同步或添加目录。",
                "\nNo Core projects yet. Sync or add a directory.",
            ));
            return v;
        }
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
                clean(&p.name, 80),
                clean(&p.path, 310)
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
            "bind.project" | "bind.cancel" => {
                self.pending = match value {
                    None | Some("unset") => None,
                    Some(value) => {
                        let index = value
                            .strip_prefix("p.")
                            .context("Invalid project")?
                            .parse::<usize>()?;
                        self.projects
                            .get(index)
                            .filter(|p| Some(&p.id) != self.displayed_project.as_ref())
                            .cloned()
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
                        "项目已绑定。可从插件终端新建会话。",
                        "Project bound. Start a session via plugin terminals.",
                    )
                    .into(),
                ))
            }
            _ => bail!("Unknown project action"),
        }
    }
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
