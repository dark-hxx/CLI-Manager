use crate::{
    Client, View, clean,
    core::{Binding, key},
    stream,
};
use anyhow::{Context, Result, bail, ensure};
use clim_plugin_sdk::terminal::Launch;
use serde_json::{Value, json};
mod continuation;
mod overview;

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("—")
}

fn list(v: &Value) -> Result<&[Value]> {
    v.as_array()
        .map(Vec::as_slice)
        .context("Core 列表格式不兼容")
}

fn agent<'a>(info: &'a Value, name: &str) -> Result<&'a Value> {
    list(&info["agents"])?
        .iter()
        .find(|a| a["id"] == name)
        .context("内核没有这个工具")
}

fn checked<'a>(s: &'a Value, project: &str, id: Option<&str>) -> Result<&'a str> {
    let actual = key(&s["id"])?;
    ensure!(
        s["projectId"] == project && id.is_none_or(|id| id == actual),
        "会话与绑定项目不匹配"
    );
    Ok(actual)
}

fn linked_session(history: &Value, session: &Value, project: &str) -> Result<String> {
    let id = key(&history["tapSessionId"])?;
    checked(session, project, Some(id))?;
    ensure!(
        history["projectId"] == project
            && session["status"] == "running"
            && session["agent"] == history["agent"]
            && history["agentSessionId"]
                .as_str()
                .is_some_and(|id| !id.is_empty())
            && history["agentSessionId"] == session["agentSessionId"],
        "没有匹配的运行中会话，历史记录不会自动重启"
    );
    Ok(id.to_owned())
}

fn launch_body(
    info: &Value,
    b: &Binding,
    name: &str,
    size: clim_plugin_sdk::terminal::Size,
) -> Result<Value> {
    let agent = agent(info, name)?;
    ensure!(agent["available"] == true, "Core 端工具不可用");
    let profile = b.profiles.get(name);
    if let Some(id) = profile {
        ensure!(
            list(&agent["profiles"])?.iter().any(|p| p["id"] == *id),
            "Profile 已失效，请重新选择"
        );
    }
    Ok(json!({
        "projectId": b.project,
        "agent": name,
        "profile": profile,
        "cols": size.cols.min(500),
        "rows": size.rows.min(300)
    }))
}

pub fn start(client: &Client, binding: u64, launch: Launch) -> Result<()> {
    let plan = || -> Result<String> {
        let b = client
            .bindings
            .get(&binding)
            .context("请点 Tap Code 绑定 Core 项目")?;
        let info = client.info()?;
        match launch.command.as_str() {
            "attach" | "control" => {
                let id = b.session.as_deref().context("请先选择要连接的会话")?;
                let s = client.get(&format!("/sessions/{id}"))?;
                checked(&s, &b.project, Some(id))?;
                ensure!(s["status"] == "running", "会话已结束，不能作为实时终端连接");
                Ok(id.to_owned())
            }
            name @ ("codex" | "claude" | "shell") => {
                let routes = std::env::var("CLIM_PROVIDER_IDS")
                    .ok()
                    .map(|v| serde_json::from_str::<[Option<u64>; 2]>(&v))
                    .transpose()?;
                continuation::check_route(b, name, routes)?;
                let session =
                    client.post("/sessions", launch_body(&info, b, name, launch.size)?)?;
                ensure!(
                    session["agent"] == name,
                    "内核工具类型与请求不符，请检查会话列表"
                );
                Ok(checked(&session, &b.project, None)?.to_owned())
            }
            _ => bail!("未知命令"),
        }
    };
    let id = match plan() {
        Ok(id) => id,
        Err(e) => {
            let (_, mut writer) = launch.accept()?;
            writer.set_writable(false)?;
            writer.output(format!(
                "[Tap Code] {}\r\n请在管理面板检查连接与会话列表，再重试。\r\n",
                clean(&e.to_string(), 200)
            ))?;
            return Ok(());
        }
    };
    let takeover = launch.command == "control";
    stream::run(client, &id, launch, takeover)
}

#[derive(Default)]
pub struct Choices {
    pub(super) english: bool,
    items: Vec<Value>,
    approval: Option<(String, Value)>,
    kind: String,
    pub(super) mapping: Option<clim_plugin_sdk::ProjectRef>,
    history: Option<Value>,
}

