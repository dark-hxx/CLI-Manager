//! 增量续读已核对归属的主会话记录。只在后台线程使用，每次只处理新写完的整行。
use super::timeline::{self, Round, Row};
use crate::{
    cli::log::{Body, Item, Log, Progress, Speed, Task, Told, Usage},
    subagents::Source,
};
use std::{
    io::{self, Read, Seek, SeekFrom},
    sync::Arc,
    time::SystemTime,
};

/// 首次打开很长的会话时只读最后这一段。
const WINDOW: u64 = 12 * 1024 * 1024;
/// 每轮最多读这么多，积压的留给下一轮，切走标签时能及时停下。
const CHUNK: u64 = 4 * 1024 * 1024;
/// 带大图的一行可能超过一轮的量，这时一次多读一些；再长就跳过。
const LINE: u64 = 32 * 1024 * 1024;

pub(super) struct Feed {
    source: Source,
    log: Log,
    offset: u64,
    /// 文件身份与上次读完时的大小、时间，用来识别改写与截断。
    file: Option<(u64, u64)>,
    stamp: Option<(u64, SystemTime)>,
    /// 从中间开始读，或刚跳过超长行：下一个换行之前的都不要。
    skipping: bool,
}

/// 一次读取后的只读快照，条目与旧快照共享。
#[derive(Clone)]
pub(super) struct Snapshot {
    pub(super) items: Arc<[Arc<Item>]>,
    pub(super) rows: Arc<[Row]>,
    pub(super) rounds: Arc<[Round]>,
    pub(super) tasks: Arc<[Task]>,
    pub(super) progress: Progress,
    pub(super) active: Option<i64>,
    pub(super) set: Told,
    pub(super) model: Option<String>,
    pub(super) effort: Option<String>,
    pub(super) usage: Option<Usage>,
    pub(super) speed: Option<Speed>,
    pub(super) last_turn_ms: Option<u64>,
    pub(super) sent: usize,
    pub(super) limited: bool,
    /// 记录还没读完，下一轮马上接着读。
    pub(super) more: bool,
}

impl Snapshot {
    pub(super) fn item(&self, index: usize) -> Option<&Item> {
        self.items.get(index).map(AsRef::as_ref)
    }

    /// 这次会话里用户说过的话，旧的在前。
    pub(super) fn prompts(&self) -> Vec<String> {
        let said = self.items.iter().filter_map(|item| match &item.body {
            Body::Prompt { text, .. } if !text.is_empty() => Some(text.clone()),
            _ => None,
        });
        said.collect()
    }

    /// 在这一刻之后问的话已经有了回复。
    pub(super) fn answered_since(&self, since: i64) -> bool {
        let mut replied = false;
        for item in self.items.iter().rev() {
            match &item.body {
                Body::Reply { .. } => replied = true,
                Body::Prompt {
                    inserted: false, ..
                } => return replied && item.at.is_some_and(|at| at >= since),
                _ => {}
            }
        }
        false
    }

    pub(super) fn last_at(&self) -> Option<i64> {
        self.items.iter().rev().find_map(|item| item.at)
    }
}

impl Feed {
    pub(super) fn new(source: Source) -> Self {
        Self {
            source,
            log: Log::default(),
            offset: 0,
            file: None,
            stamp: None,
            skipping: false,
        }
    }

    pub(super) fn source(&self) -> &Source {
        &self.source
    }

    fn restart(&mut self, identity: (u64, u64), size: u64) {
        self.log = Log::default();
        self.file = Some(identity);
        self.stamp = None;
        self.offset = size.saturating_sub(WINDOW);
        self.skipping = self.offset > 0;
        self.log.limited = self.skipping;
    }

    /// 没有变化时返回 None。会话身份每次都由来源重新核对，不能只信上次的路径。
    pub(super) fn poll(&mut self, current: impl Fn() -> bool) -> io::Result<Option<Snapshot>> {
        let mut file = self.source.open_log()?;
        let meta = file.metadata()?;
        let stamp = (meta.len(), meta.modified()?);
        let identity = if crate::wsl::unc(&self.source.file).is_some() {
            (0, 0)
        } else {
            crate::files::text_buffer::identity(&file)?.0
        };
        if self.file != Some(identity) || stamp.0 < self.offset {
            self.restart(identity, stamp.0);
        } else if self.stamp == Some(stamp) {
            return Ok(None);
        }
        let mut end = stamp.0.min(self.offset + CHUNK);
        file.seek(SeekFrom::Start(self.offset))?;
        let mut bytes = Vec::with_capacity((end - self.offset) as usize);
        let mut file = file.take(end - self.offset);
        file.read_to_end(&mut bytes)?;
        if bytes.len() as u64 == CHUNK && !self.skipping && memchr::memchr(b'\n', &bytes).is_none()
        {
            let more = stamp.0.min(self.offset + LINE) - end;
            file.set_limit(more);
            file.read_to_end(&mut bytes)?;
            end += more;
        }
        let used = self.consume(&bytes, &current)?;
        self.offset += used as u64;
        // 单行长得离谱：跳过它，等下一个换行。
        if used == 0 && (bytes.len() as u64 == LINE || self.skipping && bytes.len() as u64 == CHUNK)
        {
            self.offset += bytes.len() as u64;
            self.skipping = true;
            self.log.limited = true;
        }
        if self.log.conflicted() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let more = end < stamp.0;
        self.stamp = (!more).then_some(stamp);
        self.log.trim();
        Ok(Some(self.snapshot(more)))
    }

