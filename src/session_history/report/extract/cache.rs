//! 仅复用本机原件的请求计数和计时。标题、项目名和定价始终取本次数据。
use super::{
    Entry, MAX_EVENTS, SourceId, Timing, Tool, UsageEvent, extract_claude, extract_codex,
    modified_ms, push_event,
};
use crate::session_history::cache::{read_protected, write_protected};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::{self, Seek},
    path::Path,
    time::SystemTime,
};

// 修改事件提取或计时规则时更新版本。紧凑存储，不重复写入每次请求的会话信息。
const VERSION: u8 = 1;

#[derive(Deserialize, Serialize)]
struct Event(i64, String, [u64; 4], bool, Option<Timing>);

#[derive(Deserialize, Serialize)]
struct Record {
    file_id: (u64, u64),
    modified: SystemTime,
    size: u64,
    partial: bool,
    measured: bool,
    total: u64,
    events: Vec<Event>,
}

#[derive(Deserialize, Serialize)]
struct Snapshot {
    version: u8,
    files: HashMap<u64, Record>,
}

pub(super) struct EventCache<'a> {
    path: Option<&'a Path>,
    previous: HashMap<u64, Record>,
    next: HashMap<u64, Record>,
    changed: bool,
}

impl<'a> EventCache<'a> {
    pub(super) fn open(path: Option<&'a Path>) -> Self {
        let previous = path
            .and_then(read_protected::<Snapshot>)
            .filter(|s| s.version == VERSION)
            .map(|s| s.files)
            .unwrap_or_default();
        Self {
            path,
            previous,
            next: HashMap::new(),
            changed: false,
        }
    }

