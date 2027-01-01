//! 每个来源文件一个可替换的汇总，不保存文件名、会话正文或逐条事件。
use super::{
    Day, Report, Tool, reader,
    stream::{Progress, Stream},
};
use crate::{files::text_buffer::identity, local_fs::local_drive_metadata, sqlite::Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    time::SystemTime,
};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    id: (u64, u64),
    size: u64,
    modified: SystemTime,
}

impl Stamp {
    fn read(file: &File) -> io::Result<Self> {
        let meta = file.metadata()?;
        Ok(Self {
            id: identity(file)?.0,
            size: meta.len(),
            modified: meta.modified()?,
        })
    }
}

// 同一文件追加前核对头部及旧末尾，避免截断/替换后从无效的中间位置续读。
fn boundary(file: &mut File, size: u64) -> io::Result<[u8; 32]> {
    let mut hash = Sha256::new();
    let mut buf = [0u8; 4096];
    for offset in [0, size.saturating_sub(4096)] {
        file.seek(SeekFrom::Start(offset))?;
        let bytes = &mut buf[..(size - offset).min(4096) as usize];
        file.read_exact(bytes)?;
        hash.update(bytes);
    }
    Ok(hash.finalize().into())
}

#[derive(Clone, Serialize, Deserialize)]
struct Fingerprint {
    stamp: Stamp,
    digest: [u8; 32],
}

impl Fingerprint {
    fn capture(file: &mut File, stamp: Stamp) -> io::Result<Self> {
        Ok(Self {
            stamp,
            digest: boundary(file, stamp.size)?,
        })
    }

    fn matches(&self, file: &mut File, new: Stamp) -> io::Result<bool> {
        Ok(self.stamp.id == new.id
            && (self.stamp == new
                || (self.stamp.size < new.size && self.stamp.modified <= new.modified))
            && self.digest == boundary(file, self.stamp.size)?)
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    fingerprint: Fingerprint,
    day: (i64, i64),
    progress: Progress,
    complete: bool,
}

pub(super) struct Cache(Connection);
impl Cache {
    pub(super) fn workspace(writable: bool) -> Option<Self> {
        let root = writable.then(crate::model::data_dir)?.ok()?;
        Self::open(&root).ok()
    }

    pub(super) fn open(root: &Path) -> io::Result<Self> {
        if !local_drive_metadata(root).is_some_and(|m| m.is_dir()) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let dir = root.join("history-cache");
        if !dir.try_exists()? {
            fs::create_dir(&dir)?;
        }
        let db = Connection::open_usage_cache(&dir)?;
        db.query(
            c"CREATE TABLE IF NOT EXISTS rollups (
            key TEXT PRIMARY KEY, data TEXT NOT NULL, updated INTEGER NOT NULL
        )",
            None,
            &|| true,
            |_| Ok(true),
        )?;
        // 清理长期不再访问的旧快照，数据库本身也有页数上限。
        db.query(
            c"DELETE FROM rollups WHERE updated < CAST(strftime('%s','now') AS INTEGER) - 7776000",
            None,
            &|| true,
            |_| Ok(true),
        )?;
        Ok(Self(db))
    }

    fn get(&self, key: &str) -> Option<Saved> {
        let mut saved = None;
        self.0
            .query(
                c"SELECT data FROM rollups WHERE key=?1",
                Some(key),
                &|| true,
                |row| {
                    saved = serde_json::from_str::<Saved>(&row.text(0))
                        .ok()
                        .filter(|s| s.progress.valid());
                    Ok(false)
                },
            )
            .ok()?;
        saved
    }

    fn put(&self, key: &str, saved: &Saved) {
        if let Ok(json) = serde_json::to_string(saved)
            && json.len() <= 512 * 1024
        {
            let _ = self.0.run(
                c"INSERT OR REPLACE INTO rollups (key,data,updated)
                    VALUES (?1,?2,strftime('%s','now'))",
                &[key, &json],
                &|| true,
                |_| Ok(true),
            );
        }
    }
}

fn key(tool: Tool, path: &Path) -> String {
    let mut hash = Sha256::new();
    hash.update(tool.command());
    hash.update([0]);
    hash.update(path.as_os_str().as_encoded_bytes());
    format!("{:x}", hash.finalize())
}

