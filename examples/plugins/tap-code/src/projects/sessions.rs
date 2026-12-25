use super::overview::profile_name;
use super::*;

const PAGE: usize = 4;

fn same_history(a: &Value, b: &Value) -> bool {
    [
        "projectId",
        "agent",
        "agentSessionId",
        "tapSessionId",
        "cwd",
    ]
    .iter()
    .all(|k| a[*k] == b[*k])
}

impl Choices {
    pub(super) fn clear_details(&mut self) {
        self.selected = None;
        self.approval = None;
        self.history = None;
    }

    pub(crate) fn recent(
        &mut self,
        c: &Client,
        b: &Binding,
        info: &Value,
        history: bool,
        sessions: Option<&Value>,
    ) -> Result<View> {
        let response;
        let (items, truncated) = if history {
            response = c.get(&format!("/history?projectId={}", b.project))?;
            (list(&response["items"])?, response["truncated"] == true)
        } else {
            (
                list(sessions.context("无法读取会话 / Sessions unavailable")?)?,
                false,
            )
        };
        self.session_card(b, info, history, items, truncated)
    }

    fn session_card(
        &mut self,
        b: &Binding,
        info: &Value,
        history: bool,
        items: &[Value],
        truncated: bool,
    ) -> Result<View> {
        if self.history_tab != history {
            self.history_tab = history;
            self.session_page = 0;
            self.clear_details();
        }
        let mut rows: Vec<_> = items
            .iter()
            .filter(|r| r["projectId"] == b.project)
            .collect();
        if !history {
            rows.sort_by_key(|s| s["status"] != "running");
        }
        let count = rows.len();
        let pages = count.div_ceil(PAGE).max(1);
        self.session_page = self.session_page.min(pages - 1);
        self.items = rows
            .into_iter()
            .skip(self.session_page * PAGE)
            .take(PAGE)
            .cloned()
            .collect();
        let title = if history {
            self.t("原生历史", "Native history")
        } else {
            self.t("项目会话", "Project sessions")
        };
        let body = if count == 0 {
            self.t(
                "暂无记录 · 同步项目后刷新",
                "No entries · sync a project and refresh",
            )
            .to_owned()
        } else {
            format!(
                "{count}{} · {}/{}",
                if truncated { "+" } else { "" },
                self.session_page + 1,
                pages
            )
        };
        let mut v = View::new(title, body);
        let kind = if history { "history" } else { "session" };
        let mut selected = None;
        for (i, s) in self.items.iter().enumerate() {
            let tool = text(&s["agent"]);
            let title = s["title"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| s["prompt"].as_str())
                .unwrap_or_else(|| text(&s["id"]));
            let active = if history {
                self.history.as_ref().is_some_and(|h| same_history(h, s))
            } else {
                self.selected.as_ref().is_some_and(|id| s["id"] == *id)
            };
            let marker = if active { "▾ " } else { "" };
            if active {
                selected = Some(s.clone());
            }
            let label = if history {
                format!("{marker}{tool} · {}", clean(title, 118))
            } else {
                let state = if s["status"] == "running" {
                    self.t("进行中", "Live")
                } else {
                    self.t("已结束", "Ended")
                };
                let profile = profile_name(info, tool, s["profile"].as_str());
                format!(
                    "{marker}{state} · {tool} · {profile} · {}",
                    clean(title, 72)
                )
            };
            v = v.action(format!("{kind}.{i}"), clean(&label, 166));
        }
        v = self.paging(
            v,
            "recent.page",
            self.t("会话", "Entries"),
            self.session_page,
            pages,
        );
        v = if history {
            v.action("board.active", self.t("项目会话", "Sessions"))
        } else {
            v.action("board.history", self.t("历史续聊", "Resume history"))
        };
        let Some(item) = selected else {
            self.clear_details();
            return Ok(v);
        };
        if history {
            Ok(self.history_details(v, b, info, &item))
        } else {
            self.session_details(v, b, &item)
        }
    }

