//! 每个直启 CLI 独立收件箱。原始 Hook 只在 stdin 里，文件仅携带父子标识、短角色名和事件。
//! 不读取事件指定的文件。外部配置的检查与显式安装另见 setup。
use super::{Source, Workspace, discovery::valid_child};
use crate::{model::Tool, style::*};
use gpui::{ClipboardItem, Context, Div, prelude::*, px};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub(crate) const KEY: &str = "FARDOCK_AGENT_CHANNEL";
const PREFIX: &str = "fardock-agent-";
const MAX_BYTES: usize = 256 * 1024;

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Copy, Clone)]
enum Kind {
    SessionStart,
    SubagentStart,
    SubagentStop,
}

#[derive(Deserialize)]
struct Payload {
    #[serde(alias = "hookEventName", alias = "event")]
    hook_event_name: Kind,
    #[serde(alias = "sessionId", alias = "thread_id")]
    session_id: String,
    #[serde(default, alias = "agentId")]
    agent_id: Option<String>,
    #[serde(default, alias = "agentType")]
    agent_type: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Signal {
    kind: Kind,
    parent: String,
    agent: Option<String>,
    role: Option<String>,
}

fn safe_role(name: &str) -> bool {
    name.len() <= 48 && valid_child(name)
}

impl Signal {
    fn valid(&self) -> bool {
        crate::session_history::valid_id(&self.parent)
            && self.role.as_deref().is_none_or(safe_role)
            && match self.kind {
                Kind::SessionStart => self.agent.is_none(),
                _ => self.agent.as_deref().is_some_and(valid_child),
            }
    }

    fn decode(input: &[u8]) -> Option<Self> {
        if input.len() > MAX_BYTES {
            return None;
        }
        let raw: Payload =
            serde_json::from_slice(input.strip_prefix(b"\xef\xbb\xbf").unwrap_or(input)).ok()?;
        let signal = Self {
            kind: raw.hook_event_name,
            parent: raw.session_id,
            agent: raw.agent_id,
            role: raw.agent_type.filter(|s| safe_role(s)),
        };
        signal.valid().then_some(signal)
    }
}

pub(crate) struct Bridge {
    dir: tempfile::TempDir,
    pub(super) started: SystemTime,
}

impl Bridge {
    pub(crate) fn new() -> std::io::Result<Self> {
        tempfile::Builder::new()
            .prefix(PREFIX)
            .rand_bytes(24)
            .tempdir()
            .map(|dir| Self {
                dir,
                started: SystemTime::now(),
            })
    }

    pub(crate) fn key(&self) -> Option<String> {
        Some(self.dir.path().file_name()?.to_str()?.to_owned())
    }

    fn drain(path: &Path) -> Vec<Signal> {
        let Ok(files) = fs::read_dir(path) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        for entry in files.take(64).flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "event")
                || !crate::extensions::local_drive_metadata(&path)
                    .is_some_and(|m| m.is_file() && m.len() < 512)
            {
                continue;
            }
            if let Ok(file) = fs::File::open(&path)
                && let Ok(event) = serde_json::from_reader::<_, Signal>(file.take(512))
                && event.valid()
            {
                events.push(event);
            }
            let _ = fs::remove_file(path);
        }
        // 同批开始与结束即使文件系统枚举逆序，也不能复活已结束的子任务。
        events.sort_by_key(|event| event.kind as u8);
        events
    }
}

fn inbox(key: &str) -> Option<PathBuf> {
    let suffix = key.strip_prefix(PREFIX)?;
    if suffix.len() != 24 || !suffix.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let path = std::env::temp_dir().join(key);
    crate::extensions::local_drive_metadata(&path)
        .filter(|m| m.is_dir())
        .map(|_| path)
}

fn send(path: &Path, event: Signal) -> std::io::Result<()> {
    if fs::read_dir(path)?.take(128).count() >= 128 {
        return Ok(());
    }
    let mut output = tempfile::NamedTempFile::new_in(path)?;
    serde_json::to_writer(&mut output, &event)?;
    output.flush()?;
    let final_path = output.path().with_extension("event");
    output.persist_noclobber(final_path)?;
    Ok(())
}

