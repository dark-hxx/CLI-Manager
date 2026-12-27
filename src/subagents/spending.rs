//! 子代理各自的记录累计成一份用量，只用于会话费用。归属只认会话 ID 和父链，不猜目录。
use super::{
    Source,
    discovery::{self, MAX_GENERATIONS},
};
use crate::{
    model::Tool,
    session_history::{LinkedSample, add_usage, agent_sample},
};
use std::{
    collections::{BTreeMap, HashMap},
    io::{self, ErrorKind},
    path::PathBuf,
    time::{Duration, Instant},
};

// 并行子代理的记录可能很大，不必跟主会话同频重读。
const INTERVAL: Duration = Duration::from_secs(12);

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(crate) struct AgentUsage {
    pub(crate) rows: BTreeMap<String, [u64; 4]>,
    pub(crate) count: usize,
    pub(crate) partial: bool,
}

struct Record {
    id: String,
    parent: String,
    sample: Option<LinkedSample>,
    failed: bool,
}

#[derive(Default)]
pub(super) struct Ledger {
    checked: Option<Instant>,
    // `None` 是已确认与子代理无关的文件，不再重读文件头。
    files: HashMap<PathBuf, Option<Record>>,
}

impl Ledger {
    /// 未到间隔时返回 `None`。已计入的记录即使随后被清理，花费仍然保留。
    pub(super) fn refresh(
        &mut self,
        source: &Source,
        main: &LinkedSample,
        current: &impl Fn() -> bool,
    ) -> io::Result<Option<AgentUsage>> {
        if self.checked.is_some_and(|last| last.elapsed() < INTERVAL) {
            return Ok(None);
        }
        let usage = self.scan(source, main, current);
        self.checked = Some(Instant::now());
        usage.map(Some)
    }

    fn scan(
        &mut self,
        source: &Source,
        main: &LinkedSample,
        current: &impl Fn() -> bool,
    ) -> io::Result<AgentUsage> {
        let (paths, mut partial) = match discovery::usage_files(source, current) {
            Ok(found) => found,
            Err(error) if error.kind() == ErrorKind::Interrupted => return Err(error),
            Err(_) => (Vec::new(), true),
        };
        for path in paths {
            if !current() {
                return Err(ErrorKind::Interrupted.into());
            }
            if path == source.file || self.files.contains_key(&path) {
                continue;
            }
            let record = match discovery::usage_identity(source, &path) {
                Ok(found) => found.map(|(id, parent)| Record {
                    id,
                    parent,
                    sample: None,
                    failed: false,
                }),
                // 首行还没写完，下次再看。
                Err(error) if error.kind() == ErrorKind::UnexpectedEof => continue,
                // Codex 目录里混有其他会话，无法识别的文件不算本会话缺失。
                Err(error) if error.kind() == ErrorKind::InvalidData => {
                    partial |= source.tool == Tool::Claude;
                    if source.tool == Tool::Claude {
                        continue;
                    }
                    None
                }
                Err(_) => {
                    partial = true;
                    continue;
                }
            };
            self.files.insert(path, record);
        }
        let owned = self.owned(&source.parent);
        let mut usage = AgentUsage::default();
        for path in owned {
            let Some(Some(record)) = self.files.get_mut(&path) else {
                continue;
            };
            let result = discovery::open_record(source, &path).and_then(|mut file| {
                agent_sample(
                    source.tool,
                    &mut file,
                    record.sample.as_ref(),
                    main,
                    current,
                )
            });
            if !current() {
                return Err(ErrorKind::Interrupted.into());
            }
            match result {
                Ok(None) => record.failed = false,
                Ok(Some(sample)) => {
                    record.sample = Some(sample);
                    record.failed = false;
                }
                Err(_) => record.failed = path.exists() || record.sample.is_none(),
            }
            partial |= record.failed;
            let Some(sample) = &record.sample else {
                continue;
            };
            let report = sample.report();
            partial |= report.partial;
            usage.count += usize::from(!report.rows.is_empty());
            for (model, &tokens) in &report.rows {
                partial |= !add_usage(usage.rows.entry(model.clone()).or_default(), tokens);
            }
        }
        usage.partial = partial;
        Ok(usage)
    }

