//! 各 CLI 自己记下的输入历史。对话视图里按上下键翻看时接在本次发送的前面，与终端里看到的一致：
//! Codex 不分项目，Claude Code 与 Antigravity CLI 只列当前项目的。只读不写，只在后台线程使用。
use crate::{model::Tool, subagents::same_cwd, workspace::Workspace};
use gpui::{AppContext, Context};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

/// 只读文件末尾这么多，足够翻看。
const TAIL: u64 = 1024 * 1024;
const LIMIT: usize = 200;
const LONGEST: usize = 64 * 1024;

fn files(tool: Tool, root: &Path) -> Vec<PathBuf> {
    match tool {
        Tool::Agy => vec![
            root.join("history.jsonl"),
            root.join("antigravity-cli").join("history.jsonl"),
        ],
        // 会话目录的上一级是 CLI 的主目录。
        _ => root
            .parent()
            .map(|home| home.join("history.jsonl"))
            .into_iter()
            .collect(),
    }
}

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

/// Claude Code 把较长的粘贴另外存放，原处只留 `[Pasted text #1 +2 lines]`。内容找不回来时返回 None。
fn pasted(shown: &str, pastes: &Value) -> Option<String> {
    let mut text = String::new();
    let mut rest = shown;
    while let Some(start) = rest.find("[Pasted text #") {
        let mark = &rest[start..];
        let end = mark.find(']')?;
        let id: String = mark["[Pasted text #".len()..end]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        text.push_str(&rest[..start]);
        text.push_str(pastes[id.as_str()]["content"].as_str()?);
        rest = &mark[end + 1..];
    }
    text.push_str(rest);
    Some(text)
}

/// 一行记录里的那句话；不属于当前项目或不该翻出来的返回 None。
fn said(tool: Tool, row: &Value, here: impl FnOnce(&str) -> bool) -> Option<String> {
    let text = match tool {
        Tool::Codex => row["text"].as_str()?.to_owned(),
        Tool::Claude => {
            let shown = row["display"].as_str()?;
            // 在面板里切换模型与强度时发的命令，不是用户写的话。
            let setting = ["/model ", "/effort "];
            if setting.iter().any(|name| shown.starts_with(name)) || !here(row["project"].as_str()?)
            {
                return None;
            }
            pasted(shown, &row["pastedContents"])?
        }
        _ => {
            if row["type"] == "slash_command" || !here(row["workspace"].as_str()?) {
                return None;
            }
            row["display"].as_str()?.to_owned()
        }
    };
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.trim();
    (!text.is_empty() && text.len() <= LONGEST).then(|| text.to_owned())
}

/// 旧的在前。读不到时为空。
pub(super) fn read(tool: Tool, root: &Path, cwd: &Path) -> Vec<String> {
    let found = files(tool, root)
        .into_iter()
        .find_map(|path| Some((tail(&path).ok()?, path)));
    let Some((bytes, path)) = found else {
        return Vec::new();
    };
    let mut places: HashMap<String, bool> = HashMap::new();
    let mut list: Vec<String> = Vec::new();
    // 从中间开始读时，第一行可能不完整，解析不出就跳过。
    for line in bytes.rsplit(|b| *b == b'\n') {
        let Ok(row) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let text = said(tool, &row, |dir| {
            *places
                .entry(dir.to_owned())
                .or_insert_with(|| same_cwd(dir, &path, cwd))
        });
        if let Some(text) = text
            && list.last() != Some(&text)
        {
            list.push(text);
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
        let tool = tab.tool;
        let place = self.prefs.project(tab.project).map(|p| p.path.clone());
        let Some((root, cwd)) = self.agent_root(id, tool).zip(place) else {
            return;
        };
        let work = cx.background_spawn(async move { read(tool, &root, &cwd) });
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
            read(Tool::Codex, &sessions, &here),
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
                    "[Pasted text #1 +9 lines]",
                    &here,
                    json!({"1": {"id": 1, "type": "text", "contentHash": "x"}}),
                ),
            ],
        )?;
        assert_eq!(
            read(Tool::Claude, &projects, &here),
            ["本项目", "/compact", "看 甲\n乙 吧"]
        );

        let root = home.join("gemini");
        write(
            &root.join("antigravity-cli/history.jsonl"),
            &[
                json!({"display": "别处", "workspace": other, "timestamp": 1}),
                json!({"display": "这里", "workspace": here, "timestamp": 2}),
                json!({"display": "/clear", "type": "slash_command", "workspace": here, "timestamp": 3}),
            ],
        )?;
        assert_eq!(read(Tool::Agy, &root, &here), ["这里"]);
        assert!(read(Tool::Codex, &home.join("none/sessions"), &here).is_empty());
        Ok(())
    }
}