// CLI 在非 FarDock 终端也可能执行已配置的 Hook。没有本次启动标识时立即静默返回。
pub(crate) fn handle() {
    let Some(path) = std::env::var(KEY).ok().and_then(|key| inbox(&key)) else {
        return;
    };
    let mut data = Vec::new();
    if std::io::stdin()
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut data)
        .is_ok()
        && let Some(signal) = Signal::decode(&data)
    {
        let _ = send(&path, signal);
    }
}

pub(super) fn snippet(executable: &Path) -> Option<String> {
    let path = executable.to_str()?;
    if !executable.is_absolute()
        || !crate::terminal::safe_argument(path)
        || path.contains(['$', '\u{60}'])
    {
        return None;
    }
    let exe = path.replace('\'', "''");
    let command = format!(
        "powershell.exe -NoLogo -NoProfile -NonInteractive -Command \"& '{exe}' --subagent-hook\""
    );
    let mut hooks = serde_json::Map::new();
    for event in ["SessionStart", "SubagentStart", "SubagentStop"] {
        hooks.insert(
            event.into(),
            serde_json::json!([{"hooks":[{"type":"command","command":command,"timeout":5}]}]),
        );
    }
    serde_json::to_string_pretty(&serde_json::json!({"hooks":hooks})).ok()
}

