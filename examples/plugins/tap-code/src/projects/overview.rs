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
                self.t("切换绑定并重置映射", "Change binding and reset mappings")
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

    pub(crate) fn providers(&mut self, info: &Value, b: &Binding) -> View {
        let mut v = View::new(
            self.t("当前项目配置", "Project settings"),
            self.t(
                "选定配置后可关联本地供应商。跟随只影响从这里新建和续聊的会话。",
                "Select a profile to map a local provider. Following applies only to desktop launches and resumes.",
            ),
        );
        for (slot, (tool, label)) in [("codex", "Codex"), ("claude", "Claude")]
            .into_iter()
            .enumerate()
        {
            let selected = b.profiles.get(tool).map(String::as_str);
            let explicit = b.core_choices.contains(tool);
            let following = b.follow.contains(tool);
            let count = b.mappings.get(tool).map_or(0, |items| items.len());
            let mut options = vec![(
                "auto".into(),
                self.t("跟随 Core 默认", "Core default").into(),
            )];
            let mut current = "auto".to_owned();
            if count > 0 || following {
                options.push((
                    "follow".into(),
                    format!(
                        "{} · {count}",
                        self.t("跟随本地供应商", "Follow local provider")
                    ),
                ));
            }
            self.profile_options[slot].clear();
            let Some(profiles) = agent(info, tool)
                .ok()
                .and_then(|a| a["profiles"].as_array())
            else {
                v.0.body.push_str(&format!(
                    "\n{label} · {}",
                    self.t("配置不可用", "Profiles unavailable")
                ));
                continue;
            };
            let pages = profiles.len().div_ceil(PAGE).max(1);
            let page = self.profile_pages[slot].min(pages - 1);
            self.profile_pages[slot] = page;
            for item in profiles.iter().skip(page * PAGE).take(PAGE) {
                let Ok(id) = key(&item["id"]) else { continue };
                let value = if id.len() <= 62 {
                    format!("p.{id}")
                } else {
                    format!("index.{}", self.profile_options[slot].len())
                };
                self.profile_options[slot].push(id.to_owned());
                if Some(id) == selected {
                    current = value.clone();
                }
                options.push((
                    value,
                    format!("{} · {}", clean(text(&item["name"]), 50), clean(id, 54)),
                ));
            }
            if following {
                current = "follow".into();
            } else if !explicit || (selected.is_some() && current == "auto") {
                let name = if selected.is_some()
                    && !profiles.iter().any(|p| p["id"].as_str() == selected)
                {
                    self.t("配置已失效，请重新选择", "Profile removed; select again")
                        .into()
                } else if !explicit && (selected.is_some() || b.sources.contains_key(tool)) {
                    format!(
                        "{} · {}",
                        self.t("旧映射", "Legacy mapping"),
                        profile_name(info, tool, selected)
                    )
                } else if !explicit {
                    self.t("请选择启动配置", "Select a profile").into()
                } else {
                    profile_name(info, tool, selected)
                };
                current = "unset".into();
                options.push((current.clone(), name));
            }
            v = v.choice(&format!("route.{tool}"), label, &current, options);
            if explicit
                && !following
                && selected.is_some()
                && profiles.iter().any(|p| p["id"].as_str() == selected)
            {
                let profile = profile_name(info, tool, selected);
                v = v.confirm(
                    format!("workspace.route.{tool}"),
                    if self.english {
                        format!("Map local {label} to {profile} and follow")
                    } else {
                        format!("关联本地 {label} → {profile} 并跟随")
                    },
                );
            }
            v = self.paging(v, &format!("profiles.{tool}"), label, page, pages);
        }
        v
    }

    pub(crate) fn follow_provider(
        &self,
        c: &mut Client,
        p: &clim_plugin_sdk::ProjectRef,
        tool: &str,
    ) -> Result<String> {
        let source = match tool {
            "codex" => p.codex.as_ref(),
            "claude" => p.claude.as_ref(),
            _ => None,
        }
        .filter(|v| v.id != 0)
        .context("未选择本地供应商 / Missing provider")?;
        let info = c.info()?;
        let b = c
            .bindings
            .get_mut(&p.id)
            .context("项目未绑定 / Project not bound")?;
        let name = self.associate(b, &info, tool, source.id)?;
        c.save()?;
        Ok(format!(
            "{} · {} → {name}",
            self.t("已启用跟随", "Following"),
            clean(&source.name, 65)
        ))
    }

    fn associate(&self, b: &mut Binding, info: &Value, tool: &str, source: u64) -> Result<String> {
        ensure!(
            Some(&b.project) == self.displayed_project.as_ref()
                && b.core_choices.contains(tool)
                && !b.follow.contains(tool),
            "配置已变化 / Project settings changed"
        );
        let id = b
            .profiles
            .get(tool)
            .context("请选择具体配置 / Select a profile")?;
        ensure!(
            list(&agent(info, tool)?["profiles"])?
                .iter()
                .any(|p| p["id"] == *id),
            "配置已失效 / Profile removed"
        );
        let name = profile_name(info, tool, Some(id));
        b.mappings
            .entry(tool.into())
            .or_default()
            .insert(source, id.clone());
        b.follow.insert(tool.into());
        Ok(name)
    }

    pub(crate) fn select_profile(
        &self,
        c: &mut Client,
        local: u64,
        tool: &str,
        value: &str,
    ) -> Result<()> {
        ensure!(matches!(tool, "codex" | "claude"), "Unsupported CLI");
        if value == "unset" {
            return Ok(());
        }
        let info = c.info()?;
        let b = c
            .bindings
            .get_mut(&local)
            .context("请先绑定项目 / Bind project first")?;
        self.update_profile(&info, b, tool, value)?;
        c.save()
    }

    fn update_profile(&self, info: &Value, b: &mut Binding, tool: &str, value: &str) -> Result<()> {
        ensure!(
            Some(&b.project) == self.displayed_project.as_ref(),
            "绑定已变更 / Binding changed"
        );
        let profiles = list(&agent(info, tool)?["profiles"])?;
        if value == "follow" {
            ensure!(
                b.mappings.get(tool).is_some_and(|items| !items.is_empty()),
                "请先关联本地供应商 / Map a provider first"
            );
            b.follow.insert(tool.into());
            return Ok(());
        }
        if value == "auto" {
            b.profiles.remove(tool);
        } else {
            let visible = &self.profile_options[usize::from(tool == "claude")];
            let id = if let Some(n) = value.strip_prefix("index.") {
                visible
                    .get(n.parse::<usize>()?)
                    .context("Invalid profile")?
                    .as_str()
            } else {
                let id = value.strip_prefix("p.").context("Invalid profile")?;
                ensure!(visible.iter().any(|v| v == id), "Profile changed");
                id
            };
            ensure!(
                profiles.iter().any(|v| v["id"] == id),
                "配置已变化 / Profile changed"
            );
            b.profiles.insert(tool.into(), id.into());
        }
        b.follow.remove(tool);
        b.sources.remove(tool);
        b.core_choices.insert(tool.to_owned());
        Ok(())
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

#[test]
fn profiles_fit_large_choices_and_long_identifiers() {
    use clim_plugin_sdk::Control;
    let profiles: Vec<_> = (0..30)
        .map(|i| json!({"id":format!("{}_{i}","a".repeat(70)),"name":"Profile"}))
        .collect();
    let info = json!({"agents":[{"id":"codex","profiles":profiles}]});
    let mut state = Choices::default();
    let mut binding = Binding::default();
    binding.core_choices.insert("codex".into());
    binding
        .profiles
        .insert("codex".into(), text(&profiles[29]["id"]).into());
    let v = state.providers(&info, &binding);
    assert!(v.0.actions.iter().any(|a| a.id == "profiles.codex.1"));
    let Control::Choice {
        selected, options, ..
    } = &v.1.controls[0]
    else {
        panic!("dropdown expected")
    };
    assert_eq!(selected, "unset");
    assert!(options.len() <= 24 && options.iter().all(|x| x.value.len() <= 64));
    state.profile_pages[0] = 1;
    let v = state.providers(&info, &binding);
    let Control::Choice { selected, .. } = &v.1.controls[0] else {
        panic!("dropdown expected")
    };
    assert_eq!(selected, &format!("index.{}", 29 - PAGE));
}

#[test]
fn choices_are_independent_per_tool_and_checked_against_the_visible_project() -> Result<()> {
    let info = json!({"agents":[
        {"id":"codex","profiles":[{"id":"new","name":"QA"}]},
        {"id":"claude","profiles":[]}
    ]});
    let mut b: Binding = serde_json::from_value(json!({
        "project":"app","name":"app","profiles":{"codex":"old"},"sources":{"codex":72,"claude":73}
    }))?;
    let mut state = Choices {
        displayed_project: Some("app".into()),
        ..Default::default()
    };
    let v = state.providers(&info, &b);
    assert_eq!(v.1.controls.len(), 2);
    assert!(v.0.actions.is_empty());
    let ids = Some([Some(42), Some(43)]);
    assert!(continuation::resolve(&b, "codex", ids).is_err());
    assert!(
        state
            .update_profile(&info, &mut b, "codex", "p.hidden")
            .is_err()
    );
    assert_eq!(b.profiles["codex"], "old");
    state.update_profile(&info, &mut b, "codex", "p.new")?;
    assert_eq!(b.profiles["codex"], "new");
    assert!(!b.sources.contains_key("codex"));
    let mut b: Binding = serde_json::from_value(serde_json::to_value(&b)?)?;
    continuation::resolve(&b, "codex", ids)?;
    assert!(continuation::resolve(&b, "claude", ids).is_err());
    state.update_profile(&info, &mut b, "codex", "auto")?;
    continuation::resolve(&b, "codex", ids)?;
    assert!(!b.profiles.contains_key("codex"));
    b.project = "other".into();
    assert!(
        state
            .update_profile(&info, &mut b, "codex", "p.new")
            .is_err()
    );
    assert!(!b.profiles.contains_key("codex"));
    Ok(())
}

#[test]
fn follow_is_explicit_and_resolves_again_without_a_fallback() -> Result<()> {
    let info =
        json!({"agents":[{"id":"codex","available":true,"profiles":[{"id":"a"},{"id":"b"}]}]});
    let mut state = Choices {
        displayed_project: Some("one".into()),
        ..Default::default()
    };
    let mut b = Binding {
        project: "one".into(),
        ..Default::default()
    };
    for (source, value) in [(9, "p.a"), (10, "p.b")] {
        state.providers(&info, &b);
        state.update_profile(&info, &mut b, "codex", value)?;
        let v = state.providers(&info, &b);
        assert!(
            v.0.actions
                .iter()
                .any(|a| a.id == "workspace.route.codex" && a.confirm)
        );
        state.associate(&mut b, &info, "codex", source)?;
    }
    let mut b: Binding = serde_json::from_value(serde_json::to_value(b)?)?;
    let route = |b: &Binding, id| continuation::resolve(b, "codex", Some([Some(id), None]));
    assert_eq!(route(&b, 9)?.profiles["codex"], "a");
    assert_eq!(route(&b, 10)?.profiles["codex"], "b");
    assert!(route(&b, 11).is_err());
    assert!(continuation::resolve(&b, "codex", Some([None, Some(9)])).is_err());
    let missing = json!({"agents":[{"id":"codex","available":true,"profiles":[]}]});
    assert!(
        launch_body(
            &missing,
            &route(&b, 9)?,
            "codex",
            clim_plugin_sdk::terminal::Size { cols: 80, rows: 24 }
        )
        .is_err()
    );
    state.update_profile(&info, &mut b, "codex", "auto")?;
    assert!(!route(&b, 9)?.profiles.contains_key("codex"));
    state.update_profile(&info, &mut b, "codex", "follow")?;
    assert_eq!(route(&b, 9)?.profiles["codex"], "a");
    Ok(())
}
