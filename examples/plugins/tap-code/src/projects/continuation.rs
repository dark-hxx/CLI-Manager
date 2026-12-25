use super::*;
use clim_plugin_sdk::{ProjectRef, ProviderRef, terminal::Size};

fn provider<'a>(p: &'a ProjectRef, tool: &str) -> Option<&'a ProviderRef> {
    match tool {
        "codex" => p.codex.as_ref(),
        "claude" => p.claude.as_ref(),
        _ => None,
    }
}

pub(super) fn provider_name(p: &ProjectRef, tool: &str) -> String {
    provider(p, tool).map_or_else(
        || "—".into(),
        |r| format!("{} #{}", clean(&r.name, 60), r.id),
    )
}

pub(super) fn remember_source(b: &mut Binding, tool: &str, p: Option<&ProjectRef>) {
    if let Some(r) = p.and_then(|p| provider(p, tool)) {
        b.sources.insert(tool.to_owned(), r.id);
    } else {
        b.sources.remove(tool);
    }
}

pub(super) fn check_route(b: &Binding, tool: &str, ids: Option<[Option<u64>; 2]>) -> Result<()> {
    let index = match tool {
        "codex" => 0,
        "claude" => 1,
        _ => return Ok(()),
    };
    let expected = b.sources.get(tool).copied();
    ensure!(
        ids.and_then(|r| r[index]) == expected,
        "当前供应商未映射或已变化。请在首页「映射供应商」选择 Core Profile 或明确使用默认。/ Map this provider before launch."
    );
    Ok(())
}

fn resume_body(info: &Value, b: &Binding, h: &Value, rows: &[Value]) -> Result<Value> {
    let agent = text(&h["agent"]);
    let native = key(&h["agentSessionId"])?;
    ensure!(
        h["projectId"] == b.project && !native.starts_with('-'),
        "无效会话 / Invalid history"
    );
    let flag = match agent {
        "codex" => "resume",
        "claude" => "--resume",
        _ => bail!("Unsupported agent"),
    };
    let mut payload = launch_body(
        info,
        b,
        agent,
        Size {
            cols: 120,
            rows: 36,
        },
    )?;
    payload["args"] = json!([flag, native]);
    if let Ok(previous) = key(&h["tapSessionId"])
        && let Some(old) = rows.iter().find(|s| s["id"] == previous)
    {
        checked(old, &b.project, Some(previous))?;
        ensure!(
            old["agent"] == agent && old["agentSessionId"] == native && old["status"] == "exited",
            "旧会话不匹配 / Previous session mismatch"
        );
        payload["replaces"] = json!(previous);
    }
    Ok(payload)
}

impl Choices {
    pub(crate) fn mapping(&mut self, c: &Client, p: ProjectRef) -> Result<View> {
        let b = c
            .bindings
            .get(&p.id)
            .context("请先绑定 / Bind project first")?;
        let mut v=View::new(
            self.t("供应商映射","Provider mapping"),
            self.t(
                "项目供应商 → Core Profile。仅用于新建和续聊，不传密钥，不修改全局设置。",
                "Project provider → Core profile for new and resumed sessions. No keys or global changes.",
            ),
        );
        for tool in ["codex", "claude"] {
            let mapped = if b.sources.get(tool).copied() == provider(&p, tool).map(|p| p.id) {
                b.profiles.get(tool).map_or("Core default", String::as_str)
            } else {
                self.t("未映射", "Not mapped")
            };
            let label = format!(
                "{tool} · {} → {}",
                provider_name(&p, tool),
                clean(mapped, 24)
            );
            v = v.action(tool, clean(&label, 120));
        }
        self.mapping = Some(p);
        Ok(v)
    }

