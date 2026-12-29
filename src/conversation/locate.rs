//! 没有 Hook 时，自己找出终端对应的原生记录。
//! 只认对得上的证据：Claude Code 登记的进程属于本终端，或记录里的提问正是本终端上出现过的那一句。
//! Antigravity CLI 把提问另记在一处，按同样的规则比对。
//! 目录和时间只用来缩小范围，从不单凭它们认定。只在后台线程使用。
use super::{feed::Feed, process};
use crate::{
    cli::{self, Evidence, log::Body, picture::unnumbered},
    model::Tool,
    subagents::{Source, antigravity_prompts, locate_named, written_since},
};
use std::{fs, path::PathBuf, time::Duration};

/// 记录时间与本机时钟的误差。
const SLACK: i64 = 2_000;
/// 两个终端在同一目录先后发出同一句话时，要差这么多才分得清。
const APART: i64 = 1_000;
const NEAR: i64 = 15_000;
const CANDIDATES: usize = 12;

pub(super) struct Clue {
    pub(super) tool: Tool,
    pub(super) root: PathBuf,
    pub(super) cwd: PathBuf,
    /// 终端启动的毫秒时间，更早的提问不算证据。
    pub(super) since: i64,
    pub(super) process: Option<u32>,
    /// 终端上出现过的提问，新的在前。
    pub(super) prompts: Vec<String>,
    /// 最近一次从对话视图发出的内容与时刻。
    pub(super) asked: Option<(String, i64)>,
    /// 其他终端已经对应上的会话。
    pub(super) taken: Vec<String>,
    pub(super) current: Option<String>,
    /// 已经离开的会话。有的话 `since` 是离开的时刻，两边出自同一时钟，不留误差。
    pub(super) left: Vec<String>,
}

impl Clue {
    fn floor(&self) -> i64 {
        self.since - if self.left.is_empty() { SLACK } else { 0 }
    }
}

pub(super) fn find(clue: &Clue, running: impl Fn() -> bool) -> Option<Source> {
    let evidence = cli::adapter(clue.tool)?.evidence();
    // 登记要等新会话建好才更新，在那之前还写着原来的编号。
    if evidence == Evidence::Registry
        && let Some(source) = registered(clue).filter(|source| !clue.left.contains(&source.parent))
    {
        return Some(source);
    }
    if clue.prompts.is_empty() && clue.asked.is_none() {
        return None;
    }
    if evidence == Evidence::History {
        return sent(clue);
    }
    let since = u64::try_from(clue.floor()).unwrap_or_default();
    let since = std::time::UNIX_EPOCH + Duration::from_millis(since);
    let files = written_since(clue.tool, &clue.root, &clue.cwd, since, &running).ok()?;
    let mut logs: Vec<(Source, Vec<(String, i64)>)> = files
        .into_iter()
        .filter(|source| !clue.taken.contains(&source.parent))
        .take(CANDIDATES)
        .filter_map(|source| {
            let prompts = prompts(&source, clue.floor(), &running)?;
            Some((source, prompts))
        })
        .collect();
    let ids: Vec<_> = logs
        .iter()
        .map(|(source, prompts)| (source.parent.as_str(), prompts.as_slice()))
        .collect();
    let index = pick(clue, &ids)?;
    Some(logs.swap_remove(index).0)
}

fn sent(clue: &Clue) -> Option<Source> {
    let mut known = antigravity_prompts(&clue.root, &clue.cwd, clue.floor()).ok()?;
    known.retain(|(id, _)| !clue.taken.contains(id));
    let logs: Vec<_> = known
        .iter()
        .map(|(id, prompts)| (id.as_str(), prompts.as_slice()))
        .collect();
    let (id, _) = logs[pick(clue, &logs)?];
    locate_named(clue.tool, &clue.root, &clue.cwd, id)
}

/// 每份记录给出会话编号与本终端启动后的提问，返回对得上的那一份。
fn pick(clue: &Clue, logs: &[(&str, &[(String, i64)])]) -> Option<usize> {
    if let Some((text, at)) = &clue.asked {
        // 同一句话可能同时出现在几份记录里，发出的时刻最接近的才是。
        let mut near: Vec<_> = logs
            .iter()
            .enumerate()
            .filter_map(|(index, (_, prompts))| {
                prompts
                    .iter()
                    .filter(|(logged, _)| same(text, logged))
                    .map(|(_, time)| (time - at).abs())
                    .min()
                    .filter(|gap| *gap <= NEAR)
                    .map(|gap| (gap, index))
            })
            .collect();
        near.sort_unstable();
        match near[..] {
            [(_, index)] => return Some(index),
            [(first, index), (second, _), ..] if second - first >= APART => return Some(index),
            _ => {}
        }
    }
    for text in &clue.prompts {
        let hits: Vec<_> = logs
            .iter()
            .enumerate()
            .filter(|(_, (_, prompts))| prompts.iter().any(|(logged, _)| same(text, logged)))
            .map(|(index, (id, _))| (index, *id))
            .collect();
        match hits[..] {
            [] => {}
            [(index, _)] => return Some(index),
            // 分不清就维持原样，等下一句不同的话。
            _ => {
                return hits
                    .iter()
                    .find(|(_, id)| clue.current.as_deref() == Some(*id))
                    .map(|(index, _)| *index);
            }
        }
    }
    None
}