    /// 返回已处理的字节数；最后没写完的半行留给下次。
    fn consume(&mut self, bytes: &[u8], current: &impl Fn() -> bool) -> io::Result<usize> {
        let mut start = 0;
        for (count, end) in memchr::memchr_iter(b'\n', bytes).enumerate() {
            if count % 64 == 0 && !current() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let line = &bytes[start..end];
            start = end + 1;
            if std::mem::take(&mut self.skipping) {
                continue;
            }
            let line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
            self.log.read(self.source.tool, &self.source.parent, line);
        }
        Ok(start)
    }

    fn snapshot(&self, more: bool) -> Snapshot {
        let rows = timeline::rows(&self.log.items);
        Snapshot {
            rounds: timeline::rounds(&self.log.items, &rows).into(),
            tasks: self.log.tasks.as_slice().into(),
            rows: rows.into(),
            items: self.log.items.as_slice().into(),
            progress: self.log.progress,
            active: self.log.active,
            set: self.log.set,
            model: self.log.model.clone(),
            effort: self.log.effort.clone(),
            usage: self.log.usage,
            speed: self.log.speed,
            last_turn_ms: self.log.last_turn_ms,
            sent: self.log.sent,
            limited: self.log.limited,
            more,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Tool;
    use serde_json::json;
    use std::{fs, io::Write, path::Path};

    const ID: &str = "12345678-1234-1234-1234-123456789abc";

    fn source(root: &Path) -> Source {
        Source {
            tool: Tool::Codex,
            root: root.to_owned(),
            cwd: root.to_owned(),
            parent: ID.into(),
            file: root.join(format!("rollout-{ID}.jsonl")),
        }
    }

    fn header(root: &Path) -> String {
        json!({"type":"session_meta","payload":{"id":ID,"cwd":root}}).to_string()
    }

    fn message(role: &str, text: &str) -> String {
        json!({"type":"response_item","timestamp":"2026-12-28T01:00:00Z","payload":{
            "type":"message","role":role,"content":[{"type":"output_text","text":text}]}})
        .to_string()
    }

    fn texts(snapshot: &Snapshot) -> Vec<String> {
        snapshot
            .items
            .iter()
            .filter_map(|item| match &item.body {
                Body::Prompt { text, .. } | Body::Reply { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn reads_only_complete_new_lines_and_restarts_after_truncation() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let source = source(root.path());
        let mut log = fs::File::create(&source.file)?;
        writeln!(log, "{}", header(root.path()))?;
        writeln!(log, "{}", message("user", "问题"))?;
        write!(log, "{}", message("assistant", "回答"))?;
        let mut feed = Feed::new(source.clone());
        let first = feed.poll(|| true)?.unwrap();
        assert_eq!(texts(&first), ["问题"]);
        assert!(!first.more && !first.limited);
        assert!(feed.poll(|| true)?.is_none());
        writeln!(log)?;
        let second = feed.poll(|| true)?.unwrap();
        assert_eq!(texts(&second), ["问题", "回答"]);
        // 未变的条目沿用同一份，不重复解析。
        assert!(Arc::ptr_eq(&first.items[0], &second.items[0]));
        drop(log);
        fs::write(
            &source.file,
            format!("{}\n{}\n", header(root.path()), message("user", "重来")),
        )?;
        assert_eq!(texts(&feed.poll(|| true)?.unwrap()), ["重来"]);
        assert!(feed.poll(|| false)?.is_none());
        Ok(())
    }

    #[test]
    fn another_session_in_the_file_stops_the_view() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let source = source(root.path());
        let mut log = fs::File::create(&source.file)?;
        writeln!(log, "{}", header(root.path()))?;
        writeln!(log, "{}", message("user", "问题"))?;
        let mut feed = Feed::new(source.clone());
        assert!(feed.poll(|| true)?.is_some());
        let other = json!({"type":"session_meta","payload":{
            "id":"01234567-abcd-4321-8abc-000000000000","cwd":root.path()}});
        writeln!(log, "{other}")?;
        assert!(feed.poll(|| true).is_err());
        let mut moved = source;
        moved.cwd = tempfile::tempdir()?.path().to_owned();
        assert!(Feed::new(moved).poll(|| true).is_err());
        Ok(())
    }

    #[test]
    fn long_sessions_start_near_the_end_on_a_whole_line() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let source = source(root.path());
        let mut log = io::BufWriter::new(fs::File::create(&source.file)?);
        writeln!(log, "{}", header(root.path()))?;
        let filler = "字".repeat(20_000);
        for n in 0..260 {
            writeln!(log, "{}", message("user", &format!("{n} {filler}")))?;
        }
        writeln!(log, "{}", message("user", "最后"))?;
        log.flush()?;
        let mut feed = Feed::new(source);
        let mut rounds = 0;
        let last = loop {
            rounds += 1;
            let snapshot = feed.poll(|| true)?.unwrap();
            if !snapshot.more {
                break snapshot;
            }
        };
        assert!((3..=4).contains(&rounds), "{rounds}");
        assert!(last.limited);
        let texts = texts(&last);
        assert_eq!(texts.last().map(String::as_str), Some("最后"));
        assert!(texts.len() < 230 && texts[0].starts_with(char::is_numeric));
        Ok(())
    }
}