    fn history_details(&self, mut v: View, b: &Binding, info: &Value, item: &Value) -> View {
        let tool = text(&item["agent"]);
        v.0.body.push_str(&format!(
            "\n{} · {}\nTap Code: {}\n{}",
            clean(tool, 30),
            clean(text(&item["agentSessionId"]), 98),
            clean(text(&item["tapSessionId"]), 98),
            clean(text(&item["prompt"]), 340)
        ));
        if key(&item["tapSessionId"]).is_ok() {
            v = v.action(
                "linked",
                self.t("核对并选择关联会话", "Select linked session"),
            );
        }
        if matches!(tool, "codex" | "claude") && key(&item["agentSessionId"]).is_ok() {
            let profile = if b.follow.contains(tool) {
                self.t("跟随本地供应商", "Follow local provider").into()
            } else {
                profile_name(info, tool, b.profiles.get(tool).map(String::as_str))
            };
            v = v.confirm(
                "workspace.resume",
                format!("{} · {profile}", self.t("继续会话", "Resume session")),
            );
        }
        v
    }

    fn session_details(&mut self, mut v: View, b: &Binding, s: &Value) -> Result<View> {
        let sid = checked(s, &b.project, None)?;
        v.0.body.push_str(&format!(
            "\n{} · {sid}\n{}",
            clean(text(&s["agent"]), 32),
            clean(text(&s["profile"]), 64)
        ));
        if s["status"] != "running" || b.session.as_deref() != Some(sid) {
            self.approval = None;
            v.0.body.push_str(self.t(
                "\n未运行或未选中，无法实时连接。",
                "\nNot running or not selected.",
            ));
            return Ok(v);
        }
        if s["restartEnds"] == true {
            v.0.body
                .push_str(self.t("\n重启将结束会话。", "\nRestart ends this session."));
        }
        if let Some((id, approval)) = &self.approval {
            if id == sid
                && s["approval"] == *approval
                && let Some(msg) = reviewable(approval)
            {
                v.0.body.push('\n');
                v.0.body.push_str(&msg);
                return Ok(v
                    .confirm("allow", self.t("仅允许一次", "Allow once"))
                    .confirm("deny", self.t("拒绝", "Deny")));
            }
            self.approval = None;
            v.0.body.push_str(self.t(
                "\n审批已变化，请重新核对。",
                "\nApproval changed; review again.",
            ));
        }
        v.0.body.push_str(self.t(
            "\n已选中，可从插件终端查看或接管。",
            "\nSelected. Watch or take control via plugin terminals.",
        ));
        Ok(v.action("review", self.t("检查待审批", "Check approval")))
    }