/// 屏幕上的一行与记录里的提问是否同一句。屏幕按宽度折行，够长时只比开头。
fn same(shown: &str, logged: &str) -> bool {
    let squash = |s: &str| -> String {
        let s = unnumbered(s);
        let line = s.lines().find(|line| !line.trim().is_empty());
        line.unwrap_or_default()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect()
    };
    let (shown, logged) = (squash(shown), squash(logged));
    !shown.is_empty()
        && (shown == logged || (shown.chars().count() >= 16 && logged.starts_with(&shown)))
}

fn prompts(source: &Source, since: i64, running: &impl Fn() -> bool) -> Option<Vec<(String, i64)>> {
    let mut feed = Feed::new(source.clone());
    let mut snapshot = feed.poll(running).ok()??;
    while snapshot.more {
        snapshot = feed.poll(running).ok()??;
    }
    Some(
        snapshot
            .items
            .iter()
            .filter_map(|item| match &item.body {
                Body::Prompt { text, .. } => Some((text.clone(), item.at?)),
                _ => None,
            })
            .filter(|(_, at)| *at >= since)
            .collect(),
    )
}

/// Claude Code 为每个进程登记当前会话，`/clear` 之后也会更新。
fn registered(clue: &Clue) -> Option<Source> {
    let root = clue.process?;
    let entries = fs::read_dir(clue.root.parent()?.join("sessions")).ok()?;
    let known: Vec<(u32, String)> = entries
        .take(512)
        .flatten()
        .filter(|entry| {
            entry.path().extension().is_some_and(|ext| ext == "json")
                && entry
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.len() < 64 * 1024)
        })
        .filter_map(|entry| {
            let row: serde_json::Value =
                serde_json::from_slice(&fs::read(entry.path()).ok()?).ok()?;
            let pid = u32::try_from(row["pid"].as_u64()?).ok()?;
            Some((pid, row["sessionId"].as_str()?.to_owned()))
        })
        .collect();
    if known.is_empty() {
        return None;
    }
    let pids: Vec<_> = known.iter().map(|(pid, _)| *pid).collect();
    let owner = process::owned(root, &pids)?;
    let (_, parent) = known.into_iter().find(|(pid, _)| *pid == owner)?;
    // 目录与会话编号仍按记录本身核对；首次提问之前还没有文件。
    locate_named(clue.tool, &clue.root, &clue.cwd, &parent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, io, path::Path};

    const NOW: i64 = 1_800_000_000_000;

    fn clue(prompts: &[&str]) -> Clue {
        Clue {
            tool: Tool::Codex,
            root: PathBuf::new(),
            cwd: PathBuf::new(),
            since: NOW,
            process: None,
            prompts: prompts.iter().map(|s| s.to_string()).collect(),
            asked: None,
            taken: Vec::new(),
            current: None,
            left: Vec::new(),
        }
    }

    fn said(rows: &[(&str, i64)]) -> Vec<(String, i64)> {
        rows.iter().map(|(s, at)| (s.to_string(), *at)).collect()
    }

    #[test]
    fn only_a_prompt_seen_on_this_terminal_counts() {
        let a = said(&[("修一下端口", NOW + 10)]);
        let b = said(&[("你好", NOW + 20)]);
        let logs = [("a", a.as_slice()), ("b", b.as_slice())];
        assert_eq!(pick(&clue(&["你好"]), &logs), Some(1));
        // 斜杠命令不写进记录，跳过它看上一句。
        assert_eq!(pick(&clue(&["/status", "修一下端口"]), &logs), Some(0));
        assert_eq!(pick(&clue(&["别的话"]), &logs), None);
        assert_eq!(pick(&clue(&["别的话"]), &logs[..1]), None);
    }

    #[test]
    fn the_same_words_in_two_logs_need_the_send_time() {
        let a = said(&[("你好", NOW + 1_000)]);
        let b = said(&[("你好", NOW + 9_000)]);
        let logs = [("a", a.as_slice()), ("b", b.as_slice())];
        let mut clue = clue(&["你好"]);
        assert_eq!(pick(&clue, &logs), None);
        clue.current = Some("a".into());
        assert_eq!(pick(&clue, &logs), Some(0));
        clue.asked = Some(("你好".into(), NOW + 8_700));
        assert_eq!(pick(&clue, &logs), Some(1));
        clue.current = None;
        clue.asked = Some(("你好".into(), NOW + 5_000));
        assert_eq!(pick(&clue, &logs), None);
    }

    #[test]
    fn wrapped_lines_match_by_their_start_and_short_ones_exactly() {
        let long = "把端口改成可以配置的，默认 8080，顺便补一个测试并更新文档";
        assert!(same("把端口改成可以配置的，默认 8080，顺便补一", long));
        assert!(same("你 好", "你好\n第二行"));
        assert!(!same("你好", "你好啊"));
        assert!(!same("", "你好"));
    }

    fn codex(root: &Path, cwd: &Path, id: &str, text: &str) -> io::Result<()> {
        let dir = root.join("2027/01/15");
        fs::create_dir_all(&dir)?;
        let at = jiff::Timestamp::from_millisecond(NOW + 500).unwrap();
        let rows = [
            json!({"type":"session_meta","payload":{"id":id,"cwd":cwd}}),
            json!({"type":"response_item","timestamp":at.to_string(),"payload":{"type":"message",
                "role":"user","content":[{"type":"input_text","text":text}]}}),
        ];
        let body: String = rows.iter().map(|row| format!("{row}\n")).collect();
        fs::write(
            dir.join(format!("rollout-2027-01-15T08-00-00-{id}.jsonl")),
            body,
        )
    }

    #[test]
    fn a_codex_log_is_found_by_directory_then_words() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let (root, cwd, other) = (
            dir.path().join("sessions"),
            dir.path().join("demo"),
            dir.path().join("other"),
        );
        fs::create_dir_all(&cwd)?;
        fs::create_dir_all(&other)?;
        let id = |n: u32| format!("12345678-1234-1234-1234-12345678900{n}");
        codex(&root, &other, &id(1), "你好")?;
        codex(&root, &cwd, &id(2), "先看目录")?;
        codex(&root, &cwd, &id(3), "你好")?;
        let mut clue = Clue {
            root: root.clone(),
            cwd,
            ..clue(&["你好"])
        };
        // 文件刚写下，本机时钟早于记录里的时间。
        clue.since = 0;
        assert_eq!(find(&clue, || true).unwrap().parent, id(3));
        // 从这里 `/new` 之后，之前的提问不再算数；同一会话里又写了新的才算没换成。
        let file = root.join(format!(
            "2027/01/15/rollout-2027-01-15T08-00-00-{}.jsonl",
            id(3)
        ));
        let later = std::time::UNIX_EPOCH + Duration::from_millis(NOW as u64 + 10_000);
        fs::File::options()
            .write(true)
            .open(file)?
            .set_modified(later)?;
        clue.left = vec![id(3)];
        clue.since = NOW + 501;
        assert!(find(&clue, || true).is_none());
        clue.since = NOW + 500;
        assert_eq!(find(&clue, || true).unwrap().parent, id(3));
        clue.taken.push(id(3));
        assert!(find(&clue, || true).is_none());
        Ok(())
    }

    #[test]
    fn antigravity_is_found_by_what_was_sent_from_here() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let (root, cwd) = (dir.path().join("home"), dir.path().join("demo"));
        fs::create_dir_all(&cwd)?;
        let id = |n: u32| format!("12345678-1234-1234-1234-12345678900{n}");
        for n in 1..=3 {
            let logs = root
                .join("antigravity-cli/brain")
                .join(id(n))
                .join(".system_generated/logs");
            fs::create_dir_all(&logs)?;
            fs::write(logs.join("transcript.jsonl"), "{}\n")?;
        }
        let said = |text: &str, at: i64, dir: &Path, id: Option<String>| {
            let mut row = json!({"display":text,"timestamp":at,"workspace":dir});
            if let Some(id) = id {
                row["conversationId"] = json!(id);
            }
            format!("{row}\n")
        };
        let body = [
            "半行\n".to_owned(),
            said("你好", NOW - 60_000, &cwd, Some(id(1))),
            said("你好", NOW + 10, dir.path(), Some(id(2))),
            // 新会话的第一句先写一次不带编号的。
            said("你好", NOW + 20, &cwd, None),
            said("你好", NOW + 20, &cwd, Some(id(3))),
        ]
        .concat();
        fs::write(root.join("antigravity-cli/history.jsonl"), body)?;
        let mut clue = Clue {
            tool: Tool::Agy,
            root,
            cwd,
            ..clue(&["你好"])
        };
        assert_eq!(find(&clue, || true).unwrap().parent, id(3));
        clue.prompts = vec!["别的话".into()];
        assert!(find(&clue, || true).is_none());
        clue.asked = Some(("你好".into(), NOW + 15));
        assert_eq!(find(&clue, || true).unwrap().parent, id(3));
        // 从这里 `/clear` 之后，之前的提问不再算数；同一会话里又写了新的才算没换成。
        clue.left = vec![id(3)];
        clue.prompts = vec!["你好".into()];
        clue.asked = None;
        clue.since = NOW + 21;
        assert!(find(&clue, || true).is_none());
        clue.since = NOW + 20;
        assert_eq!(find(&clue, || true).unwrap().parent, id(3));
        clue.taken.push(id(3));
        assert!(find(&clue, || true).is_none());
        Ok(())
    }
}
