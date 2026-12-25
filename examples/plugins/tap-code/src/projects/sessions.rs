use super::overview::profile_name;
use super::*;

const PAGE: usize = 4;

// Keep one bounded response for paging, filters and pairing polls, never for a launch.
pub(super) struct HistoryCache {
    backend: String,
    project: String,
    response: Value,
}

fn last_update(item: &Value) -> Option<i64> {
    item["updatedAt"]
        .as_i64()
        .or_else(|| item["createdAt"].as_i64())
}

fn local_update(item: &Value, zone: &jiff::tz::TimeZone) -> String {
    last_update(item)
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map(|time| {
            time.to_zoned(zone.clone())
                .strftime("%Y-%m-%d %H:%M · ")
                .to_string()
        })
        .unwrap_or_default()
}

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

    pub(crate) fn invalidate_history(&mut self) {
        self.history_cache = None;
    }

    pub(super) fn filter_history(&mut self, action: &str, value: Option<&str>) -> Result<()> {
        match action {
            "recent.search" => {
                let text = value.context("Missing search")?.trim();
                ensure!(
                    text.len() <= 100 && !text.chars().any(char::is_control),
                    "搜索内容过长或包含控制符 / Invalid search (100 bytes max)"
                );
                self.query = text.to_owned();
            }
            "recent.agent" => {
                self.agent_filter = match value {
                    Some("all") => None,
                    Some("codex") => Some("codex"),
                    Some("claude") => Some("claude"),
                    _ => bail!("Unknown history filter"),
                }
            }
            "recent.clear" => {
                self.query.clear();
                self.agent_filter = None;
            }
            _ => bail!("Unknown filter action"),
        }
        self.session_page = 0;
        self.clear_details();
        Ok(())
    }

    pub(crate) fn recent(
        &mut self,
        c: &Client,
        b: &Binding,
        info: &Value,
        history: bool,
        sessions: Option<&Value>,
    ) -> Result<View> {
        if !history {
            let items = list(sessions.context("无法读取会话 / Sessions unavailable")?)?;
            return self.session_card(b, info, false, items, false, sessions);
        }
        let cache = match self.history_cache.take() {
            Some(cache) if cache.backend == c.backend && cache.project == b.project => cache,
            _ => HistoryCache {
                backend: c.backend.clone(),
                project: b.project.clone(),
                response: c.get(&format!("/history?projectId={}", b.project))?,
            },
        };
        let items = list(&cache.response["items"])?;
        let view = self.session_card(
            b,
            info,
            true,
            items,
            cache.response["truncated"] == true,
            sessions,
        )?;
        self.history_cache = Some(cache);
        Ok(view)
    }

    fn session_card(
        &mut self,
        b: &Binding,
        info: &Value,
        history: bool,
        items: &[Value],
        truncated: bool,
        sessions: Option<&Value>,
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
        if history {
            rows.sort_by_key(|r| std::cmp::Reverse(last_update(r)));
            let mut seen = std::collections::HashSet::new();
            let query = self.query.to_lowercase();
            rows.retain(|r| {
                let Some(agent) = r["agent"].as_str() else {
                    return false;
                };
                let Ok(id) = key(&r["agentSessionId"]) else {
                    return false;
                };
                !id.starts_with('-')
                    && seen.insert((agent, id))
                    && self.agent_filter.is_none_or(|filter| agent == filter)
                    && (query.is_empty()
                        || ["title", "prompt", "agentSessionId"].iter().any(|k| {
                            r[*k]
                                .as_str()
                                .is_some_and(|s| s.to_lowercase().contains(&query))
                        }))
            });
        } else {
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
            self.t("会话历史", "Session history")
        } else {
            self.t("项目会话", "Project sessions")
        };
        let filtered = history && (!self.query.is_empty() || self.agent_filter.is_some());
        let mut body = if count == 0 && filtered {
            self.t("没有匹配的历史", "No matching history").to_owned()
        } else if count == 0 {
            self.t(
                "暂无记录 · 同步项目后刷新",
                "No entries · sync a project and refresh",
            )
            .to_owned()
        } else {
            format!(
                "{count}{} · {}/{}",
                if truncated && !filtered { "+" } else { "" },
                self.session_page + 1,
                pages
            )
        };
        if truncated {
            body.push_str(self.t(
                "\n仅显示和搜索内核返回的最近记录",
                "\nLimited to recent history returned by Core",
            ));
        }
        let mut v = View::new(title, body);
        if history {
            let query = clean(&self.query, 96);
            v = v
                .input(
                    "recent.search",
                    self.t("搜索历史", "Search"),
                    if self.query.is_empty() {
                        self.t("标题、首条消息或 ID", "Title, first prompt or ID")
                    } else {
                        &query
                    },
                )
                .choice(
                    "recent.agent",
                    self.t("工具", "Tool"),
                    self.agent_filter.unwrap_or("all"),
                    vec![
                        ("all".into(), self.t("全部", "All").into()),
                        ("codex".into(), "Codex".into()),
                        ("claude".into(), "Claude Code".into()),
                    ],
                );
            if filtered {
                v = v.action("recent.clear", self.t("清空筛选", "Clear filters"));
            }
            v = v.action("history.refresh", self.t("刷新历史", "Refresh history"));
        }
        let zone = jiff::tz::TimeZone::system();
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
                format!(
                    "{marker}{}{tool} · {}",
                    local_update(s, &zone),
                    clean(title, 118)
                )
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
            v.action("board.history", self.t("会话历史", "History"))
        };
        let Some(item) = selected else {
            self.clear_details();
            return Ok(v);
        };
        if history {
            let live = sessions.and_then(Value::as_array).is_some_and(|rows| {
                rows.iter().any(|s| {
                    s["id"] == item["tapSessionId"] && linked_session(&item, s, &b.project).is_ok()
                })
            });
            Ok(self.history_details(v, &item, live))
        } else {
            self.session_details(v, b, &item)
        }
    }

    fn history_details(&self, mut v: View, item: &Value, live: bool) -> View {
        let tool = text(&item["agent"]);
        v.0.body.push_str(&format!(
            "\n{} · {}\nTap Code: {}\n{}",
            clean(tool, 30),
            clean(text(&item["agentSessionId"]), 98),
            clean(text(&item["tapSessionId"]), 98),
            clean(text(&item["prompt"]), 340)
        ));
        if live && !matches!(tool, "codex" | "claude") {
            v = v.action(
                "linked",
                self.t("核对并选择关联会话", "Select linked session"),
            );
        }
        if matches!(tool, "codex" | "claude") && key(&item["agentSessionId"]).is_ok() {
            v = v.confirm(
                "workspace.resume",
                if live {
                    self.t(
                        "选择运行中会话 · 不会重启",
                        "Select live session without restarting",
                    )
                } else {
                    self.t("继续会话 · 使用 Core 配置", "Resume with Core settings")
                },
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
    let card = state.session_card(&b, &Value::Null, false, &rows, false, None)?;
    assert!(card.0.actions.iter().any(|a| a.id == "allow" && a.confirm));
    assert_eq!(state.items.len(), 2);
    assert!(card.0.body.contains("echo test"));
    rows[1]["approval"]["detail"] = json!("other");
    let card = state.session_card(&b, &Value::Null, false, &rows, false, None)?;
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
    let v = state.session_card(&b, &Value::Null, true, &items, true, None)?;
    assert!(v.0.actions.iter().any(|a| a.id == "recent.page.1"));
    assert!(
        v.0.actions
            .iter()
            .any(|a| a.id == "workspace.resume" && a.confirm)
    );
    assert!(!v.0.actions.iter().any(|a| a.id == "linked"));
    let sessions = json!([{"projectId":"p","agent":"codex","id":"s0","agentSessionId":"native0","status":"running"}]);
    let live = state.session_card(&b, &Value::Null, true, &items, true, Some(&sessions))?;
    assert!(live.0.actions.iter().any(|a| a.id == "workspace.resume"
        && (a.label.contains("不会重启") || a.label.contains("without restarting"))));
    assert!(!live.0.actions.iter().any(|a| a.id == "linked"));
    state.session_page = 1;
    let v = state.session_card(&b, &Value::Null, true, &items, true, None)?;
    assert!(
        !v.0.actions
            .iter()
            .any(|a| a.id == "workspace.resume" || a.id == "linked")
    );
    assert!(state.history.is_none());
    Ok(())
}

#[test]
fn history_filters_sort_and_deduplicate_without_crossing_projects() -> Result<()> {
    let mut state = Choices::default();
    let b = Binding {
        project: "p".into(),
        ..Default::default()
    };
    let entries = vec![
        json!({"projectId":"p","agent":"codex","agentSessionId":"abc","title":"Old copy","updatedAt":1000}),
        json!({"projectId":"other","agent":"codex","agentSessionId":"abc","title":"Private","updatedAt":6000}),
        json!({"projectId":"p","agent":"claude","agentSessionId":"abc","title":"Claude","createdAt":3000}),
        json!({"projectId":"p","agent":"codex","agentSessionId":"abc","title":"Fresh","prompt":"继续开发","updatedAt":4000}),
        json!({"projectId":"p","agent":"codex","agentSessionId":"--last","title":"Bad ID","updatedAt":5000}),
    ];
    let card = state.session_card(&b, &Value::Null, true, &entries, false, None)?;
    assert_eq!(state.items.len(), 2);
    assert!(
        card.0
            .actions
            .iter()
            .any(|a| a.id == "history.0" && a.label.contains("Fresh"))
    );
    state.history = Some(state.items[0].clone());
    state.filter_history("recent.search", Some("继续"))?;
    assert!(state.history.is_none());
    state.session_card(&b, &Value::Null, true, &entries, false, None)?;
    assert_eq!(state.items, [entries[3].clone()]);
    state.filter_history("recent.agent", Some("claude"))?;
    let card = state.session_card(&b, &Value::Null, true, &entries, true, None)?;
    assert!(state.items.is_empty());
    assert!(card.0.actions.iter().any(|a| a.id == "recent.clear"));
    state.filter_history("recent.clear", None)?;
    state.filter_history("recent.agent", Some("claude"))?;
    state.session_card(&b, &Value::Null, true, &entries, false, None)?;
    assert_eq!(state.items, [entries[2].clone()]);
    assert!(
        state
            .filter_history("recent.agent", Some("invalid"))
            .is_err()
    );
    Ok(())
}