impl Choices {
    fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { zh }
    }

    fn page(&self, page: usize) -> Result<View> {
        let kind = self.kind.as_str();
        let (title, help) = match kind {
            "project" => (
                "Core 项目",
                "选中的远程项目将绑定到当前本地项目。不会上传本地文件。",
            ),
            "session" => (
                "Core 会话",
                "选中运行中的会话后，从插件终端连接或接管；不会重启 CLI。",
            ),
            "history" => ("Core · 原生历史", "仅选定项目，历史不是运行中的终端。"),
            _ => (
                "Core · Profile",
                "Core 按所选 Profile 启动，不复制 FarDock 密钥。",
            ),
        };
        let mut v = View::new(
            title,
            format!("{help}\n{} 项 · 第 {} 页", self.items.len(), page + 1),
        );
        if kind == "session" {
            v = v.action("history", self.t("查看原生历史", "Session history"))
        }
        if matches!(kind, "codex" | "claude") {
            v = v.action("default", self.t("跟随 Core 默认", "Use Core default"))
        }
        for (i, item) in self.items.iter().enumerate().skip(page * 9).take(9) {
            let label = match kind {
                "project" => format!(
                    "{} · {}",
                    clean(text(&item["name"]), 36),
                    text(&item["path"])
                ),
                "session" => format!(
                    "{} · {} · {} · {}",
                    text(&item["status"]),
                    text(&item["agent"]),
                    clean(text(&item["title"]), 43),
                    text(&item["id"])
                ),
                "history" => format!(
                    "{} · {}",
                    text(&item["agent"]),
                    item["title"]
                        .as_str()
                        .unwrap_or_else(|| text(&item["prompt"]))
                ),
                _ => format!(
                    "{} · {} · {}",
                    kind,
                    clean(text(&item["name"]), 52),
                    text(&item["id"])
                ),
            };
            let id = format!("{kind}.{i}");
            let label = clean(&label, 120);
            v = if kind == "project" {
                v.confirm(id, label)
            } else {
                v.action(id, label)
            };
        }
        if page > 0 {
            v = v.action(format!("page.{}", page - 1), self.t("上一页", "Previous"))
        }
        if (page + 1) * 9 < self.items.len() {
            v = v.action(format!("page.{}", page + 1), self.t("下一页", "Next"))
        }
        Ok(v)
    }

    fn display(&mut self, kind: &str, items: Vec<Value>) -> Result<View> {
        self.kind = kind.to_owned();
        self.items = items;
        self.page(0)
    }

    pub fn show(&mut self, c: &mut Client, local: u64, action: &str) -> Result<View> {
        if action == "projects" {
            return self.display("project", list(&c.get("/projects")?)?.to_vec());
        }
        if let Some(n) = action.strip_prefix("page.") {
            return self.page(n.parse()?);
        }
        if action == "unbind" {
            c.bindings.remove(&local);
            c.save()?;
            return Ok(View::new("已解除绑定", "不会终止或删除 Core 上的会话。"));
        }
        if let Some(n) = action.strip_prefix("linked.") {
            ensure!(self.kind == "history", "请重新选择历史记录");
            let history = self.items.get(n.parse::<usize>()?).context("选择已过期")?;
            let sid = key(&history["tapSessionId"])?;
            let s = c.get(&format!("/sessions/{sid}"))?;
            let b = c.bindings.get_mut(&local).context("请重新绑定")?;
            b.session = Some(linked_session(history, &s, &b.project)?);
            c.save()?;
            return Ok(View::new(
                "已选中运行中的会话",
                format!("{sid}\n通过插件终端只读查看或接管。"),
            )
            .action("review", self.t("检查待审批", "Check approval")));
        }
        if let Some((kind, index)) = action.split_once('.') {
            ensure!(kind == self.kind, "选择已过期");
            let item = self
                .items
                .get(index.parse::<usize>()?)
                .context("请重新选择")?;
            if kind == "project" {
                let id = key(&item["id"])?;
                let name = clean(text(&item["name"]), 68);
                if !c.bindings.get(&local).is_some_and(|b| b.project == id) {
                    c.bindings.insert(
                        local,
                        Binding {
                            project: id.to_owned(),
                            name: name.clone(),
                            ..Default::default()
                        },
                    );
                    c.save()?;
                }
                return Ok(View::new(
                    "项目已绑定",
                    format!(
                        "{}\n右键新建终端 → 插件终端，选择 Shell / Codex / Claude。",
                        name
                    ),
                )
                .action("sessions", self.t("选择已有会话", "Select a session")));
            }
            let b = c.bindings.get_mut(&local).context("请重新绑定")?;
            match kind {
                "session" => {
                    let id = checked(item, &b.project, None)?;
                    let running = item["status"] == "running";
                    let mut view = View::new(
                        "Core · 会话详情",
                        format!(
                            "{} · {}\n{} · {}\n{}\n{}",
                            clean(text(&item["agent"]), 32),
                            clean(text(&item["status"]), 32),
                            id,
                            clean(text(&item["profile"]), 64),
                            if item["restartEnds"] == true {
                                "内核重启将结束此会话"
                            } else {
                                ""
                            },
                            if running {
                                "已选中。用插件终端连接或接管控制权。"
                            } else {
                                "已结束，不能实时连接。"
                            }
                        ),
                    );
                    b.session = running.then(|| id.to_owned());
                    c.save()?;
                    if running {
                        view = view.action("review", self.t("检查待审批", "Check approval"))
                    }
                    return Ok(view
                        .action("history", self.t("查看原生历史", "Session history"))
                        .action("sessions", self.t("返回会话", "Back to sessions")));
                }
                "history" => {
                    self.history = Some(item.clone());
                    let mut view = View::new(
                        "Core · 原生会话",
                        format!(
                            "{} · {}\nTap Code: {}\n{}",
                            clean(text(&item["agent"]), 30),
                            clean(text(&item["agentSessionId"]), 98),
                            clean(text(&item["tapSessionId"]), 98),
                            clean(text(&item["prompt"]), 304)
                        ),
                    );
                    if key(&item["tapSessionId"]).is_ok() {
                        view = view.action(
                            format!("linked.{index}"),
                            self.t("核对并选择关联会话", "Review linked session"),
                        );
                    }
                    let tool = text(&item["agent"]);
                    if matches!(tool, "codex" | "claude") && key(&item["agentSessionId"]).is_ok() {
                        let profile = b.profiles.get(tool).map_or("Core default", String::as_str);
                        view = view.confirm(
                            "workspace.resume",
                            format!(
                                "{} · {}",
                                self.t("继续会话", "Resume session"),
                                clean(profile, 65)
                            ),
                        );
                    }
                    return Ok(view.action("history", self.t("返回历史", "Back to history")));
                }
                "codex" | "claude" => {
                    continuation::remember_source(
                        b,
                        kind,
                        self.mapping.as_ref().filter(|p| p.id == local),
                    );
                    b.profiles.insert(kind.into(), key(&item["id"])?.into());
                    c.save()?;
                    return Ok(View::new(
                        "Profile 已绑定",
                        format!(
                            "{kind} · {}\n仅新建时生效。",
                            clean(text(&item["name"]), 128)
                        ),
                    ));
                }
                _ => bail!("无效选择"),
            }
        }
        let b = c.bindings.get_mut(&local).context("请先绑定项目")?;
        let project = b.project.clone();
        match action {
            "sessions" => self.display(
                "session",
                list(&c.get("/sessions")?)?
                    .iter()
                    .filter(|s| s["projectId"] == project)
                    .cloned()
                    .collect(),
            ),
            "history" => {
                let response = c.get(&format!("/history?projectId={project}"))?;
                let mut v = self.display(
                    "history",
                    list(&response["items"])?
                        .iter()
                        .filter(|s| s["projectId"] == project)
                        .cloned()
                        .collect(),
                )?;
                if response["truncated"] == true {
                    v.0.body.push_str(
                        self.t("\n内核仅返回部分历史。", "\nCore returned partial history."),
                    );
                }
                Ok(v)
            }
            "claude" | "codex" => {
                let info = c.info()?;
                let a = agent(&info, action)?;
                let mut v = self.display(
                    action,
                    a["profiles"].as_array().cloned().unwrap_or_default(),
                )?;
                let selected = c.bindings[&local]
                    .profiles
                    .get(action)
                    .map_or("默认", String::as_str);
                v.0.body.push_str(&format!("\n{action} · 当前：{selected}"));
                if let Some(p) = self.mapping.as_ref().filter(|p| p.id == local) {
                    v.0.body.push_str(&format!(
                        "\nFarDock: {}",
                        continuation::provider_name(p, action)
                    ));
                }
                if self.items.is_empty() {
                    v.0.body.push_str(self.t(
                        "\n暂无 Profile，请先在 Core 配置。",
                        "\nNo profiles. Configure one in Core first.",
                    ));
                }
                Ok(v)
            }
            "default" => {
                continuation::remember_source(
                    b,
                    &self.kind,
                    self.mapping.as_ref().filter(|p| p.id == local),
                );
                b.profiles.remove(&self.kind);
                c.save()?;
                Ok(View::new("已恢复默认", "仅新建时生效。"))
            }
            "review" | "allow" | "deny" => {
                let sid = b.session.clone().context("请先选择会话")?;
                let all = c.get("/sessions")?;
                let current = list(&all)?
                    .iter()
                    .find(|s| {
                        s["id"] == sid && s["projectId"] == project && s["status"] == "running"
                    })
                    .context("会话已变化")?;
                let approval = &current["approval"];
                if approval.is_null() {
                    return Ok(
                        View::new("没有待审批操作", "").action("review", self.t("刷新", "Refresh"))
                    );
                }
                let aid = key(&approval["id"])?;
                if action == "review" {
                    let Some(message) = reviewable(approval) else {
                        return Ok(View::new(
                            "请在原终端中核对",
                            "此请求包含交互选项、警告、复杂字段或过长内容，面板不会代按。",
                        ));
                    };
                    self.approval = Some((sid, approval.clone()));
                    return Ok(View::new("Core · 单次审批", message)
                        .confirm("allow", self.t("仅允许一次", "Allow once"))
                        .confirm("deny", self.t("拒绝", "Deny")));
                }
                ensure!(
                    self.approval.take() == Some((sid.clone(), approval.clone())),
                    "审批已变化，请重新核对"
                );
                let result = c.post(
                    &format!("/sessions/{sid}/approvals/{aid}"),
                    json!({"decision":action}),
                )?;
                ensure!(result["ok"] == true, "审批结果未确认，请刷新");
                Ok(View::new("已提交审批", action).action("review", self.t("刷新", "Refresh")))
            }
            _ => bail!("未知操作"),
        }
    }
}