fn consume(
    file: &mut File,
    stamp: Stamp,
    stream: &mut Stream,
    tool: Tool,
    current: &impl Fn() -> bool,
    parent: Option<&str>,
    day: Option<&Day>,
) -> io::Result<()> {
    file.seek(SeekFrom::Start(stream.offset))?;
    let mut data = file.take(stamp.size - stream.offset);
    stream.consume(tool, &mut data, current, parent, day)?;
    if data.limit() != 0 || !current() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

pub(super) fn read(
    tool: Tool,
    source: &reader::Candidate,
    file: &mut File,
    cache: Option<&Cache>,
    day: &Day,
    today_only: bool,
    current: &impl Fn() -> bool,
) -> io::Result<Report> {
    let stamp = Stamp {
        id: identity(file)?.0,
        size: source.size,
        modified: source.modified,
    };
    if stamp.size > file.metadata()?.len() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let id = key(tool, &source.path);
    let window = (day.start.as_second(), day.end.as_second());
    let mut stream = Stream::default();
    let mut hit = false;
    if let Some(old) = cache.and_then(|c| c.get(&id))
        && old.fingerprint.matches(file, stamp)?
    {
        let previous = old.fingerprint.stamp;
        if previous == stamp && (!today_only || old.day == window) {
            stream.progress = old.progress;
            hit = true;
        } else if tool == Tool::Codex
            && previous.size < stamp.size
            && old.complete
            && (old.day == window || previous.modified < SystemTime::from(day.start))
        {
            stream.progress = old.progress;
            if old.day != window {
                stream.progress.today.clear();
                stream.progress.undated = false;
            }
            stream.offset = previous.size;
        }
    }
    let fingerprint = Fingerprint::capture(file, stamp)?;
    if !hit {
        consume(file, stamp, &mut stream, tool, current, None, Some(day))?;
    }
    // 不对新增长度作整文件重试；只承认已验证的旧前缀，新增数据留给下轮。
    let mut check = reader::open_regular(&source.path)?;
    let after = Stamp::read(&check)?;
    if !current() || !fingerprint.matches(&mut check, after)? || (!today_only && after != stamp) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let saved = Saved {
        fingerprint,
        progress: stream.progress,
        day: window,
        complete: stream.offset == stamp.size,
    };
    if !hit && let Some(db) = cache {
        db.put(&id, &saved);
    }
    let state = saved.progress;
    Ok(Report {
        rows: if today_only { state.today } else { state.all },
        partial: state.partial || (today_only && state.undated),
        ..Default::default()
    })
}

// 当前主会话还带有工具活动、文件名等，仅在所属面板内存中保留，不写 SQLite。
pub(crate) struct LinkedSample {
    fingerprint: Option<Fingerprint>,
    extra_stamp: Option<(u64, SystemTime, u64, Option<SystemTime>)>,
    remote_stamp: Option<(u64, u64)>,
    stream: Stream,
}
impl LinkedSample {
    pub(crate) fn report(&self) -> &Report {
        &self.stream.detail
    }
}

pub(crate) fn linked_sample(
    tool: Tool,
    parent: &str,
    file: &mut File,
    previous: Option<&LinkedSample>,
    current: &impl Fn() -> bool,
) -> io::Result<Option<LinkedSample>> {
    follow(
        tool,
        Some(parent),
        file,
        previous,
        Stream::default(),
        current,
    )
}

/// 已核对归属的子代理记录。`main` 用来排除分叉时抄入的主会话回复。
pub(crate) fn agent_sample(
    tool: Tool,
    file: &mut File,
    previous: Option<&LinkedSample>,
    main: &LinkedSample,
    current: &impl Fn() -> bool,
) -> io::Result<Option<LinkedSample>> {
    let mut fresh = Stream::default();
    fresh.agent = true;
    fresh.replies.clone_from(&main.stream.replies);
    let mut sample = follow(tool, None, file, previous, fresh, current)?;
    if let Some(sample) = &mut sample {
        sample.stream.replies = Default::default();
    }
    Ok(sample)
}

fn follow(
    tool: Tool,
    parent: Option<&str>,
    file: &mut File,
    previous: Option<&LinkedSample>,
    mut stream: Stream,
    current: &impl Fn() -> bool,
) -> io::Result<Option<LinkedSample>> {
    let stamp = Stamp::read(file)?;
    if let Some(last) = previous
        && let Some(fp) = &last.fingerprint
        && fp.matches(file, stamp)?
    {
        if fp.stamp == stamp {
            return Ok(None);
        }
        if tool == Tool::Codex {
            stream = last.stream.clone();
        }
    }
    let fingerprint = Fingerprint::capture(file, stamp)?;
    consume(file, stamp, &mut stream, tool, current, parent, None)?;
    if stream.offset == 0 || !fingerprint.matches(file, Stamp::read(file)?)? {
        return Err(io::ErrorKind::InvalidData.into());
    }
    stream.detail.rows.clone_from(&stream.progress.all);
    Ok(Some(LinkedSample {
        fingerprint: Some(fingerprint),
        extra_stamp: None,
        remote_stamp: None,
        stream,
    }))
}

pub(crate) fn linked_extra_sample(
    tool: Tool,
    parent: &str,
    path: &Path,
    file: Option<File>,
    previous: Option<&LinkedSample>,
    current: &impl Fn() -> bool,
) -> io::Result<Option<LinkedSample>> {
    let meta = match &file {
        Some(f) => f.metadata()?,
        None => crate::local_fs::local_drive_metadata(path)
            .or_else(|| crate::wsl::metadata(path))
            .filter(|m| m.is_file())
            .ok_or(io::ErrorKind::NotFound)?,
    };
    let wal_meta = if tool == Tool::OpenCode {
        let mut wal = path.as_os_str().to_os_string();
        wal.push("-wal");
        let wal_path = std::path::PathBuf::from(wal);
        crate::local_fs::local_drive_metadata(&wal_path)
            .or_else(|| crate::wsl::metadata(&wal_path))
            .filter(|m| m.is_file())
    } else {
        None
    };
    let stamp = (
        meta.len(),
        meta.modified()?,
        wal_meta.as_ref().map_or(0, |m| m.len()),
        wal_meta.and_then(|m| m.modified().ok()),
    );
    if previous.is_some_and(|last| last.extra_stamp == Some(stamp)) {
        return Ok(None);
    }
    let extra = match tool {
        Tool::Agy => {
            super::extra::parse_antigravity(file.ok_or(io::ErrorKind::InvalidInput)?, current)?
        }
        Tool::Pi | Tool::Omp => {
            super::extra::parse_pi(file.ok_or(io::ErrorKind::InvalidInput)?, current)?
        }
        Tool::Kimi => super::extra::parse_kimi(file.ok_or(io::ErrorKind::InvalidInput)?, current)?,
        Tool::Grok => {
            let summary = path.parent().map(|p| p.join("summary.json"));
            super::extra::parse_grok(
                file.ok_or(io::ErrorKind::InvalidInput)?,
                summary.as_deref(),
                current,
            )?
        }
        Tool::OpenCode => super::extra::parse_opencode_session(path, parent, current)?,
        _ => return Err(io::ErrorKind::Unsupported.into()),
    };
    let mut stream = Stream::default();
    stream.detail = extra.report;
    Ok(Some(LinkedSample {
        fingerprint: None,
        extra_stamp: Some(stamp),
        remote_stamp: None,
        stream,
    }))
}

/// Strictly in-memory live usage sampling for remote `RemoteLogBuffer`.
/// Never accesses local disk or writes SQLite cache.
pub(crate) fn linked_remote_sample(
    tool: Tool,
    buffer: &crate::remote::RemoteLogBuffer,
    previous: Option<&LinkedSample>,
    current: &impl Fn() -> bool,
) -> io::Result<Option<LinkedSample>> {
    let stamp = buffer.stamp();
    if stamp == (0, 0) || previous.is_some_and(|last| last.remote_stamp == Some(stamp)) {
        return Ok(None);
    }
    let (_, parent, bytes) = buffer.snapshot_bytes();
    if bytes.is_empty() {
        return Ok(None);
    }
    let mut stream = Stream::default();
    match tool {
        Tool::Agy => {
            let extra = super::extra::parse_antigravity(io::Cursor::new(&bytes), current)?;
            stream.detail = extra.report;
        }
        Tool::Claude | Tool::Codex => {
            let mut cursor = io::Cursor::new(&bytes);
            let parent_opt = (!parent.is_empty()).then_some(parent.as_str());
            stream.consume(tool, &mut cursor, current, parent_opt, None)?;
            stream.detail.rows.clone_from(&stream.progress.all);
        }
        _ => return Err(io::ErrorKind::Unsupported.into()),
    }
    Ok(Some(LinkedSample {
        fingerprint: None,
        extra_stamp: None,
        remote_stamp: Some(stamp),
        stream,
    }))
}

#[cfg(test)]
mod remote_tests {
    use super::*;
    use crate::remote::RemoteLogBuffer;

    #[test]
    fn remote_codex_log_fills_every_live_figure_even_without_its_head() {
        let count = |input: u64, cached: u64, output: u64| {
            serde_json::json!({
                "timestamp": "2027-01-01T01:00:03Z", "type": "event_msg",
                "payload": {"type": "token_count", "info": {
                    "total_token_usage": {"input_tokens": input, "cached_input_tokens": cached,
                        "output_tokens": output, "total_tokens": input + output},
                    "last_token_usage": {"input_tokens": 1000, "output_tokens": 50,
                        "total_tokens": 1050},
                    "model_context_window": 258400
                }}
            })
        };
        let head = serde_json::json!({"timestamp": "2027-01-01T01:00:00Z", "type": "session_meta",
            "payload": {"id": "sid-9", "cwd": "/srv/demo"}});
        let body = [
            serde_json::json!({"timestamp": "2027-01-01T01:00:01Z", "type": "turn_context",
                "payload": {"model": "gpt-5.2-codex", "effort": "high"}}),
            serde_json::json!({"timestamp": "2027-01-01T01:00:02Z", "type": "event_msg",
                "payload": {"type": "user_message", "message": "hi"}}),
            serde_json::json!({"timestamp": "2027-01-01T01:00:02Z", "type": "response_item",
                "payload": {"type": "function_call", "name": "shell", "call_id": "c1",
                    "arguments": "{}"}}),
            count(1000, 400, 50),
            count(3000, 1400, 150),
        ]
        .map(|row| format!("{row}\n"))
        .concat();
        // 日志超过上限时只有尾部，首行不再是会话头。
        for (text, truncated) in [(format!("{head}\n{body}"), false), (body, true)] {
            let mut log = RemoteLogBuffer::new(Tool::Codex);
            log.push_reset(1, 0, "sid-9".into(), truncated, text.as_bytes());
            let sample = linked_remote_sample(Tool::Codex, &log, None, &|| true)
                .unwrap()
                .unwrap();
            let report = sample.report();
            assert_eq!(report.totals(), [1600, 150, 1400, 0]);
            assert_eq!(report.active_model, "gpt-5.2-codex");
            assert!(report.context.is_some());
            assert_eq!(report.trend.len(), 2);
            assert_eq!(report.activity[0], 1);
        }
    }

    #[test]
    fn linked_remote_sample_parses_claude_codex_and_agy_in_memory() {
        // Claude
        let mut cbuf = RemoteLogBuffer::new(Tool::Claude);
        let claude_jsonl = format!(
            "{}\n{}\n",
            serde_json::json!({
                "type": "user",
                "sessionId": "sid-1",
                "timestamp": "2026-12-28T01:00:00Z",
                "message": {"role": "user", "content": "hi"}
            }),
            serde_json::json!({
                "type": "assistant",
                "sessionId": "sid-1",
                "requestId": "req-1",
                "timestamp": "2026-12-28T01:00:01Z",
                "message": {
                    "id": "msg-1",
                    "role": "assistant",
                    "model": "claude-sonnet-4-5",
                    "content": [{"type": "text", "text": "hello"}],
                    "usage": {"input_tokens": 120, "output_tokens": 30}
                }
            })
        );
        cbuf.push_reset(1, 0, "sid-1".into(), false, claude_jsonl.as_bytes());
        let sample = linked_remote_sample(Tool::Claude, &cbuf, None, &|| true)
            .unwrap()
            .unwrap();
        assert_eq!(sample.report().activity[0], 1);
        assert_eq!(sample.report().activity[1], 1);
        assert!(!sample.report().rows.is_empty());
        assert!(
            linked_remote_sample(Tool::Claude, &cbuf, Some(&sample), &|| true)
                .unwrap()
                .is_none()
        );

        // Antigravity
        let mut abuf = RemoteLogBuffer::new(Tool::Agy);
        let agy_jsonl = format!(
            "{}\n{}\n",
            serde_json::json!({"type": "USER_INPUT", "status": "DONE", "step_index": 1}),
            serde_json::json!({
                "type": "PLANNER_RESPONSE",
                "source": "MODEL",
                "status": "DONE",
                "step_index": 2,
                "model": "gemini-2.5-pro",
                "usage": {"input_tokens": 50, "output_tokens": 20}
            })
        );
        abuf.push_reset(1, 0, "agy-1".into(), false, agy_jsonl.as_bytes());
        let asample = linked_remote_sample(Tool::Agy, &abuf, None, &|| true)
            .unwrap()
            .unwrap();
        assert_eq!(asample.report().activity[0], 1);
        assert_eq!(asample.report().activity[1], 1);
        assert!(!asample.report().rows.is_empty());
    }
}
