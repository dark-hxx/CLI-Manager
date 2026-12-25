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
    pub(super) mapping: Option<clim_plugin_sdk::ProjectRef>,
    project_page: usize,
    projects: Vec<overview::Project>,
    pending: Option<overview::Project>,
    displayed_project: Option<String>,
    profile_pages: [usize; 2],
    profile_options: [Vec<String>; 2],
    history_tab: bool,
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
        if let Some(rest) = action.strip_prefix("profiles.") {
            let (tool, n) = rest.split_once('.').context("Invalid page")?;
            let slot = match tool {
                "codex" => 0,
                "claude" => 1,
                _ => bail!("Unknown CLI"),
            };
            self.profile_pages[slot] = n.parse()?;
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