impl Workspace {
    pub(crate) fn agent_hook_options(&self, p: Theme, cx: &Context<Self>) -> Div {
        let sources = p
            .button("agent-sources", self.t("选择来源", "Sources"))
            .on_click(cx.listener(|ui, _, _, cx| ui.open_sessions(None, cx)));
        let copy = p
            .button("agent-hook-config", self.t("复制 Hook 配置", "Copy hooks"))
            .on_click(cx.listener(|ui, _, _, cx| {
                if let Some(config) = std::env::current_exe().ok().and_then(|path| snippet(&path)) {
                    cx.write_to_clipboard(ClipboardItem::new_string(config));
                    ui.show(
                        ui.t(
                            "已复制片段，请手动合并，勿覆盖已有 Hook",
                            "Copied. Merge with existing hooks; do not overwrite them.",
                        ),
                        cx,
                    );
                } else {
                    ui.show(
                        ui.t(
                            "当前程序路径不支持生成 Hook 命令",
                            "Unsupported application path for hook command",
                        ),
                        cx,
                    );
                }
            }));
        let mut status = col().gap(px(6.));
        for (index, tool) in [Tool::Codex, Tool::Claude].into_iter().enumerate() {
            let source = self.prefs.session_sources.get(tool);
            let native = source.is_some_and(|root| {
                crate::session_history::native_source(
                    tool,
                    root,
                    self.prefs.session_sources.home(tool),
                )
            });
            let state = if native {
                self.t("已选择原生目录", "Native folder selected")
            } else if source.is_some() {
                self.t("外部目录 · 手动关联", "External folder · Manual link")
            } else {
                self.t("未选择历史来源", "No history folder selected")
            };
            let action = if self.agents.setup_busy {
                self.t("处理中…", "Working…")
            } else if native {
                self.t("检查安装 / 移除", "Check install / removal")
            } else {
                self.t("选择来源", "Choose folder")
            };
            let button = p
                .button(("agent-setup", index), action)
                .h(px(28.))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if native {
                        ui.review_agent_hooks(tool, cx);
                    } else {
                        ui.open_sessions(None, cx);
                    }
                }));
            status = status.child(
                row()
                    .gap(px(8.))
                    .child(crate::editor::tool_icon(tool, p))
                    .child(text(tool.label(), 13., p.text).w(px(98.)))
                    .child(
                        text(state, 12., if native { p.accent } else { p.sub })
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .child(button),
            );
        }
        let help = self.t(
            "检查后确认才写入。请在 CLI 中核对启用与信任，重开 CLI 后生效。也可以不安装，从终端栏手动关联主会话。",
            "Review before writing. Check enablement and trust in the CLI, then relaunch. Or link a parent from the tab bar without installing hooks.",
        );
        col()
            .gap(px(8.))
            .flex_none()
            .mt(px(18.))
            .child(
                row()
                    .gap(px(8.))
                    .child(icon(BRANCH, 16., p.accent))
                    .child(
                        text(self.t("子代理", "Subagents"), 14., p.text)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(sources)
                    .child(copy),
            )
            .child(status)
            .child(text(help, 12., p.sub).line_height(px(19.)))
    }

    fn receive_agent_event(&mut self, tab: u64, tool: Tool, event: Signal, cx: &mut Context<Self>) {
        let stop = event.kind == Kind::SubagentStop;
        let parent = event.parent;
        let Some(root) = self.prefs.session_sources.get(tool) else {
            return;
        };
        let Some(project) = self
            .tab(tab)
            .and_then(|tab| self.prefs.project(tab.project))
        else {
            return;
        };
        if !self.agents.panes.contains_key(&tab) {
            // 单独到达的 Stop 不构成可见子代理，也不触发磁盘扫描。
            if stop {
                return;
            }
            let source = Source {
                tool,
                root: root.to_owned(),
                cwd: project.path.clone(),
                parent: parent.clone(),
                file: PathBuf::new(),
            };
            self.watch_agents(tab, source, false, cx);
        }
        let Some(pane) = self.agents.panes.get_mut(&tab) else {
            return;
        };
        // 主线程不接受继承了环境的子线程把自己重新绑定成父线程。
        if pane.source.parent != parent || pane.source.tool != tool {
            return;
        }
        if let Some(id) = event.agent {
            pane.signal(&id, stop);
            if let Some(role) = event.role
                && pane.roles.len() < 128
            {
                pane.roles.insert(id, role);
            }
        }
        cx.notify();
    }

    pub(crate) fn listen_for_agents(
        &mut self,
        tab: u64,
        tool: Tool,
        bridge: Bridge,
        cx: &mut Context<Self>,
    ) {
        let path = bridge.dir.path().to_owned();
        self.agents.channels.insert(tab, (tool, bridge));
        cx.spawn(async move |view, cx| {
            loop {
                let inbox = path.clone();
                let events = cx
                    .background_executor()
                    .spawn(async move { Bridge::drain(&inbox) })
                    .await;
                let alive = view.update(cx, |ui, cx| {
                    if !ui.agents.channels.contains_key(&tab)
                        || ui.tab(tab).is_none_or(|t| !t.live() || t.tool != tool)
                    {
                        ui.agents.channels.remove(&tab);
                        return false;
                    }
                    for event in events {
                        ui.receive_agent_event(tab, tool, event, cx);
                    }
                    true
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(650))
                    .await;
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const INVALID_PARENT: &str = "018f0012-abcdef12-4000-8181-0123456789ab";
    #[test]
    fn bridge_is_per_launch_and_discards_content() -> std::io::Result<()> {
        let first = Bridge::new()?;
        let second = Bridge::new()?;
        let key = first.key().unwrap();
        let path = inbox(&key).unwrap();
        assert_eq!(path, first.dir.path());
        assert!(inbox("../bad").is_none());
        let data = br#"{"session_id":"018f0012-aaaa-4000-8181-0123456789ab","hook_event_name":"SubagentStart","agent_id":"test-123","agent_type":"Explore","transcript_path":"D:\\secret","prompt":"private"}"#;
        let signal = Signal::decode(data).unwrap();
        assert!(!serde_json::to_string(&signal)?.contains("private"));
        send(&path, signal)?;
        assert!(Bridge::drain(second.dir.path()).is_empty());
        let events = Bridge::drain(first.dir.path());
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].agent.as_deref(), Some("test-123"));
        assert_eq!(events[0].role.as_deref(), Some("Explore"));
        assert!(!safe_role("untrusted/path"));
        assert!(Bridge::drain(first.dir.path()).is_empty());
        drop(first);
        assert!(inbox(&key).is_none());
        Ok(())
    }
    #[test]
    fn rejects_unknown_and_inherited_hooks() {
        for (event, id, agent) in [
            ("Stop", "018f0012-aaaa-4000-8181-0123456789ab", "child"),
            (
                "SessionStart",
                "018f0012-aaaa-4000-8181-0123456789ab",
                "child",
            ),
            ("SubagentStop", INVALID_PARENT, "child"),
            (
                "SubagentStart",
                "018f0012-aaaa-4000-8181-0123456789ab",
                "../bad",
            ),
        ] {
            let json =
                serde_json::json!({"hook_event_name":event,"session_id":id,"agent_id":agent});
            assert!(Signal::decode(json.to_string().as_bytes()).is_none());
        }
    }
}
