use super::*;
use clim_plugin_sdk::{ProjectRef, terminal::Size};

// Resolve afresh for a new launch only. Do not write this transient choice
// back into the binding, or override a live session during a reconnect.
pub(super) fn resolve(b: &Binding, tool: &str, ids: Option<[Option<u64>; 2]>) -> Result<Binding> {
    let index = match tool {
        "codex" => 0,
        "claude" => 1,
        _ => return Ok(b.clone()),
    };
    let provider = ids.and_then(|r| r[index]);
    let mut resolved = b.clone();
    if b.follow.contains(tool) {
        let source = provider
            .context("当前项目没有可用的本地供应商 / No local provider for this project")?;
        let profile=b.mappings.get(tool).and_then(|m|m.get(&source)).context("此供应商尚未关联。请在「当前项目配置」选择配置并关联，未使用其他账号。/ Map this provider in Project settings first.")?;
        resolved.profiles.insert(tool.into(), profile.clone());
    } else if !b.core_choices.contains(tool) {
        ensure!(
            provider == b.sources.get(tool).copied(),
            "本地供应商已变化或未绑定。请在「当前项目配置」选择内核配置或跟随 Core 默认。/ Select a Core profile or Core default under Project settings."
        );
    }
    Ok(resolved)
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
            old["agent"] == agent
                && old["agentSessionId"] == native
                && matches!(old["status"].as_str(), Some("exited" | "interrupted")),
            "旧会话不匹配 / Previous session mismatch"
        );
        payload["replaces"] = json!(previous);
    }
    Ok(payload)
}

impl Choices {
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
            let resolved = resolve(
                b,
                agent,
                Some([
                    p.codex.as_ref().map(|r| r.id),
                    p.claude.as_ref().map(|r| r.id),
                ]),
            )?;
            let payload = resume_body(&c.info()?, &resolved, &h, rows)?;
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
        ))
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
        assert!(resolve(&b, tool, Some([Some(9), Some(9)])).is_ok());
        assert!(resolve(&b, tool, Some([Some(8), Some(7)])).is_err());
        assert!(resolve(&b, tool, None).is_err());
        old["projectId"] = json!("other");
        assert!(resume_body(&info, &b, &h, &[old]).is_err());
        h["agentSessionId"] = json!("--last");
        assert!(resume_body(&info, &b, &h, &[]).is_err());
    }
}
