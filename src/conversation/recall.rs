//! 各 CLI 自己记下的输入历史。对话视图里按上下键翻看时接在本次发送的前面，与终端里看到的一致：
//! Codex 不分项目，Claude Code 与 Antigravity CLI 只列当前项目的。只读不写，只在后台线程使用。
use super::composer::{Past, paste_label};
use crate::{cli, model::Tool, subagents::same_cwd, workspace::Workspace};
use gpui::{AppContext, Context};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

/// 只读文件末尾这么多，足够翻看。
const TAIL: u64 = 1024 * 1024;
const LIMIT: usize = 200;
const LONGEST: usize = 64 * 1024;

fn tail(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    file.seek(SeekFrom::Start(meta.len().saturating_sub(TAIL)))?;
    let mut bytes = Vec::new();
    file.take(TAIL).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// 统一换行，去掉空白与过长的。
fn tidy(text: &str) -> Option<String> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.trim();
    (!text.is_empty() && text.len() <= LONGEST).then(|| text.to_owned())
}

/// 旧的在前。读不到时为空。
fn read(tool: Tool, root: &Path, cwd: &Path) -> Vec<(String, Vec<String>)> {
    let Some(cli) = cli::adapter(tool) else {
        return Vec::new();
    };
    let found = cli
        .history(root)
        .into_iter()
        .find_map(|path| Some((tail(&path).ok()?, path)));
    let Some((bytes, path)) = found else {
        return Vec::new();
    };
    let mut places: HashMap<String, bool> = HashMap::new();
    let mut list: Vec<(String, Vec<String>)> = Vec::new();
    // 从中间开始读时，第一行可能不完整，解析不出就跳过。
    for line in bytes.rsplit(|b| *b == b'\n') {
        let Ok(row) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let text = cli
            .recalled(&row)
            .filter(|said| {
                said.place.as_ref().is_none_or(|place| {
                    *places
                        .entry(place.clone())
                        .or_insert_with(|| same_cwd(place, &path, cwd))
                })
            })
            .and_then(|said| Some((tidy(&said.text)?, said.pasted)));
        if let Some((text, pasted)) = text
            && list.last().is_none_or(|(last, _)| *last != text)
        {
            list.push((text, pasted.iter().filter_map(|part| tidy(part)).collect()));
            if list.len() == LIMIT {
                break;
            }
        }
    }
    list.reverse();
    list
}