    // 沿父链能回到主会话的记录，含子代理再启动的子代理。
    fn owned(&self, root: &str) -> Vec<PathBuf> {
        let parents: HashMap<&str, &str> = self
            .files
            .values()
            .flatten()
            .map(|record| (record.id.as_str(), record.parent.as_str()))
            .collect();
        self.files
            .iter()
            .filter(|(_, record)| {
                let Some(record) = record else { return false };
                let mut parent = record.parent.as_str();
                for _ in 0..MAX_GENERATIONS {
                    if parent == root {
                        return true;
                    }
                    let Some(next) = parents.get(parent) else {
                        return false;
                    };
                    parent = next;
                }
                false
            })
            .map(|(path, _)| path.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_history::linked_sample;
    use serde_json::{Value, json};
    use std::{fs, io::Write, path::Path};

    const ID: &str = "018f0012-aaaa-4000-8181-0123456789ab";

    fn write(path: &Path, rows: &[Value]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let body: String = rows.iter().map(|row| format!("{row}\n")).collect();
        fs::write(path, body).unwrap();
    }

    fn setup(tool: Tool, root: &Path, file: PathBuf) -> (Source, LinkedSample) {
        let source = Source {
            tool,
            root: root.into(),
            cwd: root.into(),
            parent: ID.into(),
            file,
        };
        let mut main = discovery::linked_parent(&source).unwrap();
        let sample = linked_sample(tool, ID, &mut main, None, &|| true)
            .unwrap()
            .unwrap();
        (source, sample)
    }

    #[test]
    fn claude_agents_are_added_without_recounting_the_parent() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let reply = |side: bool, session: &str, id: &str, tokens: u64| {
            json!({"type":"assistant","cwd":root,"sessionId":session,"isSidechain":side,
                "message":{"id":id,"role":"assistant","model":"demo",
                    "usage":{"input_tokens":tokens,"output_tokens":1}}})
        };
        let file = root.join(format!("{ID}.jsonl"));
        write(&file, &[reply(false, ID, "main", 1000)]);
        let (source, main) = setup(Tool::Claude, root, file);
        let mut ledger = Ledger::default();
        let ok = || true;
        assert_eq!(ledger.scan(&source, &main, &ok)?, AgentUsage::default());

        let agents = root.join(ID).join("subagents");
        let first = agents.join("agent-a1.jsonl");
        // 分叉时抄入的主会话回复不重复计；同一回复多次上报只取最后一次。
        write(
            &first,
            &[
                reply(true, ID, "main", 1000),
                reply(true, ID, "one", 5),
                reply(true, ID, "one", 10),
            ],
        );
        // 独立 worktree 的工作目录不同，仍属于本会话。
        let mut elsewhere = reply(true, ID, "two", 100);
        elsewhere["cwd"] = json!("C:/elsewhere");
        write(&agents.join("workflows/wf_1/agent-a2.jsonl"), &[elsewhere]);
        let usage = ledger.scan(&source, &main, &ok)?;
        assert_eq!(usage.rows["demo"], [110, 2, 0, 0]);
        assert_eq!((usage.count, usage.partial), (2, false));

        // 未写完的行留给下次。
        let mut out = fs::File::options().append(true).open(&first)?;
        write!(out, "{}", reply(true, ID, "three", 7))?;
        assert_eq!(ledger.scan(&source, &main, &ok)?, usage);
        writeln!(out)?;
        let grown = ledger.scan(&source, &main, &ok)?;
        assert_eq!(grown.rows["demo"], [117, 3, 0, 0]);
        drop(out);
        fs::remove_file(&first)?;
        assert_eq!(ledger.scan(&source, &main, &ok)?, grown);

        // 归属对不上的记录不计入，但要标明统计不完整。
        write(
            &agents.join("agent-a3.jsonl"),
            &[reply(true, "other", "four", 9)],
        );
        let other = ledger.scan(&source, &main, &ok)?;
        assert_eq!((other.rows, other.partial), (grown.rows, true));
        assert!(ledger.scan(&source, &main, &|| false).is_err());
        Ok(())
    }

    #[test]
    fn codex_agents_follow_the_parent_chain_and_drop_inherited_totals() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let day = root.join("2026/12/28");
        let meta = |id: &str, parent: Option<&str>| json!({"type":"session_meta","payload":{"id":id,"cwd":root,"parent_thread_id":parent}});
        let model = json!({"type":"turn_context","payload":{"model":"demo"}});
        let count = |total: u64, last: u64| {
            json!({"type":"event_msg","payload":{"type":"token_count","info":{
                "total_token_usage":{"input_tokens":total,"cached_input_tokens":0,"output_tokens":0},
                "last_token_usage":{"input_tokens":last,"cached_input_tokens":0,"output_tokens":0}
            }}})
        };
        let path =
            |hour: u8, id: &str| day.join(format!("rollout-2026-12-28T{hour:02}-00-00-{id}.jsonl"));
        let main_file = path(8, ID);
        write(
            &main_file,
            &[meta(ID, None), model.clone(), count(1000, 1000)],
        );
        let (source, main) = setup(Tool::Codex, root, main_file);
        let child = path(9, "child");
        write(
            &child,
            &[meta("child", Some(ID)), model.clone(), count(10, 10)],
        );
        // 首个累计值含继承的 1000，只计自己的 20。
        write(
            &path(10, "grandchild"),
            &[
                meta("grandchild", Some("child")),
                model.clone(),
                count(1020, 20),
            ],
        );
        write(
            &path(10, "stranger"),
            &[
                meta("stranger", Some("unknown")),
                model.clone(),
                count(500, 500),
            ],
        );
        write(
            &path(11, "another"),
            &[meta("another", None), model.clone(), count(700, 700)],
        );
        let mut ledger = Ledger::default();
        let ok = || true;
        let usage = ledger.scan(&source, &main, &ok)?;
        assert_eq!(usage.rows["demo"], [30, 0, 0, 0]);
        assert_eq!((usage.count, usage.partial), (2, false));

        let mut out = fs::File::options().append(true).open(&child)?;
        writeln!(out, "{}", count(15, 5))?;
        assert_eq!(
            ledger.scan(&source, &main, &ok)?.rows["demo"],
            [35, 0, 0, 0]
        );

        // 抄入主会话历史的分叉记录无法拆分，不计入并标为部分统计。
        write(
            &path(12, "forked"),
            &[
                meta("forked", Some(ID)),
                meta(ID, None),
                model,
                count(1000, 1000),
            ],
        );
        let forked = ledger.scan(&source, &main, &ok)?;
        assert_eq!((forked.rows["demo"], forked.partial), ([35, 0, 0, 0], true));
        Ok(())
    }

    // 对照脚本统计真实记录：CLIM_USAGE_SESSION=<主会话 .jsonl 绝对路径>
    #[test]
    #[ignore]
    fn live_agent_usage() {
        let file = PathBuf::from(std::env::var("CLIM_USAGE_SESSION").unwrap());
        let source = Source {
            tool: Tool::Claude,
            root: file.parent().unwrap().into(),
            cwd: PathBuf::new(),
            parent: file.file_stem().unwrap().to_str().unwrap().into(),
            file: file.clone(),
        };
        let mut open = fs::File::open(&file).unwrap();
        let main = linked_sample(Tool::Claude, &source.parent, &mut open, None, &|| true)
            .unwrap()
            .unwrap();
        let start = Instant::now();
        let usage = Ledger::default().scan(&source, &main, &|| true).unwrap();
        println!(
            "main {:?}\nagents {usage:?} {:?}",
            main.report().rows,
            start.elapsed()
        );
    }
}
