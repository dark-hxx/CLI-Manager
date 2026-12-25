use super::*;
use crate::projects::continuation::{provider_name, remember_source};

fn profile_name(info: &Value, tool: &str, id: Option<&str>) -> String {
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

impl Choices {
    pub(crate) fn providers(&self, info: &Value, local: u64, b: &Binding, managed: bool) -> View {
        let mapping = self.mapping.as_ref().filter(|p| p.id == local);
        let mut lines = Vec::new();
        let mut v = View::new(self.t("供应商与启动配置", "Providers and profiles"), "");
        for tool in ["codex", "claude"] {
            let selected = b.profiles.get(tool).map(String::as_str);
            let source = b.sources.get(tool).copied();
            let from = mapping.map(|p| provider_name(p, tool)).unwrap_or_else(|| {
                source
                    .map(|id| format!("#{id}"))
                    .unwrap_or_else(|| "—".into())
            });
            let mut name = profile_name(info, tool, selected);
            if let Some(p) = mapping {
                let id = if tool == "codex" { &p.codex } else { &p.claude };
                let mismatch = id.as_ref().map(|v| v.id) != source;
                let mut options = vec![(
                    "auto".into(),
                    self.t("跟随 Core 默认", "Core default").into(),
                )];
                let mut current = "auto".to_owned();
                let mut complete = true;
                if let Ok(a) = agent(info, tool)
                    && let Some(items) = a["profiles"].as_array()
                {
                    for item in items {
                        if let Ok(id) = key(&item["id"])
                            && id.len() < 61
                        {
                            let value = format!("p.{id}");
                            if Some(id) == selected {
                                current = value.clone();
                            }
                            options.push((
                                value,
                                format!("{} · {}", clean(text(&item["name"]), 50), clean(id, 54)),
                            ));
                        } else {
                            complete = false;
                        }
                    }
                }
                if mismatch || (selected.is_some() && current == "auto") {
                    current = "unset".into();
                    name = self.t("未映射", "Not mapped").into();
                    options.push((current.clone(), name.clone()));
                }
                if complete && options.len() <= 24 {
                    v = v.choice(&format!("route.{tool}"), tool, &current, options);
                } else {
                    v = v.action(
                        tool,
                        format!("{tool} · {}", self.t("查看全部", "All profiles")),
                    );
                }
            }
            lines.push(format!("{tool} · {from} → {name}"));
        }
        v.0.body = lines.join("\n");
        v = v.confirm("workspace.route", self.t("映射供应商", "Map providers"));
        if managed {
            v = v
                .confirm(
                    "workspace.import.codex",
                    self.t("导入 Codex", "Import Codex"),
                )
                .confirm(
                    "workspace.import.claude",
                    self.t("导入 Claude", "Import Claude"),
                );
        }
        v
    }
    pub(crate) fn select_profile(
        &self,
        c: &mut Client,
        local: u64,
        tool: &str,
        value: &str,
    ) -> Result<()> {
        let p = self
            .mapping
            .as_ref()
            .filter(|v| v.id == local)
            .context("请重新映射 / Refresh bindings")?;
        ensure!(matches!(tool, "codex" | "claude"), "Unsupported CLI");
        if value == "unset" {
            return Ok(());
        }
        let info = c.info()?;
        let b = c
            .bindings
            .get_mut(&local)
            .context("请先绑定项目 / Bind project first")?;
        if value == "auto" {
            b.profiles.remove(tool);
        } else {
            let id = value.strip_prefix("p.").context("Invalid profile")?;
            ensure!(
                list(&agent(&info, tool)?["profiles"])?
                    .iter()
                    .any(|v| v["id"] == id),
                "配置已变化 / Profile changed"
            );
            b.profiles.insert(tool.into(), id.into());
        }
        remember_source(b, tool, Some(p));
        c.save()
    }
    pub(crate) fn recent(
        &mut self,
        c: &Client,
        b: &Binding,
        info: &Value,
        history: bool,
    ) -> Result<View> {
        let response = if history {
            c.get(&format!("/history?projectId={}", b.project))?
        } else {
            c.get("/sessions")?
        };
        self.kind = if history { "history" } else { "session" }.into();
        let rows = if history {
            &response["items"]
        } else {
            &response
        };
        self.items = list(rows)?
            .iter()
            .filter(|r| r["projectId"] == b.project)
            .cloned()
            .collect();
        if !history {
            self.items.sort_by_key(|s| s["status"] != "running");
        }
        let count = self.items.len();
        let mut v = View::new(
            if history {
                self.t("原生历史", "Native history")
            } else {
                self.t("项目会话", "Project sessions")
            },
            if count == 0 {
                self.t(
                    "暂无记录 · 同步项目后刷新",
                    "No entries · sync a project and refresh",
                )
                .to_owned()
            } else {
                format!(
                    "{}{} · {}",
                    count,
                    if response["truncated"] == true {
                        "+"
                    } else {
                        ""
                    },
                    if history {
                        self.t("选择记录继续对话", "Select to resume")
                    } else {
                        self.t(
                            "选中后可只读查看或接管",
                            "Select a session to watch or take control",
                        )
                    }
                )
            },
        );
        for (i, s) in self.items.iter().take(5).enumerate() {
            let tool = text(&s["agent"]);
            let title = s["title"]
                .as_str()
                .filter(|t| !t.is_empty())
                .or_else(|| s["prompt"].as_str())
                .unwrap_or_else(|| text(&s["id"]));
            let label = if history {
                format!("{tool} · {}", clean(title, 118))
            } else {
                let state = if s["status"] == "running" {
                    self.t("进行中", "Live")
                } else {
                    self.t("已结束", "Ended")
                };
                let profile = profile_name(info, tool, s["profile"].as_str());
                format!("{state} · {tool} · {profile} · {}", clean(title, 72))
            };
            v = v.action(format!("{}.{i}", self.kind), clean(&label, 166));
        }
        if history {
            v = v.action("board.active", self.t("返回会话", "Sessions"));
        } else {
            v = v.action("board.history", self.t("历史续聊", "Resume history"));
        }
        Ok(v.action(
            if history { "history" } else { "sessions" },
            self.t("查看全部", "See all"),
        ))
    }
}