    pub(crate) fn resume(&mut self, c: &mut Client, p: &ProjectRef) -> Result<View> {
        let h = self
            .history
            .take()
            .context("请重新选择历史 / Select history again")?;
        let b = c
            .bindings
            .get(&p.id)
            .context("请重新绑定 / Bind project again")?;
        let agent = text(&h["agent"]);
        let native = key(&h["agentSessionId"])?;
        let project = &b.project;
        ensure!(
            h["projectId"] == *project && matches!(agent, "codex" | "claude"),
            "会话项目不符 / Wrong project"
        );
        let sessions = c.get("/sessions")?;
        let rows = list(&sessions)?;
        let mut live = rows.iter().filter(|s| {
            s["agent"] == agent && s["agentSessionId"] == native && s["status"] == "running"
        });
        let selected = if let Some(s) = live.next() {
            ensure!(
                live.next().is_none(),
                "存在多个运行中会话 / Multiple running sessions"
            );
            checked(s, project, None)?;
            s.clone()
        } else {
            let history = c.get(&format!("/history?projectId={project}"))?;
            ensure!(
                list(&history["items"])?.iter().any(|v| v["agent"] == agent
                    && v["agentSessionId"] == native
                    && v["projectId"] == *project
                    && v["tapSessionId"] == h["tapSessionId"]
                    && v["cwd"] == h["cwd"]),
                "历史已变化 / History changed"
            );
            check_route(
                b,
                agent,
                Some([
                    p.codex.as_ref().map(|r| r.id),
                    p.claude.as_ref().map(|r| r.id),
                ]),
            )?;
            let payload = resume_body(&c.info()?, b, &h, rows)?;
            c.post("/sessions", payload)?
        };
        let sid = checked(&selected, project, None)?.to_owned();
        ensure!(
            selected["agent"] == agent
                && selected["agentSessionId"] == native
                && selected["status"] == "running",
            "无法确认会话，请检查列表，勿重复启动 / Verify in session list before retrying"
        );
        let profile = clean(selected["profile"].as_str().unwrap_or("Core default"), 76);
        c.bindings
            .get_mut(&p.id)
            .context("Project changed")?
            .session = Some(sid);
        c.save()?;
        let hint=self.t(
            "手机刷新即可查看；桌面从插件终端查看或接管。已在运行的会话沿用原配置。",
            "Refresh on mobile, or watch/take control via plugin terminals. Live sessions retain their profile.",
        );
        Ok(View::new(
            self.t("已选中会话", "Session selected"),
            format!("{agent} · {profile}\n{hint}"),
        )
        .action("sessions", self.t("查看会话", "Sessions")))
    }
}

#[test]
fn resume_is_scoped_to_agent_history_and_provider() {
    for (tool, flag) in [("claude", "--resume"), ("codex", "resume")] {
        let info = json!({"agents":[{"id":tool,"available":true,"profiles":[{"id":"x"}]}]});
        let mut b = Binding {
            project: "abc".into(),
            ..Default::default()
        };
        b.profiles.insert(tool.into(), "x".into());
        b.sources.insert(tool.into(), 9);
        let mut h =
            json!({"agent":tool,"agentSessionId":"native","tapSessionId":"old","projectId":"abc"});
        let mut old = json!({"agent":tool,"agentSessionId":"native","id":"old","projectId":"abc","status":"exited"});
        let body = resume_body(&info, &b, &h, &[old.clone()]).unwrap();
        assert_eq!(body["args"], json!([flag, "native"]));
        assert_eq!(body["profile"], "x");
        assert_eq!(body["replaces"], "old");
        assert!(check_route(&b, tool, Some([Some(9), Some(9)])).is_ok());
        assert!(check_route(&b, tool, Some([Some(8), Some(7)])).is_err());
        assert!(check_route(&b, tool, None).is_err());
        old["projectId"] = json!("other");
        assert!(resume_body(&info, &b, &h, &[old]).is_err());
        h["agentSessionId"] = json!("--last");
        assert!(resume_body(&info, &b, &h, &[]).is_err());
    }
}
