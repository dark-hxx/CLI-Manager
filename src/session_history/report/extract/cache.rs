//! 仅缓存本机请求计数和计时。第三方来源的记录仅供预览，不能替代重新提取。
use super::{
    AnalyticsDataset, Entry, Kind, MAX_EVENTS, SourceId, Timing, Tool, UsageEvent, extract_claude,
    extract_codex, modified_ms, push_event,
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

#[derive(Deserialize, Serialize, PartialEq)]
struct Event(i64, String, [u64; 4], bool, Option<Timing>);

impl From<&UsageEvent> for Event {
    fn from(e: &UsageEvent) -> Self {
        Self(
            e.timestamp_ms,
            e.model.clone(),
            e.tokens,
            e.usage_complete,
            e.timing,
        )
    }
}

#[derive(Deserialize, Serialize, PartialEq)]
struct Record {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    adapter: Option<Kind>,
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

    pub(super) fn replay(
        &mut self,
        entry: &Entry,
        title: &str,
        project: &str,
        out: &mut Vec<UsageEvent>,
        current: &impl Fn() -> bool,
    ) -> io::Result<(bool, bool, u64)> {
        // 只比对两份快照，未命中也不得根据缓存里的路径打开文件。
        let source = &entry.file;
        let mut partial = entry.partial;
        if let Some(saved) = self.previous.remove(&entry.id).filter(|s| {
            s.adapter == entry.adapter
                && Some(s.file_id) == source.file_id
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
        Err(io::ErrorKind::NotFound.into())
    }

    pub(super) fn scan(
        &mut self,
        entry: &Entry,
        title: &str,
        project: &str,
        out: &mut Vec<UsageEvent>,
        current: &impl Fn() -> bool,
    ) -> io::Result<(bool, bool, u64)> {
        match self.replay(entry, title, project, out, current) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            result => return result,
        }
        let source = &entry.file;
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
            let events = out[start..].iter().map(Event::from).collect();
            self.next.insert(
                entry.id,
                Record {
                    adapter: None,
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

    // 有些来源使用辅助数据库或同一文件存放多个会话，等全部提取完成后再收集。
    pub(super) fn remember_adapters(&mut self, entries: &[Entry], data: &AnalyticsDataset) {
        if self.path.is_none()
            || data.events.len() >= MAX_EVENTS
            || !entries.iter().any(|e| e.adapter.is_some())
        {
            return;
        }
        let files: HashMap<_, _> = entries
            .iter()
            .filter(|e| e.adapter.is_some())
            .map(|e| (e.id, &e.file))
            .collect();
        let mut events = HashMap::<_, Vec<Event>>::new();
        for event in &data.events {
            if matches!(event.source, SourceId::Adapter(_)) {
                events.entry(event.entry_id).or_default().push(event.into());
            }
        }
        for session in &data.sessions {
            let SourceId::Adapter(kind) = session.source else {
                continue;
            };
            let Some(file) = files.get(&session.entry_id) else {
                continue;
            };
            let Some(file_id) = file.file_id else {
                continue;
            };
            let record = Record {
                adapter: Some(kind),
                file_id,
                modified: file.modified,
                size: file.size,
                partial: data.partial,
                measured: session.has_measured_usage,
                total: session.total_tokens,
                events: events.remove(&session.entry_id).unwrap_or_default(),
            };
            self.changed |= self.previous.remove(&session.entry_id).as_ref() != Some(&record);
            self.next.insert(session.entry_id, record);
        }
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
        let refresh = || {
            cache::refresh(
                Some(&catalog),
                &sources,
                None,
                || true,
                |_| {},
                |_, _, _| {},
            )
        };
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