    pub(super) fn session_action(
        &mut self,
        c: &mut Client,
        local: u64,
        action: &str,
    ) -> Result<Option<String>> {
        if let Some(n) = action.strip_prefix("recent.page.") {
            self.session_page = n.parse()?;
            self.clear_details();
            return Ok(None);
        }
        let b = c
            .bindings
            .get_mut(&local)
            .context("请先绑定项目 / Bind a project")?;
        if let Some((kind, n)) = action.split_once('.') {
            let item = self
                .items
                .get(n.parse::<usize>()?)
                .context("选择已过期 / Selection expired")?
                .clone();
            ensure!(
                item["projectId"] == b.project,
                "项目已变更 / Project changed"
            );
            match kind {
                "session" if !self.history_tab => {
                    let sid = checked(&item, &b.project, None)?.to_owned();
                    let collapse = self.selected.as_ref() == Some(&sid);
                    self.clear_details();
                    if !collapse {
                        b.session = (item["status"] == "running").then(|| sid.clone());
                        self.selected = Some(sid);
                        c.save()?;
                    }
                }
                "history" if self.history_tab => {
                    let collapse = self
                        .history
                        .as_ref()
                        .is_some_and(|v| same_history(v, &item));
                    self.clear_details();
                    if !collapse {
                        self.history = Some(item);
                    }
                }
                _ => bail!("选择已失效 / Stale selection"),
            }
            return Ok(None);
        }
        if action == "linked" {
            let h = self
                .history
                .as_ref()
                .context("请选择历史 / Select history")?;
            let sid = key(&h["tapSessionId"])?;
            let session = c.get(&format!("/sessions/{sid}"))?;
            let b = c
                .bindings
                .get_mut(&local)
                .context("请重新绑定 / Bind again")?;
            b.session = Some(linked_session(h, &session, &b.project)?);
            c.save()?;
            return Ok(Some(
                self.t(
                    "已选中运行中的会话，可从插件终端查看或接管。",
                    "Live session selected. Watch or take control via plugin terminals.",
                )
                .into(),
            ));
        }
        ensure!(
            matches!(action, "review" | "allow" | "deny"),
            "Unknown operation"
        );
        let sid = b
            .session
            .clone()
            .context("请先选择会话 / Select a session")?;
        ensure!(
            self.selected.as_ref() == Some(&sid),
            "选择已过期 / Selection expired"
        );
        let project = b.project.clone();
        let all = c.get("/sessions")?;
        let current = list(&all)?
            .iter()
            .find(|s| s["id"] == sid && s["projectId"] == project && s["status"] == "running")
            .context("会话已变化 / Session changed")?;
        let approval = &current["approval"];
        let old = self.approval.take();
        if approval.is_null() {
            return Ok(Some(self.t("没有待审批操作", "No pending approval").into()));
        }
        let aid = key(&approval["id"])?;
        if action == "review" {
            ensure!(
                reviewable(approval).is_some(),
                "复杂或过长的请求需在原终端核对 / Review this request in the terminal"
            );
            self.approval = Some((sid, approval.clone()));
            return Ok(None);
        }
        ensure!(
            old == Some((sid.clone(), approval.clone())),
            "审批已变化，请重新核对 / Approval changed; review again"
        );
        let result = c.post(
            &format!("/sessions/{sid}/approvals/{aid}"),
            json!({"decision":action}),
        )?;
        ensure!(
            result["ok"] == true,
            "审批结果未确认，请刷新 / Refresh to verify"
        );
        Ok(Some(self.t("已提交审批", "Decision submitted").into()))
    }
}

#[test]
fn selected_session_survives_reorder_but_not_replaced_approval() -> Result<()> {
    let b = Binding {
        project: "p".into(),
        session: Some("a".into()),
        ..Default::default()
    };
    let approval = json!({"id":"1","tool":"Shell","summary":"sample","detail":"echo test"});
    let mut rows = vec![
        json!({"projectId":"p","id":"a","status":"running","approval":approval}),
        json!({"projectId":"p","id":"b","status":"running"}),
        json!({"projectId":"other","id":"secret","status":"running"}),
    ];
    let mut state = Choices {
        selected: Some("a".into()),
        approval: Some(("a".into(), approval)),
        ..Default::default()
    };
    rows.swap(0, 1);
    let card = state.session_card(&b, &Value::Null, false, &rows, false)?;
    assert!(card.0.actions.iter().any(|a| a.id == "allow" && a.confirm));
    assert_eq!(state.items.len(), 2);
    assert!(card.0.body.contains("echo test"));
    rows[1]["approval"]["detail"] = json!("other");
    let card = state.session_card(&b, &Value::Null, false, &rows, false)?;
    assert!(
        !card
            .0
            .actions
            .iter()
            .any(|a| a.id == "allow" || a.id == "deny")
    );
    assert!(state.approval.is_none());
    Ok(())
}

#[test]
fn history_confirmation_is_scoped_to_identity_and_current_page() -> Result<()> {
    let b = Binding {
        project: "p".into(),
        ..Default::default()
    };
    let items:Vec<_>=(0..8).map(|i|json!({"projectId":"p","agent":"codex","agentSessionId":format!("native{i}"),"tapSessionId":format!("s{i}")})).collect();
    let mut state = Choices {
        history_tab: true,
        history: Some(items[0].clone()),
        ..Default::default()
    };
    let v = state.session_card(&b, &Value::Null, true, &items, true)?;
    assert!(v.0.actions.iter().any(|a| a.id == "recent.page.1"));
    assert!(
        v.0.actions
            .iter()
            .any(|a| a.id == "workspace.resume" && a.confirm)
    );
    state.session_page = 1;
    let v = state.session_card(&b, &Value::Null, true, &items, true)?;
    assert!(
        !v.0.actions
            .iter()
            .any(|a| a.id == "workspace.resume" || a.id == "linked")
    );
    assert!(state.history.is_none());
    Ok(())
}