impl Workspace {
    /// 重新读取 CLI 自己记下的输入历史，供上下键翻看。
    pub(super) fn chat_recall(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.tab(id) else { return };
        let chinese = self.lang() == crate::model::Language::Chinese;
        if let Some(meta) = tab.remote.clone() {
            let Some(host_arc) = self.plugins.shared_host() else {
                return;
            };
            let work = cx.background_spawn(async move {
                let bridge = host_arc
                    .lock()
                    .ok()
                    .and_then(|h| h.plugin_bridge(&meta.plugin_id).cloned())?;
                let resp = bridge
                    .call(
                        "telemetry.read_cli_history",
                        serde_json::json!({
                            "hostId": meta.host_id,
                            "sessionId": meta.session_id,
                            "limit": LIMIT,
                        }),
                        std::time::Duration::from_secs(10),
                    )
                    .ok()?;
                let entries = resp["entries"].as_array()?;
                let past: Vec<Past> = entries
                    .iter()
                    .filter_map(|v| v.as_str())
                    .filter_map(tidy)
                    .map(|text| Past {
                        text,
                        pasted: Vec::new(),
                    })
                    .collect();
                Some(past)
            });
            cx.spawn(async move |this, cx| {
                if let Some(past) = work.await {
                    let _ = this.update(cx, |ui, _| {
                        if let Some(view) = ui.chat_mut(id) {
                            view.composer.remember(past);
                        }
                    });
                }
            })
            .detach();
            return;
        }
        let tool = tab.tool;
        let place = self.prefs.project(tab.project).map(|p| p.path.clone());
        let Some((root, cwd)) = self.agent_root(id, tool).zip(place) else {
            return;
        };
        let work = cx.background_spawn(async move {
            let past = read(tool, &root, &cwd).into_iter();
            let past = past.map(|(text, pasted)| Past {
                text,
                pasted: pasted
                    .into_iter()
                    .map(|part| (paste_label(&part, chinese), part))
                    .collect(),
            });
            past.collect()
        });
        cx.spawn(async move |this, cx| {
            let past = work.await;
            let _ = this.update(cx, |ui, _| {
                if let Some(view) = ui.chat_mut(id) {
                    view.composer.remember(past);
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn write(path: &Path, rows: &[Value]) -> anyhow::Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        let rows: Vec<_> = rows.iter().map(Value::to_string).collect();
        // 开头是读了半截的一行。
        Ok(fs::write(path, format!("ago\"}}\n{}\n", rows.join("\n")))?)
    }

    fn said(tool: Tool, root: &Path, cwd: &Path) -> Vec<String> {
        let past = read(tool, root, cwd).into_iter();
        past.map(|(text, _)| text).collect()
    }

    #[test]
    fn each_cli_recalls_what_its_own_up_key_shows() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let home = dir.path();
        let (here, other) = (home.join("work"), home.join("other"));
        fs::create_dir_all(&here)?;
        fs::create_dir_all(&other)?;
        let sessions = home.join("codex/sessions");
        let row = |text: &str| json!({"session_id": "a", "ts": 1, "text": text});
        write(
            &home.join("codex/history.jsonl"),
            &[
                row("别的会话"),
                row("两行\r\n第二行"),
                row("一样"),
                row("一样"),
                row("  "),
            ],
        )?;
        assert_eq!(
            said(Tool::Codex, &sessions, &here),
            ["别的会话", "两行\n第二行", "一样"]
        );

        let projects = home.join("claude/projects");
        let row = |text: &str, place: &Path, pastes: Value| json!({"display": text, "project": place, "pastedContents": pastes});
        write(
            &home.join("claude/history.jsonl"),
            &[
                row("别的项目", &other, json!({})),
                row("本项目", &here, json!({})),
                row("/effort high ", &here, json!({})),
                row("/compact", &here, json!({})),
                row(
                    "看 [Pasted text #2 +1 lines] 吧",
                    &here,
                    json!({"2": {"id": 2, "type": "text", "content": "甲\n乙"}}),
                ),
                row(
                    "看[Pasted text #3 +3 lines]吧",
                    &here,
                    json!({"3": {"id": 3, "type": "text", "content": "1\n2\n3\n4"}}),
                ),
                row(
                    "[Pasted text #1 +9 lines]",
                    &here,
                    json!({"1": {"id": 1, "type": "text", "contentHash": "x"}}),
                ),
            ],
        )?;
        assert_eq!(
            said(Tool::Claude, &projects, &here),
            ["本项目", "/compact", "看 甲\n乙 吧", "看\n1\n2\n3\n4\n吧"]
        );
        // 长的一段记得是贴上来的，翻出来时仍收成小胶囊。
        let long = read(Tool::Claude, &projects, &here).pop().unwrap();
        assert_eq!(long.1, ["1\n2\n3\n4"]);

        let root = home.join("gemini");
        write(
            &root.join("antigravity-cli/history.jsonl"),
            &[
                json!({"display": "别处", "workspace": other, "timestamp": 1}),
                json!({"display": "这里", "workspace": here, "timestamp": 2}),
                json!({"display": "/clear", "type": "slash_command", "workspace": here, "timestamp": 3}),
            ],
        )?;
        assert_eq!(said(Tool::Agy, &root, &here), ["这里"]);
        assert!(read(Tool::Codex, &home.join("none/sessions"), &here).is_empty());
        Ok(())
    }
}