    pub(super) fn scan(
        &mut self,
        entry: &Entry,
        title: &str,
        project: &str,
        out: &mut Vec<UsageEvent>,
        current: &impl Fn() -> bool,
    ) -> io::Result<(bool, bool, u64)> {
        // 只消费已由 catalog 打开并核实过身份的完整索引，命中时不再逐份打开原件。
        // WSL 没有稳定文件 ID，不复用磁盘统计。
        let source = &entry.file;
        let mut partial = entry.partial;
        if let Some(saved) = self.previous.remove(&entry.id).filter(|s| {
            Some(s.file_id) == source.file_id
                && s.modified == source.modified
                && s.size == source.size
        }) {
            partial |= saved.partial;
            for Event(timestamp_ms, model, tokens, complete, timing) in &saved.events {
                if !current() {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                push_event(
                    out,
                    UsageEvent {
                        timestamp_ms: *timestamp_ms,
                        source: SourceId::from_entry(entry),
                        entry_id: entry.id,
                        native_id: entry.native_id.clone().unwrap_or_default(),
                        session_title: title.to_owned(),
                        project_path: entry.cwd.clone(),
                        project_key: project.to_owned(),
                        model: model.clone(),
                        tokens: *tokens,
                        usage_complete: *complete,
                        timing: *timing,
                    },
                    &mut partial,
                );
            }
            let result = (partial, saved.measured, saved.total);
            self.next.insert(entry.id, saved);
            return Ok(result);
        }

        let file = entry.file.open()?;
        let start = out.len();
        let extract = if entry.tool == Tool::Codex {
            extract_codex
        } else {
            extract_claude
        };
        let (partial, measured, total) = extract(
            entry,
            &file,
            title,
            project,
            modified_ms(entry),
            out,
            current,
        );
        // 超过全局事件上限、取消、读取中断或扫描期间改变的文件均不能留下截断的缓存。
        if self.path.is_some()
            && let Some(file_id) = source.file_id
            && source.modified != SystemTime::UNIX_EPOCH
            && out.len() < MAX_EVENTS
            && current()
            && (&file).stream_position().ok() == Some(source.size)
            && source.verify(&file).is_ok()
        {
            let events = out[start..]
                .iter()
                .map(|e| {
                    Event(
                        e.timestamp_ms,
                        e.model.clone(),
                        e.tokens,
                        e.usage_complete,
                        e.timing,
                    )
                })
                .collect();
            self.next.insert(
                entry.id,
                Record {
                    file_id,
                    modified: source.modified,
                    size: source.size,
                    partial,
                    measured,
                    total,
                    events,
                },
            );
            self.changed = true;
        }
        Ok((partial, measured, total))
    }

    pub(super) fn finish(self, current: &impl Fn() -> bool) {
        if let Some(path) = self.path
            && (self.changed || !self.previous.is_empty())
            && current()
        {
            let snapshot = Snapshot {
                version: VERSION,
                files: self.next,
            };
            let _ = write_protected(path, &snapshot, current);
        }
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::*;
    use crate::session_history::{cache, reader};
    use std::fs;

    #[test]
    #[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
    fn restart_reuses_only_verified_requests() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("logs");
        fs::create_dir(&root)?;
        let mut sources = reader::Sources::default();
        sources.set(Tool::Codex, Some(root.clone()));
        let path = root.join("one.jsonl");
        let catalog = tmp.path().join("catalog.bin");
        let events = tmp.path().join("events.bin");
        let log = [
            serde_json::json!({"type":"session_meta","payload":{"cwd":root}}).to_string(),
            r#"{"timestamp":"2026-12-20T08:00:00Z","type":"response_item","payload":{"type":"message","role":"user","content":"private prompt"}}"#.into(),
            r#"{"type":"turn_context","payload":{"model":"example"}}"#.into(),
            r#"{"timestamp":"2026-12-20T08:00:04Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":150,"output_tokens":300}}}}"#.into(),
        ].join("\n");
        fs::write(&path, &log)?;
        let refresh = || cache::refresh(Some(&catalog), &sources, None, || true, |_, _, _| {});
        let scan = |name: &str| {
            super::super::scan_dataset(
                &refresh().entries,
                &[(root.clone(), name.into())],
                Some(&events),
                || true,
            )
        };
        let first = scan("old");
        let bytes = fs::read(&events)?;
        let saved: Snapshot = read_protected(&events).unwrap();
        let raw = serde_json::to_string(&saved)?;
        assert!(!raw.contains("private prompt") && !raw.contains("jsonl"));
        assert_eq!(saved.files.len(), 1);
        let warm = scan("renamed");
        assert_eq!(fs::read(&events)?, bytes);
        assert_eq!(warm.events.len(), 1);
        assert_eq!(warm.events[0].project_key, "renamed");
        assert_eq!(warm.events[0].timing, Timing::total(4000));
        assert_eq!(warm.model_totals, first.model_totals);
        assert_eq!(warm.sessions[0].total_tokens, 450);
        assert!(!warm.partial);

        // 保留路径、长度和时间戳，换掉文件身份。
        let modified = path.metadata()?.modified()?;
        fs::rename(&path, root.join("old.bak"))?;
        fs::write(&path, log.replace("150", "250"))?;
        fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(modified)?;
        let changed = refresh();
        let mut pending = EventCache::open(Some(&events));
        pending.scan(
            &changed.entries[0],
            "title",
            "project",
            &mut vec![],
            &|| true,
        )?;
        pending.finish(&|| false);
        assert_eq!(fs::read(&events)?, bytes);
        assert_eq!(scan("new").sessions[0].total_tokens, 550);
        fs::write(&events, b"bad cache")?;
        assert_eq!(scan("new").sessions[0].total_tokens, 550);
        assert!(read_protected::<Snapshot>(&events).is_some());
        fs::remove_file(path)?;
        assert!(scan("new").events.is_empty());
        Ok(())
    }

    #[test]
    #[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
    fn claude_append_rededuplicates_and_preserves_partial_status() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut sources = reader::Sources::default();
        sources.set(Tool::Claude, Some(tmp.path().to_owned()));
        let path = tmp.path().join("claude.jsonl");
        let events = tmp.path().join("events.bin");
        let row = r#"{"type":"assistant","requestId":"r","message":{"id":"m","role":"assistant","content":"reply","model":"example","usage":{"input_tokens":100,"output_tokens":25}}}"#;
        fs::write(&path, row)?;
        let run = || {
            let index = reader::scan(&sources, None, || true);
            super::super::scan_dataset(&index.entries, &[], Some(&events), || true)
        };
        assert_eq!(run().sessions[0].total_tokens, 125);
        fs::write(&path, format!("{row}\n{}", row.replace("25", "75")))?;
        for _ in 0..2 {
            let dataset = run();
            assert_eq!(dataset.sessions[0].total_tokens, 175);
            assert_eq!(dataset.events.len(), 1);
            assert!(dataset.partial && !dataset.events[0].usage_complete);
        }
        Ok(())
    }
}