// Never offer one-click approval on a truncated command or a screen prompt.
fn reviewable(a: &Value) -> Option<String> {
    let msg = format!(
        "{}\n{}\n{}",
        a["tool"].as_str()?,
        a["summary"].as_str()?,
        a["detail"].as_str()?
    );
    if a["truncated"] == true
        || [
            "questions",
            "options",
            "fields",
            "screenFingerprint",
            "commandWarning",
            "sandboxBypass",
            "drive",
        ]
        .iter()
        .any(|k| !a[*k].is_null())
        || msg.len() > 580
        || msg.lines().any(|line| clean(line, 600) != line)
        || msg.contains('\r')
    {
        return None;
    }
    Some(msg)
}

#[test]
fn history_requires_both_identities_and_a_live_project_match() {
    let h = json!({"agent":"codex","agentSessionId":"native","tapSessionId":"tap","projectId":"p"});
    let s = json!({"id":"tap","agent":"codex","agentSessionId":"native","status":"running","projectId":"p"});
    assert_eq!(linked_session(&h, &s, "p").unwrap(), "tap");
    for field in ["id", "agentSessionId", "agent", "status", "projectId"] {
        let mut bad = s.clone();
        bad[field] = json!("changed");
        assert!(linked_session(&h, &bad, "p").is_err());
    }
}

