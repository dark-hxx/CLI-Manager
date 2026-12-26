use super::*;
use clim_plugin_sdk::ProjectRef;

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
    ensure!(
        super::agent(info, agent)?["available"] == true,
        "Core 端工具不可用"
    );
    let mut payload = json!({
        "projectId":b.project,"agent":agent,"cols":120,"rows":36,"args":[flag,native]
    });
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
    pub(crate) fn resume(&mut self, c: &Client, p: &ProjectRef) -> Result<View> {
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
            let payload = resume_body(&c.info()?, b, &h, rows)?;
            c.post("/sessions", payload)?
        };
        checked(&selected, project, None)?;
        ensure!(
            selected["agent"] == agent
                && selected["agentSessionId"] == native
                && selected["status"] == "running",
            "无法确认会话，请检查列表，勿重复启动 / Verify in session list before retrying"
        );
        let profile = clean(selected["profile"].as_str().unwrap_or("Core default"), 76);
        let hint = self.t(
            "在手机上刷新项目即可继续。已在运行的会话沿用原配置。",
            "Refresh the project on your phone. Live sessions keep their profile.",
        );
        Ok(View::new(
            self.t("会话已就绪", "Session ready"),
            format!("{agent} · {profile}\n{hint}"),
        ))
    }
}

#[test]
fn resume_delegates_profile_to_core_and_checks_history_identity() {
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
        assert!(body.get("profile").is_none());
        assert_eq!(body["replaces"], "old");
        old["projectId"] = json!("other");
        assert!(resume_body(&info, &b, &h, &[old]).is_err());
        h["agentSessionId"] = json!("--last");
        assert!(resume_body(&info, &b, &h, &[]).is_err());
    }
}
