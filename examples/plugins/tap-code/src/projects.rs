use crate::{
    Client, View, clean,
    core::{Binding, key},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
mod continuation;
mod overview;
mod sessions;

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

#[derive(Default)]
pub struct Choices {
    pub(super) english: bool,
    pub(crate) edit_binding: bool,
    project_page: usize,
    project_query: String,
    projects: Vec<overview::Project>,
    pending: Option<overview::Project>,
    displayed_project: Option<String>,
    history_tab: bool,
    history_cache: Option<sessions::HistoryCache>,
    query: String,
    agent_filter: Option<&'static str>,
    session_page: usize,
    items: Vec<Value>,
    selected: Option<String>,
    history: Option<Value>,
    approval: Option<(String, Value)>,
}

impl Choices {
    fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { zh }
    }

    fn paging(&self, mut v: View, id: &str, label: &str, page: usize, pages: usize) -> View {
        let button = |n: usize| format!("{id}.{n}");
        if page > 0 {
            v = v.action(button(page - 1), format!("‹ {label} {}/{}", page, pages));
        }
        if page + 1 < pages {
            v = v.action(
                button(page + 1),
                format!("{label} {}/{} ›", page + 2, pages),
            );
        }
        v
    }

    pub(crate) fn act(
        &mut self,
        c: &mut Client,
        local: u64,
        action: &str,
        value: Option<&str>,
    ) -> Result<Option<String>> {
        ensure!(
            c.bindings.get(&local).map(|b| &b.project) == self.displayed_project.as_ref(),
            "绑定已变更，请刷新 / Binding changed; refresh first"
        );
        if action == "unbind" || action.starts_with("bind.") {
            return self.bind(c, local, action, value);
        }
        if self.history_tab && matches!(action, "recent.search" | "recent.clear" | "recent.agent") {
            self.filter_history(action, value)?;
            return Ok(None);
        }
        self.session_action(c, local, action)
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
fn legacy_bindings_roundtrip_without_migration() -> Result<()> {
    let legacy = json!({
        "project":"remote","name":"demo","session":"current",
        "profiles":{"codex":"old"},"sources":{"codex":24},
        "core_choices":["codex"],"follow":["claude"],"mappings":{"claude":{"25":"missing"}}
    });
    let binding: Binding = serde_json::from_value(legacy.clone())?;
    assert_eq!(serde_json::to_value(binding)?, legacy);
    Ok(())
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