#[test]
fn only_selected_agent_profile_id_reaches_core() {
    let info = json!({"agents":[{"id":"codex","available":true,"profiles":[{"id":"one","vars":["redacted"]}]},{"id":"claude","available":true,"profiles":[{"id":"two"}]}]});
    let mut binding = Binding {
        project: "remote".into(),
        ..Default::default()
    };
    let size = clim_plugin_sdk::terminal::Size {
        cols: 120,
        rows: 40,
    };
    for (name, id) in [("codex", "one"), ("claude", "two")] {
        binding.profiles.insert(name.into(), id.into());
        assert_eq!(
            launch_body(&info, &binding, name, size).unwrap(),
            json!({"agent":name,"profile":id,"projectId":"remote","cols":120,"rows":40})
        );
    }
    binding.profiles.insert("codex".into(), "two".into());
    assert!(launch_body(&info, &binding, "codex", size).is_err());
}

#[test]
fn stale_session_and_incomplete_prompt_fail_closed() {
    let s = json!({"id":"one","projectId":"p"});
    assert!(checked(&s, "q", None).is_err());
    assert!(checked(&s, "p", Some("two")).is_err());
    assert!(checked(&s, "p", Some("one")).is_ok());
    let mut a = json!({"tool":"Shell","summary":"example","detail":"echo test"});
    assert!(reviewable(&a).is_some());
    a["truncated"] = json!(true);
    assert!(reviewable(&a).is_none());
}
